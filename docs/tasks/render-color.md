# 渲染、内存与色彩任务（RM / CL）

> [返回总入口](../project-progress.md) · 书画堆栈开发见 [tasks.md](../../.kiro/specs/layered-camera-group-focus-stitching/tasks.md)

2026-11-12从`docs/project-progress.md` §5原样迁出（链接已按新位置改写）；以后在本文件勾选和追加。

<a id="render"></a>

## 渲染与内存（RM）

细节见[渲染层级与内存合同](../render-strategy.md)。以下实现状态来自既有专项记录，未在本轮文档整理重测。

- [x] **RM.1** 四级渲染/ROI与缓存合同、共享图像所有权、RAW开发结果RGB32F收敛、逐带GPU上传及桌面JPEG/PNG/TIFF流式输出已记录验证；普通/正交几何、范围及AI蒙版halo等优化有定向基准。
- [x] **RM.2** 精细旋转/镜头模糊的二次重采样和非浮点路径继续降低整图物化；按真实profile决定实现顺序。2026-11-29 已完成只读勘察与改造设计（[RM.2/RM.4/RM.5 内存峰值勘察与改造设计](rm2-rm4-rm5-memory-redesign.md)）及 **P0 批次**（`estimate_transformed_dimensions`、`apply_flip` 原地翻转、`downscale_f32_image` 零克隆全格式借用、`inverse_transform_mask` 原生 `GrayImage` 单遍逆变换）；2026-11-30 已落地 **P1 批次**（全 10 种 `DynamicImage` 零拷贝借用、恒等几何零检查点、纯正交旋转/翻转/裁切流式导出、镜头模糊 Step 1 降峰）及 **P2 批次**（`CompositeGeometryRows` 单遍复合几何+粗旋+翻转+精细旋转+裁切，`apply_all_transformations` 预览与 `PreparedExportSource::StreamedCompositeGeometry` 导出共用同一核，消除精细旋转二次重采样与全图 `Rgba32F` 暂存）；2026-12-26 已落地 **P3 批次**（`src-tauri/src/lens_blur/streaming.rs` 实现 `LensBlurRows: GpuInputSource` 7 行滑窗流式引导滤波 + 去噪点 CoC + 上采样直写 GPU 上传带并接入 `PreparedExportSource::StreamedLensBlur`，60MP 省去全尺寸 `luma_full`/`coc`/`out` > 1.4 GiB，RGB32F/RGBA32F 含扩散与无扩散逐像素误差 < 1e-4）并完成 `RM.7` 60MP 实机闭环。
- [ ] **RM.3** rawler完整mosaic/scratch/开发帧的流式合同；先评估上游接口或替代方案，不能仅缩小缓存就声称完整RAW开发已分块。
- [ ] **RM.4** WebP整图CPU输入，以及JXL/AVIF/Android完整编码图与压缩缓冲峰值；评估可替换分块编码器并保留色彩/alpha/错误合同。2026-11-29 已完成只读勘察设计与 **P0 批次**（JXL 零克隆借用、桌面 WebP `embed_color_profile` 开关、AVIF 质量参数与 `"avif" => "image/avif"` MIME、风格迁移按值传递）；2026-11-30 已落地 **P1 批次**（Android 64 KiB 复用 `jbyteArray` 分块流式写入 MediaStore + 解锁 Android 流式 JPEG/PNG/TIFF/有界 WebP）及 **P2 批次**（`encode_streaming_webp` 接入 GPU 行流式管线，经 `WebPPictureAlloc` + 64 行偶数带 `WebPPictureView` 直导 `WEBP_YUV420`/`WEBP_YUV420A`，不透明导出省去 Alpha 平面与完整 CPU `Rgba8` 输入帧，并保留 `embed_color_profile` 开关与逐字节等价校验）；2026-12-26 已直连 `ravif 0.13.0` 与 `enough 0.4.4` 落地 AVIF 零克隆 `RGB8`/`RGBA8` 编码（不透明图省去 Alpha 辅助平面与二次压缩缓冲拷贝，透明图保留 `auxC` Alpha 平面）、AVIF/JXL 编码器内直写 `Exif` 盒及 JXL `with_stop` 协作取消（单测全通过）；远期真正分块编码器（`libjxl` / AVIF `grid`）按跨平台构建复杂度评估，暂保持未勾选。
- [x] **RM.5** 最终全尺寸蒙版bitmap、RAW默认显示匹配源和AI解码源的存储/消费合同优化；已有tile scratch收敛不等于最终驻留源消失。2026-11-29 已完成只读勘察设计与 **P0 批次**（无补丁零克隆借用、LaMa 仅裁切 ROI、AI 降噪原地转换与复用原图、Culling 2 线程上限、切图清理 `ai_state`）；2026-11-30 已落地 **P1 批次**（RAW 点函数显色融合入 `GeometryWarpSampler::new_with_raw_display`，退役 `state.range_mask_source_cache`）及 **P2 批次**（`PreparedMaskLayer` + `MaskLayerProvider::OnDemandTiled` 使 `fullResolutionExport` 与 `fullResolutionRoi` 在单复用 tile 缓冲按需光栅化各蒙版层、`get_cached_ai_warped_preview` 以 `<= 1024px` RGB8 代理取代 `full_warped_cache`、`u2netp`/`sky_seg`/`depth`/`SAM` 原生/1024px 封顶输出加可选 `sourceWidth`/`sourceHeight` 向后兼容双线性上采样，以及 64 MiB 有界 `patch_cache`）；2026-12-26 已完成 `RM.7` 60MP 实机全链路（峰值 2.749 GiB）、`--track-b-full`（SAM/U2Net/分块蒙版/修复）及 50 张带蒙版导出（峰值 2.511–2.985 GiB）闭环验收。
- [x] **RM.6** 接入系统/驱动实时内存压力；保留当前高水位回收（2026-12-26 已合入 `src-tauri/src/memory_pressure.rs`：macOS 通过 GCD `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` 实时响应 `WARN`/`CRITICAL` 内核与驱动压力并结合 `malloc_zone_pressure_relief`，跨平台通过 `sysinfo` 可用内存阈值采样与冷却升级门控分级释放缓存；`Warning` 回收邻图解码/几何/补丁缓存并保留高水位 GPU 回收，`Critical` 追加清空蒙版/LUT/全尺寸变换缓存、空闲 AI 会话与强制 GPU 释放，始终保留当前 `original_image`；保持默认 `panic = "unwind"` 以守住 MozJPEG FFI 错误边界；单测 3/3 通过）。
- [x] **RM.7** 应用内60MP首屏、滑块P95、100% GPU ROI、GPU文件导出与进程峰值实测（2026-12-26 32 GiB Apple Silicon `tests/desktop/desktop-ux.py` 实测：内嵌秒开 P50 **2 ms** / P95 **3 ms**、预取切图 **1 ms**、原生 WGPU 滑块 P50 **8 ms** / P95 **10 ms**、Stage 4 缓存提速 **69.0%**（29 ms → 9 ms）、100% GPU ROI P50 **90 ms**、60MP GPU 导出 **941 ms**、进程峰值 RSS **2.749 GiB**；见 [sony-a7rv-60mp-baseline.md](../../tests/acceptance/sony-a7rv-60mp-baseline.md)）。

## 色彩与相机实测（CL）

细节见[色彩管线契约](../color-pipeline.md)及[α7R V范围化基线](../../tests/acceptance/sony-a7rv-60mp-baseline.md)。

- [x] **CL.1** CPU/WGSL传递函数统一、RAW/普通图编码语义、RGB输入ICC转换、核心预览/导出sRGB ICC与原生SDR surface边界已建立契约检查。
- [x] **CL.2** CMYK/Gray、CICP-only、无效/超限profile的兼容边界和测试（2026-11-27 `a6e1f103` 完成：`color_management.rs` 与 `image_loader/source_decode.rs` 已实现 ICC 头部显式分类、4 MiB 上限与损坏 tag 表不改写像素保护、灰度图内嵌 Gray ICC 归一化、无 `iCCP` 全范围 SDR RGB PNG `cICP` 归一化，以及 CMYK/HDR/窄范围/错配 Profile 安全回退 sRGB；单测与端到端解码测试 21 passed，`color-contract:check` 25/25 通过）；自定义显示profile、软打样及纸墨模拟未提供，列为后续能力评估。
- [x] **CL.3** 旧HDR/全景等非basic预览链路的ICC统一；线性节点参考图及WebView/WGPU/各导出格式像素一致性补测（2026-11-27 完成：在 `color_management.rs` 集中提供 `encode_srgb_png_bytes`、`encode_srgb_jpeg_bytes`、`save_srgb_tagged_image`，统一旧 HDR、旧全景、降噪前后对比、批量几何校正、底片反转共 5 处非基础 WebView 预览及同批编码 sRGB 保存的 sRGB v4 ICC 嵌入，线性 RAW 降噪 TIFF 明确保持未标 sRGB；新增线性节点合成色卡单测、WebView/PNG/TIFF/JPEG/WebP/无损 JXL 跨格式像素与 ICC 一致性回归（38 passed / 0 failed）、本机 Metal WGPU `is_raw=0/1` 与 `+1 EV` 色彩回读实测（1 passed，误差 ≤1 LSB），并接入 `color-contract-boundary.mjs` 静态契约保护；勘察设计见 [CL.3 勘察与改造设计](cl3-preview-icc-design.md)）。
- [x] **CL.4** 单个Sony α7R V有损ARW长曝光样片的范围化CPU质量与60MP性能基线建立，保留CPU默认输出高光/影调差异。
- [ ] **CL.5** 日光、钨丝灯、高ISO、欠曝、高饱和光、lossless-L、uncompressed样片及色卡/配对参考；未具备证据前不宣称绝对色准、ACR等价或全相机质量通过。
