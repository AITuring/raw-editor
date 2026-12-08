# RM.2 / RM.4 / RM.5 渲染、编码与驻留内存峰值只读勘察与改造设计

> [返回 RM/CL 任务台账](render-color.md) · [渲染层级与内存合同](../render-strategy.md) · [色彩管线契约](../color-pipeline.md)

- **勘察日期**：2026-11-29（只读代码勘察，零 Rust 编译，不改动任何生产 Rust 代码）
- **目标范围**：`RM.2`（精细旋转/非浮点几何/镜头模糊）、`RM.4`（WebP/JXL/AVIF/Android 编码峰值与合同）、`RM.5`（全尺寸蒙版 bitmap、RAW 默认显示匹配源与 AI 解码源驻留合同）
- **尺寸算术基线**：沿用 [render-strategy.md](../render-strategy.md) 与 [render-strategy-boundary.mjs](../../tests/render-strategy-boundary.mjs) 的 60MP 确定性参考尺寸 `9504 × 6336 = 60,217,344 px`（`1 MiB = 1,048,576 B`，`1 GiB = 1,073,741,824 B`）。以下数字为应用代码可见的逻辑像素缓冲，不包含驱动对齐、allocator 元数据或真实相机进程 RSS 实测（实测留待 `RM.7`）。

| 像素格式                                  | B/px | 60MP 精确字节数 |      MiB |
| ----------------------------------------- | ---: | --------------: | -------: |
| `GrayImage` (`Luma8`)                     |    1 |    `60,217,344` |  `57.43` |
| `WebP YUV420`（不透明）                   |  1.5 |    `90,326,016` |  `86.14` |
| `WebP YUVA420`（含 Alpha）                |  2.5 |   `150,543,360` | `143.57` |
| `RgbImage` (`Rgb8`)                       |    3 |   `180,652,032` | `172.28` |
| `RgbaImage` (`Rgba8`) / 单通道 `Vec<f32>` |    4 |   `240,869,376` | `229.71` |
| `Rgb16`                                   |    6 |   `361,304,064` | `344.57` |
| `Rgba16` / `Rgba16Float`                  |    8 |   `481,738,752` | `459.42` |
| `Rgb32FImage` / 3 通道 `Vec<f32>`         |   12 |   `722,608,128` | `689.13` |
| `Rgba32FImage` / 4 通道 `Vec<f32>`        |   16 |   `963,477,504` | `918.84` |

---

## 1. RM.2：精细旋转、非浮点几何路径与镜头模糊

### 1.1 代码实查事实

#### A. 精细旋转与二次重采样

1. **`apply_rotation`**（`src-tauri/src/image_processing/geometry_ops.rs:381-399`）：
   - 无条件执行 `let rgba_image = image.to_rgba32f();`（`16 B/px = 963.5 MB`，即便输入已是 `ImageRgba32F` 也会完整克隆，输入为 `Luma8` 更会放大 16×）。
   - 调用单线程 `imageproc::geometric_transformations::rotate_about_center`（`imageproc 0.27.0`）分配第二张 `16 B/px` `Rgba32FImage`，瞬时额外峰值 `32 B/px`（`1.79 GiB`）。
2. **`apply_all_transformations` 串联二次重采样与隐藏克隆**（`src-tauri/src/adjustment_utils.rs:93-121`）：
   - 顺序执行 `apply_geometry_warp`（第 1 次双线性重采样 → `16 B/px`）→ `apply_lens_blur` → `apply_coarse_rotation`（`16 B/px`）→ `apply_flip`（`geometry_ops.rs:421-428` 调用 `into_owned()` + 非原地 `fliph()`/`flipv()`，每个轴再分配整图）→ `apply_rotation`（第 2 次双线性重采样 → `16 + 16 B/px`）→ `apply_crop`。
   - 含几何 + 翻转 + 精细旋转的 60MP 峰值：`base(12) + flipped(16) + rgba(16) + rotated(16) = 60 B/px`（**`3.36 GiB`**）。
3. **流式导出门禁遗漏纯正交变换**（`src-tauri/src/export_processing/export_render.rs:81-92`）：
   - `can_stream_geometry_output` 要求 `!is_geometry_identity(geometry_params)`，导致**纯 90°/180°/270° 旋转、翻转或裁切（无畸变/透视）**绕开 `GeometryWarpRows`，回退至全图物化（`36 B/px = 2.02 GiB`）。
4. **高倍率放大与多余全图物化调用点**：
   - `inverse_transform_mask`（`geometry_ops.rs:162-198`，被 `inpainting.rs:89, 403` 与 `patch_compositing.rs:194` 调用）：将 `60.2 MB` `GrayImage` 包装为 `ImageLuma8` 后送入 `apply_rotation` 膨胀为 `Rgba32F`（`16 + 16 B/px`），再经 `apply_unwarp_geometry` 转 `Rgb32F`（`12 + 12 B/px`）最后丢弃回 `Luma8`，单张蒙版峰值达 **`33 B/px`（`1.85 GiB`）**。
   - `downscale_f32_image`（`image_processing/downscale.rs:26-32`）：仅匹配 `as_rgb32f()`，对 `ImageRgba32F` 及非浮点格式无条件分配 `image.to_rgb32f()`（`+722.6 MB`），使 `generate_transformed_preview` 峰值达 `40 B/px`（`2.24 GiB`）。
   - `estimate_export_sizes`（`export_processing.rs:709-711`）：仅为了获取导出弹窗中的 `(full_w, full_h)` 尺寸，对当前编辑图在全分辨率执行完整 `apply_all_transformations`（可触发 `3.36–5+ GiB` 峰值）。

#### B. 非浮点几何路径

- 非 RAW 普通图解码时通常转为 `ImageRgb32F`，但 **无 ICC 转换的 PSD（`psd_loader.rs:227-260`，8/16-bit Luma/RGB/RGBA）**、`preview_geometry_transform`、`batch_geometry_preview` 与 `inverse_transform_mask` 仍会向几何管线传入非浮点格式。
- `GeometryWarpRows::try_new_transformed_borrowed`（`geometry_warp_rows.rs:213-218`）硬拒绝非浮点类型；`GeometryWarpContext::new`（`geometry_warp.rs:54`）调用 `GeometryPixelSource::new` 对非浮点类型无条件 `image.to_rgba32f()`（`+963.5 MB`）——而同文件下方 **`GeometryPixelSource::borrowed`（`geometry_sampling.rs:86-100`）已支持全部 10 种 `DynamicImage` 零拷贝借用**，且已有全类型逐像素等价测试（`geometry_transform_tests.rs:56-117`）。

#### C. 镜头模糊（全 CPU，位于 `src-tauri/src/lens_blur/`）

_(已确认 `shaders/blur.wgsl` 仅用于 GPU 锐化/影调/清晰度/结构 tile pass，与镜头模糊无关。)_

1. **`lens_blur/render.rs:78`**：`let src = image.as_ref().to_rgb32f();` 无条件克隆 `12 B/px`（`722.6 MB`），即便输入已是 `ImageRgb32F`。
2. **`lens_blur/coc_field.rs:36-143, 231-267` & `lens_blur.rs:40`**：`luma_full`（`4 B/px`）在 `dof_box_filter` 内通过 `buf.to_vec()` 翻倍至 `8 B/px`，且从未在 `dof_despeckle(&mut coc)`（`coc` `4 B/px` + `tmp` `4 B/px`）前释放 → CoC 构造峰值 `12 B/px`（`722.6 MB`）+ `11.2 MB` 引导滤波系数。
3. **`ds = 1` 分辨率悬崖**（`lens_blur/render.rs:147-155`）：当 `amount ≈ 1.0..1.6`（`max_radius = 1.14..1.82 px`）时，`(60.2M / 1) * πr² <= 7.0e8` 判定通过，`ds = 1` 令整个 DoF 工作栈（`base/coc_small/far/near/bloom/far_lin/near_lin`，合计 `80–96 B/px`）在 **完整 60MP** 上运行，叠加调用方与 `src`/`coc`/`out` 逻辑峰值高达 **`152 B/px`（`8.52 GiB`）**！
4. **Alpha 回贴峰值**（`lens_blur/render.rs:100-108`，几何 warp 后输出 `ImageRgba32F` 必走）：在 `src(12)`、`coc(4)`、`out(12)`、`image(16)` 均未释放时，再调用 `image.as_ref().to_rgba32f()`（`+16 B/px`）并分配 `with_alpha`（`+16 B/px`），与 `ds` 无关地固定产生 **`88 B/px`（`4.94 GiB`）** 峰值。

### 1.2 RM.2 改造设计

| 阶段                               | 改造方案                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | 60MP 峰值收益                                                                                                                                                            | 像素/色彩合同影响                                                                                                                                      |
| ---------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **RM.2-A（零漂移清理）**           | 1. `GeometryWarpContext::new` 改用 `GeometryPixelSource::borrowed`，放开 `GeometryWarpRows::try_new_transformed_borrowed` 非浮点限制，并让 `can_stream_geometry_output` 覆盖“恒等几何 + 纯正交旋转/翻转/裁切”。<br>2. `apply_flip` 改用 `flip_horizontal_in_place` / `flip_vertical_in_place`；`downscale_f32_image` 直接借用 `Rgba32F`/8/16-bit。<br>3. `estimate_export_sizes` 改用纯代数尺寸计算（`orientation_steps` 交换 + `resolve_geometry_crop_rect`）。<br>4. `inverse_transform_mask` 改为基于 `inverse_transform_point` 的原生 `GrayImage` 单次双线性采样。 | 纯正交导出 `36 → ~12 B/px`；16-bit PSD warp `38 → 22 B/px`；`estimate_export_sizes` 省去最高 `5 GiB`；`inverse_transform_mask` 从 `1.85 GiB` 降至 `120.4 MB`（`-93.5%`） | **逐像素等价**（mask 单次逆变换反消除了二次重采样模糊）                                                                                                |
| **RM.2-B（精细旋转单次复合采样）** | 构造 `CompositeGeometryRows: GpuInputSource`，按与 `inverse_transform_point` 完全一致的逆序单次复合 `inverse(fine_rotation) → inverse(flip) → inverse(coarse_rotation) → inverse(geometry_warp)`，直接借用 `GeometryPixelSource::borrowed` 写入 64 行 `RGBA16F` GPU 上传带（**0 字节全图 `Rgba32F`，0 字节行检查点**）。预览与导出共用同一采样核。                                                                                                                                                                                                                     | 几何 + 翻转 + 精细旋转峰值从 `60 B/px`（`3.36 GiB`）降至 `12 B/px + 4.87 MB`（**`-2.69 GiB`**）                                                                          | 恒等几何+纯精细旋转与 `imageproc::rotate_about_center` 逐像素校验一致；几何+旋转联合时消除二次模糊且预览/导出 100% 一致，透明 `[0,0,0,0]` 边缘保持不变 |
| **RM.2-C（镜头模糊两步降峰）**     | **Step 1（生命周期与借用）**：直接借用 `as_rgb32f()`/`as_rgba32f()`；`dof_box_filter` 改两遍可分离滑窗消除 `buf.to_vec()`；`dof_despeckle` 前 `drop(luma_full)`；最终上采样前释放 `base/coc_small/far/near`；Alpha 回贴前释放 `src`/`coc` 或直接产出 RGBA；为 `ds` 增加工作像素上限（如 `<= 4 MP`）消除 `ds=1` 悬崖。<br>**Step 2（流式 `LensBlurRows: GpuInputSource`）**：导出时保留紧凑工作层（`far_lin/near_lin/bloom` + `11.2 MB` 引导系数），用 7 行源滑窗流式计算 `luma_full` + `coc` + 最终上采样直写 GPU 上传带。                                             | Step 1：`88–152 B/px`（`4.94–8.52 GiB`）→ `~32–40 B/px`；Step 2 导出侧再省去 `luma_full + coc + out + with_alpha`（**`> 3.5 GiB`**）                                     | Step 1 中除 `ds=1` 悬崖修复（仅影响 `>16MP` 且 `amount < 2`）外均**逐 bit 一致**；Step 2 与 Step 1 做逐像素一致性回归                                  |

---

## 2. RM.4：WebP / JXL / AVIF / Android 编码与压缩缓冲峰值

### 2.1 当前依赖与实查状态（`src-tauri/Cargo.toml` / `Cargo.lock`）

已确认 `mozjpeg 0.10.13`、`png 0.18.1`、`tiff 0.11.3`、`zenresize 0.3.1`、`libwebp-sys 0.9.6`、`tempfile 3.27.0` **均已是顶层 `[dependencies]`（非桌面独享）**；但 `supports_streaming_export`（`export_processing/file_output.rs:92-109`）仅在 `#[cfg(not(target_os = "android"))]` 对 JPEG/PNG/TIFF 返回 `true`。

| 格式 / 平台          | 当前实现与文件位置                                                                                                                    | 60MP 主要额外峰值                                                                                                                                                                                       | 已发现的合同缺口                                                                                                                        | 上游分块能力实查结论                                                                                                                     |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| **桌面 WebP**        | `webp_output.rs:131-503`（`libwebp-sys 0.9.6`，`use_argb = 0` + 64 KiB RIFF ICC 重写）                                                | 完整 CPU `Rgba8`（`240.9 MB`）全程与 YUVA（`150.5 MB`）及编码器并存；不透明 GPU 输出仍分配 `60.2 MB` Alpha 平面                                                                                         | `file_output.rs:46-51` 未传 `embed_color_profile`（`false` 时仍强制写 sRGB ICC）；无 EXIF                                               | `libwebp` 无行流式 `WebPEncode`，但支持 `WebPPictureAlloc` + 偶数行 `WebPPictureView` 分带 `ImportRGB/RGBA`                              |
| **JXL**              | `encode_bytes.rs:76-123`（`jxl-encoder 0.3.1`）                                                                                       | 第 87/106 行对已是 `ImageRgba8` 的图像无条件 `image.to_rgba8()`（**冗余克隆 `240.9 MB`**）；不透明图仍按 `Rgba8` 编码（`+60.2 MB`）；返回完整压缩 `Vec<u8>`（15–120 MB）                                | 未接 `with_stop` 取消、未接 `with_limits`、未写 `with_exif`                                                                             | 已查 `jxl-encoder-0.3.1/src/api.rs`：**无行推入 API、无 `io::Write` 流式输出**；真正分块需切 C++ `libjxl`（`JxlEncoderAddChunkedFrame`） |
| **AVIF**             | `encode_bytes.rs:192-196`（`image 0.25.10` → `ravif 0.13.0` + `avif-serialize 0.8.9`）                                                | `Rgba8`（`240.9 MB`）+ `rav1e` 完整单 tile 帧缓冲 + **两份压缩输出 `Vec`**（`ravif` 内部分配再拷贝到 `cursor`）                                                                                         | **忽略 `jpeg_quality`**；**未嵌 ICC Profile**；Android `mime_type_for_extension`（`encode_bytes.rs:27-39`）遗漏 `"avif"`；无取消与 EXIF | `ravif 0.13.0` 无 `grid` 分块编码与 `io::Write` 输出；60MP 单 tile 亦超出常见硬件 AV1 Level 限制                                         |
| **Android 全部格式** | `file_output.rs:73-100`、`android_integration.rs:443-577`                                                                             | 关闭全部流式导出；`Rgba8` + resize + 16-bit 转换（最高 `481.7 MB`）+ 完整压缩 `Vec<u8>`（16-bit TIFF 可达 `361 MB`）+ **`env.byte_array_from_slice(bytes)` 在 JVM 堆上再完整翻倍一次（60MP 必发 OOM）** | Android 导出 TIFF 时 EXIF 被跳过（`export_metadata.rs` 仅桌面流式 TIFF 写 EXIF）                                                        | 所有流式 crate 已在顶层依赖，可直接复用临时文件 + 64 KiB JNI 分块流式拷贝                                                                |
| **次级编码路径**     | `masks_and_lut.rs:119-183`、`image_stack/output_encoding.rs:110-182`、`style_transfer/styled_output.rs:28-40`、`denoising.rs:148-266` | `styled_output.rs:36` 非 JPEG 多克隆 `180.7 MB`；`output_encoding.rs` 整帧转 `to_rgba16`（`481.7 MB`）再入 `Vec<u8>`                                                                                    | —                                                                                                                                       | 可渐进复用桌面行式编码器                                                                                                                 |

### 2.2 RM.4 改造设计（保留全部色彩/Alpha/错误/取消合同）

1. **RM.4-A（Android OOM 根除 + 全格式复用流式导出，零新增依赖，最高优先级）**：
   - 将 `android_integration.rs:509-513` 的单次 `env.byte_array_from_slice(bytes)` 改为固定 **`64 KiB` `jbyteArray` 分块循环**写入 Java `OutputStream`（对齐已有的 `read_android_content_uri` 模式）。
   - 取消 `encode_streaming_jpeg` / `encode_streaming_png` / `encode_streaming_tiff` / `save_webp_with_bounded_output` 上的 `#[cfg(not(target_os = "android"))]` 限制，先流式写入 Android App 缓存目录的 `NamedTempFile`，再按 `64 KiB` 流式拷入 `MediaStore` `OutputStream` 后原子删除临时文件。
   - 收益：Android 60MP 导出峰值下降 **`500 MB–1.1 GB`**，彻底消除 JVM 堆翻倍 OOM，并补齐 Android TIFF EXIF。
2. **RM.4-B（WebP 分带直导 YUV(A) + 不透明降 3 通道，零新增依赖）**：
   - 让 WebP 接入 GPU `process_and_stream_rgba_rows` + `transform_streaming_rgba_rows` 行带管线：预先 `WebPPictureAlloc`（`use_argb = 0`），按偶数行边界通过 `WebPPictureView` 逐带导入 YUV(A) 平面，彻底移除 `240.9 MB` 完整 CPU `Rgba8` 输入帧。
   - 若源图已知完全不透明（无透明蒙版/旋转裁切空边），走 `WebPPictureImportRGB`（`1.5 B/px = 90.3 MB` 替代 `2.5 B/px = 150.5 MB`），合计再省 **`301.1 MB`**。
   - 修复 `file_output.rs:46-51` 传递 `embed_color_profile`（`false` 时直接跳过 RIFF 二次重写）；更新 `bounded_webp.rs` 合同测试分别锁定 RGB8（不透明）与 RGBA8（透明）字节一致性及 `embed_color_profile=false` 路径。
3. **RM.4-C（JXL / AVIF 立即修复 + 分块编码器演进评估）**：
   - **立即落地（零新增依赖）**：
     - JXL：`encode_bytes.rs:87, 106` 改用 `as_rgba8()`/`as_rgb8()` 借用消除 `240.9 MB` 冗余克隆；不透明图按 `PixelLayout::Rgb8` 编码（`-60.2 MB`）；接入 `with_stop`（取消）与 `with_exif`（EXIF）；将 `final_image` 按值传入在转 RGB8 时立即释放原 `Rgba8`。
     - AVIF：直接调用已在 `Cargo.lock` 中的 `ravif 0.13.0` + `avif-serialize 0.8.9`，落实 `jpeg_quality`、不透明降 RGB、sRGB CICP/ICC（`colr`）与 `set_exif`、消除二次压缩缓冲拷贝，并在 `mime_type_for_extension` 补齐 `"avif" => "image/avif"`。
   - **远期真正分块编码器评估（先按实机 profile 决定是否引入 C/C++ 跨平台构建负担）**：
     - **JXL 分块**：`libjxl`（C++、`JxlEncoderAddChunkedFrame` + `JxlEncoderProcessOutput`），可把 60MP 编码输入与输出缓冲均压至 tile 级，但会显著增加 macOS/Windows/Linux/Android 的 CMake/C++ 交叉编译复杂度。
     - **AVIF 分块**：基于 ISO/IEC 23000-22 `grid` 派生图（`512×512` 或 `1024×1024` 独立 tile，通过 `libavif` 的 `avifEncoderAddImageGrid` 或纯 Rust `ravif`-per-tile + `grid` ISOBMFF 封装），可从 GPU `2048` 行带直接产出 60MP AVIF 且同时解决硬件解码器 Level 兼容问题。

---

## 3. RM.5：全尺寸蒙版 Bitmap、RAW 默认显示匹配源与 AI 解码源驻留合同

### 3.1 代码实查事实

#### A. 最终全尺寸蒙版 Bitmap（`SharedMaskBitmap = Arc<GrayImage>`）

- 缓存上限：`state.mask_cache` 为 `128 MiB / 32 条`（`cache_utils.rs:18-19`），60MP 下仅能存 2 张（单张 `57.43 MiB`）。
- 并发全量物化热点：
  - `export_render.rs:162-177` 在 GPU 流式渲染前一次性物化全部 `K` 张 60MP 蒙版到 `PreparedExportRender::mask_bitmaps`（`K × 60.2 MB`，最多 32 层 = **`1.93 GB`**），并存活至整次导出结束。
  - `lib/preview_worker.rs:179-192` 在 `fullResolutionRoi` 层级仍按完整 60MP 物化全部 `K` 张蒙版，即便只回读视口 ROI。
- **关键架构事实**：`GpuProcessor::run`（`gpu_processing/processor/tiled_run.rs:78-128, 347-405`）已按 `2048×2048`（含 `128px` 重叠，上限 `2304×2304 = 5.31 MB/层`）分块上传蒙版；同时 `TiledSubMaskRasterizer`（`mask_generation/composition.rs:121-268`）已支持对全部 13 类子蒙版按任意 `(output_origin, w, h)` + 精确有限 `GrowFeatherPlan` halo 局部光栅化。

#### B. RAW 默认显示匹配源（`722.6 MB` 完整 `Rgb32F` 克隆）

- **关键数学事实**：`apply_cpu_default_raw_processing_to_rgb32f`（`image_processing/color_transforms.rs:18-47`）是 **100% 逐像素、逐通道独立点函数**：
  $$f(c) = \operatorname{clamp}\!\left(\left(c^{1/2.38} - 0.5\right) \cdot 1.28 + 0.5,\; 0,\; 1\right)$$
- 当前存在 **5 处全尺寸 60MP 克隆（每处 `722.6 MB`）**：
  1. `mask_generation.rs:256-284`（`resolve_range_mask_source_image` → 常驻 `state.range_mask_source_cache`）；
  2. `mask_generation.rs:110-125`（`prepare_range_mask_source_image` → 每次带范围蒙版的 RAW 导出再克隆一次）；
  3. `lib/preview_cache.rs:107-163`（`get_cached_full_warped_image` → 克隆/接管后在 60MP 上跑全量 warp，常驻 `state.full_warped_cache` 达 `722.6–963.5 MB`，尽管全部 AI 模型入口立即缩到 `<= 1024px`！）；
  4. `lib/geometry_previews.rs:314-317`（`generate_original_transformed_preview`）；
  5. `denoising/pipeline.rs:150-178`（降噪预览先 60MP 克隆+显色再缩到 4000px）。

#### C. AI 解码源、推理中间体与关联驻留热点

1. **当前编辑导出无条件克隆原图 Bug**（`batch_export.rs:344` → `patch_compositing.rs:94, 99, 121`）：即便 `aiPatches` 为空或无可见补丁，`composite_patches_on_image` 仍无条件 `base_image.clone()`（**每次当前图导出白占 `722.6 MB`**）。
2. **AI 蒙版 60MP 膨胀与 SAM `1.32 GB` 尖峰**：
   - `generate_ai_bitmap_from_full_mask`（`ai_masks.rs:33-94`）依赖 `full_mask_image.dimensions()` 推断逻辑画布尺寸，迫使 `u2netp`（原生 `320×320`）、`sky_seg`（`320×320`）、`depth`（`518×518`）将 `< 0.3 MB` 掩码放大至 `60.2 MB` 再 Base64-PNG 存入 Zustand / `.rredits` / **无上限的 `state.patch_cache`（`app_state.rs:185`）**。
   - `run_sam_decoder`（`ai_processing/sam.rs:170-171, 215-361`）将 `[6336, 9504]` 作为 `orig_im_size` 传入 ONNX，同时存活 `mask_tensor + binary_mask + dt_in + rev_mask + dt_out + gaus_dt + mask_f32_vec` 高达 **`~1.32 GB`**，随后却在第 334 行立刻缩回 `256×256`！
3. **LaMa / Denoise / Culling / ONNX Session**：
   - LaMa（`lama_inpainting.rs:58, 132` + `inpainting.rs:422`）：为一个 `<= 768px` 补丁连续分配 **3 张完整 60MP `Rgba8`（`722.6 MB`）**。
   - AI 降噪（`denoising/pipeline.rs:96-195` + `ai_processing/denoise.rs:249-260`）：重读原文件、`to_rgb32f()` 冗余克隆、`accumulator` → `Rgb32FImage` 二次分配、预览克隆叠加 `state.original_image`，峰值 **`~3.61 GB`**。
   - Culling（`culling.rs:138, 203-221`）：无并发上限的 Rayon `par_iter()` 解码（8 核并发 60MP 可达 **`5.78 GB`**）。
   - ONNX Session（`ai_processing/model_sessions.rs:105-119`）：首次调用即一次性加载全部 5 个模型且永不卸载；`load_image`（`image_loader.rs:60-75`）未清理 `ai_state.{embeddings, depth_map}`。

### 3.2 RM.5 改造设计

1. **RM.5-A（零驻留 RAW 显示匹配源）**：
   - 在 `GeometrySampleData::sample()`（`geometry_sampling.rs`）与恒等几何包装器 `RawDisplayRangeSource(&DynamicImage)` 中融合逐点 `raw_default_display_channel(c)`（在 4 角双线性混合前应用，与先全图 `apply_cpu_default_raw_processing` 再采样**数学完全等价**）。
   - 直接撤销 `state.range_mask_source_cache`（`-689.1 MiB` 常驻）与 `prepare_range_mask_source_image` 导出克隆（`-689.1 MiB` 瞬时）。
2. **RM.5-B（按需分块蒙版消费 `MaskLayerProvider`）**：
   - 在 `GpuProcessor::run` 入口引入 `enum MaskLayerProvider<'a> { CachedFull(Vec<SharedMaskBitmap>), OnDemandTiled(Vec<PreparedMaskLayer<'a>>) }`：
     - 快速/半分辨率预览沿用 `CachedFull`（小尺寸可瞬间复用缓存）；
     - `fullResolutionExport` 与 `fullResolutionRoi` 走 `OnDemandTiled`，在每个 `2048×2048`（+128 overlap）GPU tile 循环中直接复算该 tile 到单一复用的 `5.31 MB`（`2304×2304`）staging buffer 并 `queue.write_texture`。
   - 收益：`fullResolutionExport` 与 `fullResolutionRoi` 蒙版常驻从 **`K × 60.2 MB`（最高 `1.93 GB`）→ `5.31 MB`**（且 `fullResolutionRoi` 跳过所有视口外 tile）。
3. **RM.5-C（原生低分辨率 AI 掩码 + 1024px AI 代理源 + 辅助路径止血）**：
   - **AI 代理源**：用 `get_cached_ai_warped_preview(max_edge <= 1024)`（经 `GeometryWarpSampler` + 融合 RAW 显色按需采样，`~2.1 MB`）取代 `get_cached_full_warped_image`（`722.6–963.5 MB`，**-99.8%**）。
   - **原生分辨率 AI 子蒙版**：U2Net（`320px`）、SkySeg（`320px`）、Depth（`<= 518px`）、SAM（`orig_im_size <= 1024`）均以原生分辨率存储并携带可选 `sourceWidth`/`sourceHeight`（兼容旧 `.rredits` 缺省回退），由 `TiledAiMaskRasterizer` 在局部 tile 内双线性上采样；SAM 峰值 **`1.32 GB → < 15 MB`**，单张 AI 源 **`60.2 MB → < 0.7 MB`**；将 `state.patch_cache` 改为有界 `BudgetedCache`（如 `64 MiB`）。
   - **止血清理**：`batch_export.rs:344` 仅在存在可见补丁时克隆（`Cow::Borrowed`，**-722.6 MB**）；LaMa 改为直接按 `<= 768px` ROI 裁切并返回 `(patch, x0, y0)`（**-722.6 MB**）；Denoise 复用 `state.original_image`、消除冗余 `to_rgb32f()` 与原地转换 `accumulator`（`3.61 GB → ~1.5 GB`）；Culling 限制解码并发 `<= 2`；ONNX 改为按模型懒加载并在 `load_image` 清理 `ai_state.{embeddings, depth_map}`。

---

## 4. 建议实施优先级（构建槽释放后）

| 优先级                                         | 批次内容                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | 对应条目           |                                                                                     60MP 逻辑峰值收益 | 风险与合同影响                                                                                                                                                                   |
| ---------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------ | ----------------------------------------------------------------------------------------------------: | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **P0（低风险立效止血，✅ 2026-11-29 已落地）** | 1. `batch_export.rs` 与 `load_and_composite` 无可见补丁借用原图（`composite_patches_on_image_cow`）<br>2. JXL 借用 `as_rgba8()`/`as_rgb8()`；桌面 WebP 落实 `embed_color_profile` 开关；AVIF 落实 `AvifEncoder::new_with_speed_quality` 与 `"avif" => "image/avif"` MIME；风格迁移按值传递消除克隆<br>3. `estimate_export_sizes` 纯代数化（`estimate_transformed_dimensions`）<br>4. `apply_flip` 原地化、`downscale_f32_image` 零克隆全格式借用、`inverse_transform_mask` 原生 `GrayImage` 单遍逆变换<br>5. LaMa ROI 裁切（`run_lama_inpainting_patch`）+ Denoise 原地转换/复用原图/先缩图后显色 + Culling 限 2 线程 + `load_image` 清 `ai_state`                                                                                                       | RM.2 / RM.4 / RM.5 |                                                                             **`-722 MB` ~ `-3.5 GB`** | 已通过 37 项 Rust 单测与 26/26 合约回归                                                                                                                                          |
| **P1（核心架构降峰，✅ 2026-11-30 已落地）**   | 1. RAW 点函数显色（`raw_default_display_channel`）融合入 `GeometrySampleContext` / `GeometryWarpSampler::new_with_raw_display` 与 `prepare_range_mask_sampler`，彻底退役 `range_mask_source_cache`<br>2. `GeometryPixelSource::borrowed` 覆盖全部 10 种 `DynamicImage` + 恒等几何零检查点快速路径 + 纯正交旋转/翻转/裁切接入 `GeometryWarpRows`<br>3. Android 64 KiB 复用 `jbyteArray` 分块流式拷贝（`ANDROID_MEDIA_STORE_CHUNK_BYTES` / `save_file_to_android_gallery` / `get_android_export_temp_dir`）+ 解除 Android 流式 JPEG/PNG/TIFF、流式 TIFF EXIF 与有界 WebP 限制<br>4. 镜头模糊 Step 1（`LensBlurSource` 零拷贝借用、分块 halo 环形 `dof_box_filter` 去 `buf.to_vec()`、提前 drop、`select_dof_working_downsample` `<= 4MP` 封顶、RGBA 直写） | RM.2 / RM.4 / RM.5 |                               范围蒙版 `-1.45 GB`；Android `-0.5–1.1 GB`（消 OOM）；DoF `-2.5–5.5 GB` | 已同步更新 `tests/render-strategy-boundary.mjs` 锁定退役缓存与 P1 契约，并补齐 Rust 单测与 26/26 合约回归                                                                        |
| **P2（管线流式化收口，✅ 2026-11-30 已落地）** | 1. 精细旋转单次复合 `CompositeGeometryRows`（`GpuInputSource` + `apply_all_transformations` 预览/导出共享单遍核，0 检查点，透明角保持）<br>2. WebP 分带 `WebPPictureAlloc` + 64 行偶数带 `WebPPictureView` 直导 `WEBP_YUV420`/`WEBP_YUV420A`（`encode_streaming_webp` + 不透明降 RGB + `embed_color_profile` 开关）<br>3. `PreparedMaskLayer` + `MaskLayerProvider::OnDemandTiled` 退役 `fullResolutionExport` 与 `fullResolutionRoi` 全尺寸蒙版驻留<br>4. `<= 1024px` AI 代理源（`get_cached_ai_warped_preview` 退役 `full_warped_cache`）+ 原生/1024px 封顶 AI 子蒙版（`sourceWidth`/`sourceHeight` 兼容旧 `.rredits`）+ 64 MiB 有界 `patch_cache`                                                                                                     | RM.2 / RM.4 / RM.5 | 精细旋转 `-2.69 GB`；WebP `-301 MB`；多蒙版 `-1.93 GB`；SAM `-1.3 GB` + `full_warped_cache` `-961 MB` | 已补齐纯精细旋转/复合旋转、WebP 64 行分带逐字节等价、CPU/GPU 跨 tile seam 按需蒙版一致、原生/旧版 AI 蒙版与有界 `patch_cache` 单测，以及 `render-strategy-boundary.mjs` 静态锁定 |
| **P3（按实机 profile 决策）**                  | 1. 镜头模糊 Step 2（`LensBlurRows` 7 行滑窗流式上采样）<br>2. 评估 `libjxl` 分块编码与 AVIF `grid` 分块编码                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | RM.2 / RM.4        |                                                   导出 DoF 再省 `> 3.5 GB`；JXL/AVIF 解除整帧压缩缓冲 | 高（C++ 跨平台工具链或 ISOBMFF `grid` muxer），须先以 `RM.7` 真实 60MP profile 证明收益                                                                                          |

---

## 5. 现有合约与回归保护清单（实施时须同步维护）

1. **`tests/render-strategy-boundary.mjs`**：
   - P1 已将旧 `range_mask_source_cache` 断言升级为 `doesNotMatch(/range_mask_source_cache/)` 并锁定 `raw_default_display_channel`、`new_with_raw_display`、`prepare_range_mask_sampler`、`LensBlurSource`、`select_dof_working_downsample`、`ANDROID_MEDIA_STORE_CHUNK_BYTES` 与 Android 流式导出不变量。
   - P2 已将旧 `full_warped_cache` 断言升级为 `doesNotMatch(/full_warped_cache|get_cached_full_warped_image/)` 并锁定 `AI_WARPED_PROXY_MAX_EDGE = 1024`、`get_cached_ai_warped_preview`、`CompositeGeometryRows`、`MaskLayerProvider::OnDemandTiled`、`PreparedMaskLayer`、`WebPPictureView`、`WEBP_IMPORT_BAND_ROWS = 64`、`sam_bounded_decoder_dimensions` 与 64 MiB 有界 `patch_cache`。
   - 第 217–223、252–256 行锁定 `libwebp_sys::WebPEncode`、`use_argb = 0`、`rewrite_webp_icc_bounded`；P2 分带导入继续保留这些不变量并追加 `WebPPictureView` 断言。
2. **`tests/color-contract-boundary.mjs` & `export_processing/tests/encoded_formats.rs`**：
   - JXL / AVIF / WebP 均须通过 sRGB v4 ICC 往返、`embed_color_profile = false` 无 ICC、以及 JXL Q100 无损 0 LSB 误差回归。
3. **`tests/crop-transform-contract.mjs` & `image_processing/geometry_transform_tests.rs`**：
   - 精细旋转复合采样须证明纯精细旋转与旧参考一致、几何+精细旋转下预览与导出逐像素一致、透明边缘 `[0,0,0,0]` 不变。
4. **`npm run gpu-mask:check` & 60MP 合成基准**：
   - `MaskLayerProvider::OnDemandTiled` 须继续通过 `tiled_mask_gpu_sampling_matches_source_pixels_across_tile_boundary`（2305×8 与 8×2050 跨 tile seam 逐字节一致），并补充多蒙版导出 60MP 合成 RSS 对比测试。
