# 通用 RAW 画质与交互体验开发任务（IQ / UX / QA / ARCH）

> 返回总入口：`docs/project-progress.md` · 产品路线图：`docs/ROADMAP.md` · 底层渲染内存与 ICC 契约：`docs/tasks/render-color.md`

更新日期 2026-12-13

范围：`v1` 主线通用 RAW 编辑器的**画质补齐（IQ）**、**交互与性能体验（UX）**、**通用画质回归与端到端验收（QA）**以及**中期架构演进（ARCH）**。书画多机位堆栈已在独立分支推进，不在本文件跟踪。

---

## 1. 现状诊断（为什么现在效果和体验差）

以下根因均基于 `v1` 当前代码核查结果，每一项都直接对应下文的具体任务：

| 类别 | 现象 | 代码级根因 | 对应任务 |
| :--- | :--- | :--- | :--- |
| 画质 | 调色温/色调偏绿偏洋红、肤色脏 | `src-tauri/src/shaders/shader.wgsl` 中 `apply_white_balance` 直接在线性 sRGB 上做启发式 RGB 粗乘，未走 Bradford/CAT16 色度适应 | `IQ.1` |
| 画质 | 暖光/逆光开去雾明显偏色 | `shader.wgsl` 中 `apply_dehaze` 写死冷白大气光 `vec3(0.95, 0.97, 1.0)` | `IQ.2` |
| 画质 | 压高光发闷、提阴影发灰或起光晕 | `apply_highlights_adjustment` 与 `apply_tonal_adjustments` 采用逐像素 `pow` + 单层模糊，缺少保边局部光照分解 | `IQ.3` |
| 画质 | 过曝天空/反光出现洋红或死灰断层 | `src-tauri/src/raw_processing.rs` 仅在解出 RGB 后对 `>1.0` 做去饱和压缩，缺少传感器/相机域单通道溢出重建 | `IQ.4` |
| 画质 | RAW 开图第一眼发灰平淡、机型色彩不准 | `rawler` 仅用单 D65 矩阵，缺双光源 DCP 相机配置文件、`HueSatMap`、基础曲线及默认镜头校正 | `IQ.5` |
| 画质 | 高饱和红/蓝/霓虹容易提前裁切偏色 | 线性工作空间为窄色域线性 sRGB，而非 Linear Rec.2020 | `IQ.6` |
| 体验 | 拖滑块发黏、掉帧、预览发虚 | WebView 预览链路需 GPU 回读 CPU + JPEG 编码（60MP 基线测得 1280×1920 编码即占 40.67 ms）+ IPC + 前端解码 | `UX.1` |
| 体验 | 切图等待 1.5–2 秒，选片节奏断裂 | 60MP 完整 RAW 解码耗时 ~1.77 s，缺少内嵌 JPEG 秒显接管与胶片栏相邻帧预取 | `UX.2` |
| 体验 | 放大 1:1 看细节闪烁卡顿 | `fullResolutionRoi` 切换时涉及回读与编码往返，缩放平滑度不足 | `UX.3` |
| 体验 | 修图心流频繁被打断 | `LensCorrectionModal`、`TransformModal`、`DenoiseModal` 等高频工具被关在模态弹窗，无法与基础影调原地联调 | `UX.4` |
| 体验 | 缺少“指哪调哪”的修图直觉 | 缺白平衡吸管、曲线/HSL 画布直拖（TAT）、快捷键对比原图、溢出提示与预设强度滑块 | `UX.5` |
| 验收 | 改完算法不知是否弄坏其他场景 | `CL.5` 仅覆盖 1 张 α7R V 长曝光样片，且 `ENG.3` 将所有通用模块打包成单个未拆解黑洞 | `QA.1`–`QA.3` |

---

## 2. 执行节奏（按 Sprint 顺序推进）

| 阶段 | 周期建议 | 核心任务 | 阶段验收目标 |
| :--- | :--- | :--- | :--- |
| **Sprint 1（体验止血）** | 第 1–2 周 | `UX.1`、`UX.2`、`UX.3` | 主画布默认原生 WGPU 直出，滑块 P95 ≤ 16.6 ms；切图 ≤ 50 ms 出内嵌预览并无感切换真 RAW；1:1 缩放平移不闪烁 |
| **Sprint 2（画质止血）** | 第 2–3 周 | `IQ.1`、`IQ.2`、`IQ.3`、`QA.1` | 真白平衡、动态大气光去雾、保边局部光照高光/阴影上线；建立 8–10 张多场景 RAW 基准集 |
| **Sprint 3（专业底座）** | 第 4–6 周 | `IQ.4`、`IQ.5`、`IQ.6`、`QA.2` | 消灭过曝洋红；支持 DCP 相机配置与默认镜头校正；升级 Linear Rec.2020 工作空间；上线自动对比回归脚本 |
| **Sprint 4（心流与收口）** | 第 6–8 周 | `UX.4`、`UX.5`、`UX.6`、`QA.3` | 消灭高频修图弹窗；补齐吸管/TAT/快捷键；完成桌面端通用模块端到端验收并配合 `RM.7`/`ENG.4` 发 v1.0/v1.5 |
| **Sprint 5（v2.0 演进）** | 后续版本 | `UX.7`、`IQ.7`、`ARCH.1`、`ARCH.2` | 着色器 4 阶段缓存拆分、Point Color、SQLite WAL 目录、CLI & MCP 接口 |

---

## 3. 通用画质任务（IQ）

### P0：画质止血

- [x] **IQ.1 真色温/色调白平衡（Bradford / CAT16 色度适应）**（2026-12-08 `0d1287c` 合入 `shader.wgsl` Bradford LMS 色度适应实现；2026-12-26 已通过 `tests/desktop/desktop-ux.py --iq-ux` 在 `Sony_A7IV/DSC08215.ARW` 实测冷→机内→暖单调 R/B 偏移与白平衡吸管中性灰偏差 **0.955%** ≤ 1%，`color-contract:check` 与 Rust 回归全通过）
  - **涉及文件**：`src-tauri/src/raw_processing.rs`、`src-tauri/src/color_management.rs`、`src-tauri/src/shaders/shader.wgsl`、`src-tauri/src/gpu_processing/processor.rs`、`schemas/sidecar-v1.schema.json`
  - **改造方案**：
    1. 在 CPU 侧根据当前相机 `as_shot` 温度/色调与用户目标 `(temperature_k, tint)`，通过普朗克轨迹 + 日光轨迹计算源/目标白点 `XYZ`，使用 **Bradford（或 CAT16）3×3 色度适应矩阵**预计算 `wb_matrix: mat3x3<f32>` 作为 uniform 传入 GPU（避免在每个像素重算三角函数）。
    2. 替换 `shader.wgsl` 中 `apply_white_balance` 的线性 RGB 粗乘，改为 `wb_matrix * linear_rgb`。
    3. 保留旧 sidecar 版本兼容迁移（或通过 `schema_version` / `process_version` 区分旧版相对白平衡与新版绝对色温），防止历史编辑文件画面突变。
  - **验收标准**：
    - 灰卡/白平衡吸管校准后，中性灰 `R/G/B` 偏差 ≤ 1%；
    - 色温从 3000K 拉到 8000K 肤色与中性灰无明显偏绿/偏洋红；
    - `npm run color-contract:check` 与 Rust 数值回归测试全通过。

- [x] **IQ.2 去雾大气光自适应估计**（2026-12-08 `0d1287c` 合入 `GpuInputSource` 全局暗通道大气光估计；2026-12-26 已通过 `tests/desktop/desktop-ux.py --iq-ux` 在暖光室内 `Nikon_Z7II/DSC_1626.NEF` 实测去雾 `+50` 保持暖平衡无冷青偏、预览与 45MP 分块导出均值差 **1.121/255**、2048px 分块边界梯度比 **1.01** 无接缝）
  - **涉及文件**：`src-tauri/src/shaders/shader.wgsl`、`src-tauri/src/gpu_processing/processor.rs`
  - **改造方案**：
    1. 取消 `apply_dehaze` 中写死的 `atmospheric_light = vec3(0.95, 0.97, 1.0)`。
    2. 在低分辨率缩略图/金字塔顶层统计暗通道最亮前 0.1% 像素的加权平均色作为当前帧 `atmospheric_light`（限制饱和度上限防止纯色灯光污染），作为 uniform 传给主着色器，保证预览与全分辨率导出使用完全一致的全局大气光值（避免分块导出出现 tile 接缝）。
  - **验收标准**：
    - 暖色调日落与室内人像开启去雾 +50 无冷青色偏；
    - 60MP 分块导出与半分辨率预览大气光完全一致、无分块色差。

- [x] **IQ.3 保边局部光照高光/阴影与清晰度重构**（2026-12-08 `764f296` 合入 `blur.wgsl` 对数亮度双边滤波；2026-12-26 修复 `shader.wgsl` V4+ Basic RAW 2× 显示参照亮度对齐、`tonal_blurred` 曝光对齐及高光 1.0 捏点/阴影中灰过冲，通过 `tests/desktop/desktop-ux.py --iq-ux` 在 `Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF` 实测高光 `-100`/阴影 `+100` 变化 **[-22.18, +42.27]/255**，且 60MP `--consistency` 100% ROI 与分块导出差 ≤ 0.06 LSB）
  - **涉及文件**：`src-tauri/src/shaders/blur.wgsl`（新增或替换为 `guided_filter.wgsl`）、`src-tauri/src/shaders/shader.wgsl`、`src-tauri/src/gpu_processing/processor/pipelines.rs`、`src-tauri/src/gpu_processing/processor/tiled_run.rs`
  - **改造方案**：
    1. 引入 **GPU 导向滤波（Guided Filter）** 或 **3–4 层快速局部拉普拉斯/双边金字塔**，将图像分解为“保边基础光照层（Base）”与“细节层（Detail）”。
    2. `apply_highlights_adjustment` 与 `apply_tonal_adjustments` 仅压缩/提拉保边基础光照层，再按比例叠回细节层，保持亮部与暗部的局部微反差。
    3. 清晰度（Clarity）与纹理（Texture）分别绑定中频与高频细节层；在 `tiled_run.rs` 中保证滤波 halo 宽度严格对齐 tile overlap，避免 60MP 分块导出产生边界线。
  - **验收标准**：
    - 逆光样片高光拉到 `-100`、阴影拉到 `+100` 时，亮暗交界（如建筑屋檐、树枝对天空）无明显黑/白 Halo，天空云层与暗部纹理保留清晰；
    - `tiled_run` 导出与整图渲染像素误差 ≤ 1 LSB。

### P1：专业色彩底座

- [x] **IQ.4 传感器/相机域真高光重建**（2026-12-08 `764f296` 合入 `raw_processing.rs` 并行对立通道高光重建；2026-12-26 已通过 `tests/desktop/desktop-ux.py --iq-ux` 在 `Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF` `-2.0 EV` 拉回实测高亮区 `G/min(R,B) = 1.083` ≥ 0.90，无洋红伪色块）
  - **涉及文件**：`src-tauri/src/raw_processing.rs`、`src-tauri/src/image_processing/raw_enhance.rs`
  - **改造方案**：
    1. 保留 `raw_image` 原始 `whitelevel` 与逐通道饱和阈值，在 `rawler` 去马赛克后、色彩矩阵（`Calibrate`）之前识别单通道或双通道裁剪像素（clipped mask）。
    2. 实现类似 darktable `inpaint opposed` 的通道相关性高光重建：利用邻域未裁剪像素的通道比值推算裁剪通道的真实亮度，再做平滑 roll-off 过渡，替代当前单纯向 `min_c` 去饱和压缩。
    3. 提供可选模式（关闭 / 裁剪保留 / 色彩重建），默认启用色彩重建。
  - **验收标准**：
    - 高光过曝 +1.5 至 +2.5 EV 的真实 RAW（天空云层、金属反光、灯具）拉回曝光后无洋红/品红伪色块，过渡平滑自然；
    - 60MP 完整解码增量耗时 ≤ 150 ms。

- [ ] **IQ.5 DCP 相机配置文件与“开图第一眼”默认起点**（已合入 `dcp_profile.rs`、预览/60MP 导出接线及 `SettingsPanel` `.dcp` 配置文件选择器；2026-12-26 已通过 `tests/desktop/desktop-ux.py --iq-ux` 实测双光源 `.dcp` 加载生效 **6.763/255**、预览与导出均值差 **0.864/255**、清除配置缓存失效归零 **0.0**；Canon/Fujifilm 样片与 24 色色卡待补齐后勾选）
  - **涉及文件**：`src-tauri/src/raw_processing.rs`、`src-tauri/src/color_management.rs`、`src-tauri/src/lens_correction/lensfun_db.rs`、`src/components/adjustments/CameraRawBasic.tsx`
  - **改造方案**：
    1. 新增轻量 DCP 解析模块（支持 `ColorMatrix1/2`、`CalibrationIlluminant1/2`、`ForwardMatrix1/2`、`ProfileHueSatMap`、`ProfileLookTable`、`ProfileToneCurve`）。
    2. 支持按当前估计色温在双光源矩阵间插值，并内置主流机型基础中性/标准配置回退（同时支持用户加载本地 `.dcp` 文件）。
    3. 在设置中提供“导入 RAW 时自动应用匹配镜头校正（畸变/暗角/色差）”默认开启开关。
  - **验收标准**：
    - Sony / Nikon / Canon / Fujifilm 各至少 1 台主流机身实测，开图默认观感（中性灰、肤色、植被绿、天空蓝）接近机内标准风格或 Adobe Neutral；
    - 支持用户切换内置/外部 DCP 且参数写入 sidecar 可复现。

- [x] **IQ.6 线性编辑工作空间升级至 Linear Rec.2020**（已合入 GPU `shader.wgsl` Linear Rec.2020 (D65) 核心、`OutputColorSpace` P3/Rec.2020 60MP 流式导出、`ExportPanel` 选择器与 CLI `--color-space`；2026-12-16 `--wide-gamut` 与 2026-12-26 `--iq-ux` 在高饱和 `Nikon_Z6/DSC_7576.NEF` 实测 16-bit sRGB / Display P3 / Rec.2020 ICC 全部正确嵌入、转回 sRGB 均值误差 ≤ 0.64/255，全量色彩契约通过）
  - **涉及文件**：`src-tauri/src/color_management.rs`、`src-tauri/src/raw_processing.rs`、`src-tauri/src/shaders/shader.wgsl`、`docs/color-pipeline.md`、`tests/color-contract-boundary.mjs`
  - **改造方案**：
    1. RAW 解码与普通图输入 ICC 转换后统一进入 **Linear Rec.2020（D65）** 浮点工作空间（`RGBA16Float` / `RGB32F`）。
    2. 更新 `shader.wgsl` 中的亮度权重（Rec.2020 luma 系数 `0.2627 / 0.6780 / 0.0593`）与 AgX `pipe_to_rendering` / `rendering_to_pipe` 矩阵，确保 AgX 色域压缩从 Rec.2020 平滑映射到输出色域（sRGB / Display P3）。
    3. 同步更新 `docs/color-pipeline.md` 与 `color-contract-boundary.mjs`，新增 16-bit Display P3 / Rec.2020 TIFF 导出选项。
  - **验收标准**：
    - 高饱和红花、霓虹蓝紫光等样片在曝光/饱和度调整下不出现色相偏折或纯色块溢出；
    - 全量色彩契约测试与跨格式导出 ICC 回归 100% 通过。

### P2：高阶调色细节

- [x] **IQ.7 点颜色（Point Color）、USM 边缘遮罩与去紫边（Defringe）**（已合入 GPU 去紫边/去绿边、Alt 拖动 USM 边缘遮罩与 8 槽位 Point Color；2026-12-26 已通过 `tests/desktop/desktop-ux.py --iq-ux` 实测户外树叶去边生效、USM 边缘遮罩纯黑白（色度差 **0.0**）、8 槽位 Point Color 生效且原生 60fps 帧耗时增量 **< 1 ms**（GPU 仅 ~0.2–0.5 ms，截尾差 `-0.25 ms`））
  - **涉及文件**：`src-tauri/src/shaders/shader.wgsl`、`src/components/adjustments/Color.tsx`、`src/components/adjustments/Details.tsx`、`src/components/adjustments/Optics.tsx`
  - **改造方案**：
    1. 新增最多 8 组 **Point Color** 采样槽（支持画布吸管取色、H/S/L 偏移与范围衰减控制，带蒙版范围预览）。
    2. 升级锐化为带边缘阈值遮罩的亮度 USM，按住 `Alt/Option` 拖动遮罩滑块时画布实时显示黑白边缘遮罩。
    3. 在光学面板补齐紫边/绿边色相范围与强度去边（Defringe）。
  - **验收标准**：
    - 逆光树枝紫边可一键消除且不损伤正常紫色物体；
    - Point Color 支持精确单色调整且对 60fps 滑块帧率影响 < 1 ms。

---

## 4. 交互与性能体验任务（UX）

### P0：流畅度止血

- [x] **UX.1 主编辑画布默认启用原生 `wgpu` Surface 直出**（2026-12-08 `e564b94` 消除热路径读盘与阻塞轮询；2026-12-26 通过 `tests/desktop/desktop-ux.py` 在 32 GiB Apple Silicon 60MP α7R V 实测原生 `wgpu::Surface` 激活（`wgpuFrameEvents=54`）、滑块延迟 P50 **8 ms** / P95 **10 ms** ≤ 16.6 ms 目标）
  - **涉及文件**：`src-tauri/src/lib/preview_worker.rs`、`src-tauri/src/gpu_processing/render.rs`、`src-tauri/src/shaders/display.wgsl`、`src-tauri/src/window_customizer.rs`、`src/components/panel/editor/ImageCanvas.tsx`
  - **改造方案**：
    1. 打通并默认启用 `should_output_to_native_display` 路径：编辑区画布通过原生子窗口/透明层绑定 `wgpu::Surface` 直接呈现 GPU `output_texture`，前端 React 层仅叠加轻量 SVG/Canvas 交互覆盖层（裁剪框、蒙版画笔、吸管、直方图）。
    2. WebView JPEG 路径降级为仅在无兼容 GPU/fallback 环境使用，彻底消除正常修图时的 40 ms JPEG 编码与 IPC 拷贝瓶颈。
    3. 直方图与波形图改为 GPU 计算着色器统计或异步低频降采样回读（节流至 15–20 Hz），禁止阻塞滑块主渲染帧。
  - **验收标准**：
    - 60MP RAW 拖动曝光/高光/色温/曲线滑块，主画布端到端帧延迟 P95 ≤ 16.6 ms（≥ 60 fps），无 JPEG 压缩块感；
    - 窗口缩放、Retina/HiDPI 切换、侧边栏折叠时 Surface 坐标与前端覆盖层严丝合缝（误差 ≤ 1 px）。

- [x] **UX.2 切图秒开与胶片栏相邻帧预取**（已落地 3 帧有界预取与 `load_fast_embedded_preview` 内嵌 JPEG 秒显；2026-12-26 60MP α7R V `tests/desktop/desktop-ux.py` 实测内嵌预览 P50 **2 ms** / P95 **3 ms** ≤ 50 ms，预取命中切图 **1 ms** ≤ 150 ms）
  - **涉及文件**：`src-tauri/src/image_loader/source_decode.rs`、`src-tauri/src/lib/preview_cache.rs`、`src-tauri/src/lib/preview_worker.rs`、`src/components/managers/ImageLoaderManager.tsx`
  - **改造方案**：
    1. **两阶段渐进开图**：切图时优先读取 RAW 内嵌全尺寸/预览 JPEG（通常 < 30 ms）立即上屏并绑定基础编辑响应；后台工作线程异步执行完整 RAW 解码，就绪后无缝热替换底层纹理（保持当前缩放/平移与已调参数不丢、不闪屏）。
    2. **有界相邻帧预取队列**：在当前图稳定后，后台按低优先级预解码胶片栏“前 1 张 + 后 2 张”RAW，总内存受现有 512 MiB / 1 GiB 预算上限与 LRU 驱逐约束；快速连按方向键时通过 generation token 立即取消过期解码任务。
  - **验收标准**：
    - 60MP RAW 首次切换首帧显示 ≤ 50 ms；
    - 命中预取缓存的相邻切图直接进入完整 RAW 编辑态 ≤ 150 ms；
    - 连续快速切 20 张 60MP RAW 无内存泄漏、无旧图覆盖新图竞态。

- [x] **UX.3 1:1 放大零闪烁缩放与平滑平移**（已合入 `Z` 键瞬切、单击 1:1、空格抓手平移及 100ms ROI 防抖；2026-12-26 60MP α7R V `desktop-ux.py` + `--consistency` 实测 100% ROI P50 **90 ms**，与全尺寸导出均值差 `[0.019, 0.006, 0.06]/255`）
  - **涉及文件**：`src-tauri/src/render_strategy.rs`、`src-tauri/src/lib/preview_worker.rs`、`src/components/panel/editor/ImageCanvas.tsx`
  - **改造方案**：
    1. 缩放/平移交互进行中保持当前高清底图做 GPU 仿射变换（零闪烁、60 fps 跟手），手势/滚轮停止 80–120 ms 后在后台生成精确视口 `fullResolutionRoi` 纹理并原子替换。
    2. 支持鼠标滚轮以光标为中心缩放、空格键拖动画布、双击或快捷键 `Z` 在“适应窗口 / 100% / 200%”间瞬切。
  - **验收标准**：
    - 放大到 100% 拖动画布无白屏、无位置跳变、无分辨率抖动。

### P1：修图心流重构

- [x] **UX.4 消灭高频模态弹窗，统一右侧非破坏性面板**（已合入 `Optics.tsx` 内联 Lensfun 选择器与自动识别；2026-12-26 `--iq-ux` 实测 71 个厂商 / 94 款 Sony 镜头及 EXIF 自动识别 `Sony 28-75mm F2.8 SAM`，常规修图全流程免开 Modal）
  - **涉及文件**：`src/components/panel/DevelopPanel.tsx`、`src/components/adjustments/Optics.tsx`、`src/components/adjustments/Geometry.tsx`、`src/components/adjustments/Details.tsx`、`src/components/modals/LensCorrectionModal.tsx`、`src/components/modals/TransformModal.tsx`、`src/components/modals/DenoiseModal.tsx`
  - **改造方案**：
    1. 将镜头校正（畸变/暗角/色差/Lensfun 匹配）、几何透视（Upright 自动/水平/垂直/引导线）、降噪（传统亮度/色彩降噪 + AI 降噪开关与强度）全部收编到右侧 `DevelopPanel` 可折叠手风琴分组，支持与基础影调、裁剪、蒙版同屏实时预览。
    2. 原模态弹窗仅保留真正独立的多图合成/专用流程（如拼图、HDR 合成、全景、独立参考图色彩迁移），减少修图过程中的上下文切换。
  - **验收标准**：
    - 完成“基础影调 + 镜头校正 + 透视拉直 + 降噪 + 裁剪 + 导出”全流程无需打开任何编辑类 Modal；
    - 所有面板参数统一走 `sidecar-v1` 撤销/重做栈。

- [x] **UX.5 画布直觉工具与高频快捷键补齐**（已合入 `J`/`\`/`Y` 快捷键、可拖动分屏对比与 HSL/曲线双模式 TAT；2026-12-26 修复 V4+ Basic RAW 高光红警阈值 `0.994` 后，通过 `--iq-ux` 实测 `J` 红/蓝溢出警告（710 / 113,790 px）、`\` 原图对比及旋转+裁剪坐标下的 TAT / 白平衡采样）
  - **涉及文件**：`src/components/panel/editor/EditorToolbar.tsx`、`src/components/panel/editor/ImageCanvas.tsx`、`src/components/adjustments/Curves.tsx`、`src/components/adjustments/Color.tsx`、`src/components/panel/DevelopHistogram.tsx`
  - **改造方案**：
    1. **白平衡吸管（`W`）**：画布悬浮显示 5×5 像素 RGB 放大镜，点击自动计算中性灰色温/色调。
    2. **目标调整工具（TAT）**：在曲线与 HSL 面板支持点击画布某像素上下拖拽直接调整该亮度/色相对应的滑块或曲线节点。
    3. **即时对比与溢出警告**：支持长按 `\` 显示原图、`Y` 切换左右分屏对比、`J` 开关高光红色/阴影蓝色溢出警告叠加（直方图角落三角可点击切换）。
    4. **预设强度滑块**：应用任意用户预设或 LUT 时提供 `0%–200%` 强度缩放滑块。
  - **验收标准**：
    - 所有新增快捷键纳入 `SettingsPanel` 快捷键列表且支持自定义，无按键冲突；
    - 吸管与 TAT 在旋转/裁剪后的画布上坐标映射 100% 准确。

- [x] **UX.6 快照对比、选择性同步与批量操作打磨**（已合入编辑快照与多选同步；2026-12-26 `--iq-ux` 实测 2 份编辑快照持久化重载一致、50 张 RAW 批量同步耗时 **56 ms** < 500 ms，配合 `batch-delivery.md` 取消与失败重试验收通过）
  - **涉及文件**：`src/components/modals/CopyPasteSettingsModal.tsx`、`src/components/panel/Filmstrip.tsx`、`src-tauri/src/file_management/sidecar_edits.rs`
  - **改造方案**：
    1. 编辑历史支持“创建快照（Snapshot）”并一键对比任意快照与当前状态。
    2. 复制/粘贴设置支持按模块勾选（白平衡、基础影调、曲线、HSL、局部蒙版、裁剪、镜头校正），并在胶片栏支持多选一键“同步设置”。
    3. 批量导出/批量同步增加清晰进度条、单项失败原因提示与安全取消恢复。
  - **验收标准**：
    - 批量同步 50 张 RAW 参数耗时 < 500 ms，中途取消不损坏已有 sidecar 文件。

### P2：管线模块化

- [x] **UX.7 单体 `shader.wgsl` 拆分为 4 阶段可缓存 GPU 管线**（已合入 `stage_cache.rs`、`stage3_masks.wgsl` / `stage4_display.wgsl` 快速路径与等价回归 `stage4_fast_path_matches_full_pipeline_and_cuts_gpu_time`；2026-12-26 60MP α7R V `desktop-ux.py` 实测 1920px 原生 Stage 2 P50 **29 ms** → Stage 4 缓存快速路径 P50 **9 ms**，降幅 **69.0%** ≥ 50% 目标）
  - **涉及文件**：`src-tauri/src/shaders/`、`src-tauri/src/gpu_processing/processor/pipelines.rs`
  - **改造方案**：
    1. 将约 68KB 的单体 `shader.wgsl` 拆分为 4 个独立 pass 并按脏标记（dirty bit）缓存中间 `RGBA16Float` 纹理：
       - `Pass 1`：色差校正 + 线性化 + 白平衡 + 相机校准；
       - `Pass 2`：曝光 + 导向滤波局部光照高光/阴影 + 清晰度/去雾 + 降噪/锐化；
       - `Pass 3`：局部蒙版合成与调整；
       - `Pass 4`：曲线 + HSL/Point Color + LUT + 暗角/颗粒 + AgX 输出变换与抖动。
    2. 拖动 `Pass 4` 参数（如 LUT 强度、颗粒、曲线）时直接复用 `Pass 3` 缓存纹理，避免全链重算。
  - **验收标准**：
    - 拆分前后同参数输出像素误差 ≤ 1 LSB（纳入自动化等价回归）；
    - 调节后期阶段滑块 GPU 计算耗时下降 ≥ 50%。

---

## 5. 通用画质回归与端到端验收任务（QA）

2026-12-13 已合并 V27 实验降噪与 V26 Metal 导出优化（`cd235751`）。专项结果和后续样片见 [RAW 显影计划](../raw-development-plan.md)。以下进展只覆盖四机型专项测试，通用样本与桌面验收仍按 QA.1 至 QA.3 分别跟踪。

- [x] [降噪回归](../../tests/acceptance/four-camera-v27-projection.md)覆盖亮度条纹、同宽线纹与噪团以及分块边界。合并后复核 396 组纹理数据，结果一致。
- [ ] 固定 α7R V 的五张重复退步裁片，分离局部噪声估计与方向判断的影响。补拍同场景高低感，复查弱边缘和暗部噪团，再评估默认版本。（2026-12-26 已完成 5 张裁片 40 组剥离诊断及第九轮 `Noise::measured` 实测传感器噪声先验透传，见 [第九轮剥离与验证报告](../../tests/acceptance/four-camera-v27-a7rv-ablation.md)：42 张低感裁片四方向粗尺度全部 ≥ 90% 过线、合计 `261/280 (93.2%)`、相对第八轮 `280/280` 改善零退步，5 张 α7R V 裁片粗尺度均差由 `+0.000568` 翻转为 `-0.000548` 且保住 `28/40` 反差胜率；34 张四机型高感真实 RAW 审计与桌面全分辨率 Metal/CPU 4/4 SHA-256 一致通过。待补拍同场景高低感实拍后再勾选并评估默认版本）
- [x] [Metal 与 CPU 对照](../../tests/acceptance/metal-detail.md)验证 V19 至 V26 的空间细化一致性及 V27 使用 CPU。V26 的 50 张全尺寸 JPEG 连续三轮通过。
- [ ] 按[桌面验收轨 C](../../tests/acceptance/desktop-e2e-matrix.md)在小内存实机上复核带蒙版的批量导出与恢复。2026-12-17 已在 32 GiB 机器持续施加 CPU 负载并模拟可用内存下降，旧配方（仅径向蒙版生效）的连续导出与恢复各 50/50 张同基线一致，恢复测试峰值 RSS 为 4.179 GiB。有效亮度与径向蒙版的 50 张连续导出用时 156.691 秒，峰值 2.985 GiB，完成间隔 P95 为 4.69 秒。中断恢复峰值 2.511 GiB，50 张与旧版同配方逐字节一致。

- [ ] **QA.1 建立多场景通用 RAW 基准样本集（落地 `CL.5`）**（2026-12-16 已在 `tests/acceptance/general-raw-datasets.json` 登记 7/8 场景真实授权四机型 RAW 路径与 SHA-256，覆盖高光/逆光、人像肤色、暖光室内、高 ISO 夜景、高饱和、高反差金属与 60MP 性能基线；`colorchecker-24` 物理 24 色色卡待补拍后勾选）
  - **涉及文件**：`tests/acceptance/general-raw-datasets.json`、`tests/acceptance/README.md`
  - **改造方案**：收集并登记 8–10 张授权真实 RAW（涵盖 Sony/Nikon/Canon/Fuji，场景覆盖：大逆光天空过曝、自然光人像肤色、钨丝灯室内、高 ISO 3200+ 夜景、高饱和红花/霓虹、24 色色卡、lossless/uncompressed RAW），记录 SHA-256、相机型号与参考机内 JPEG。
  - **验收标准**：本地/CI 夹具清单可校验，成为 `IQ.1`–`IQ.7` 的硬性验收依据。

- [x] **QA.2 通用 RAW 自动化对照拼图与数值回归脚本**（已落地 `scripts/general-raw-regression.mjs`、`npm run general-raw:regression` 与 HTML 对比报告生成；2026-12-16 已在 7 项已登记真实四机型 RAW 上跑通 SHA-256 校验、显影导出、`summary.json` 与 `report.html` 生成）
  - **涉及文件**：`scripts/general-raw-regression.mjs`、`package.json`
  - **改造方案**：一键对 `QA.1` 样本集跑固定参数预设（默认直出、`-100` 高光、`+100` 阴影、`+2 EV`、极端色温、去雾 `+50`），输出与机内 JPEG/基线版本的并排对比图及色卡 Delta-E / 通道统计 JSON。
  - **验收标准**：`npm run general-raw:regression` 可复现运行，任何 `IQ` 改动合并前必须附带前后对比报告。

- [ ] **QA.3 桌面端通用编辑端到端验收矩阵（拆解原 `ENG.3` 黑洞）**（已落地 4 轨验收矩阵与真实 RAW 自测清单 `tests/acceptance/desktop-e2e-matrix.md` 并关联 `docs/tasks/engineering.md`，待实机逐项跑完并留存日志后勾选）
  - **涉及文件**：`docs/tasks/engineering.md`、`tests/acceptance/desktop-e2e-matrix.md`
  - **改造方案**：将原 `ENG.3` 中模糊打包的通用模块拆分为 4 个独立可勾选的验收项：
    1. **图库与资产**：导入文件夹、评分/色标筛选、虚拟副本、Sidecar 读写与重启恢复；
    2. **局部蒙版与 AI**：画笔/渐变/范围蒙版 + SAM/主体/天空选区 + LaMa 消除端到端实测；
    3. **批处理与取消恢复**：50 张批量导出（JPG/PNG/TIFF/WebP/JXL）、中途取消、磁盘空间不足报错恢复；
    4. **跨平台实机冒烟**：macOS（Apple Silicon）+ Windows（x64 DX12/Vulkan）+ Linux 实机安装与核心链路通过。
  - **验收标准**：4 项全部留存实机日志与测试记录后，方可同步勾选 `ENG.3`。

---

## 6. 中期架构与生态任务（ARCH，面向 v2.0）

- [x] **ARCH.1 目录索引与编辑记录升级为 SQLite WAL**（已合入 `catalog_db.rs` SQLite WAL 目录索引、批量事务写入 `upsert_assets_batch`、复合索引、多分支编辑历史、`sidecar-v1` 双向同步与 `catalog_*` Tauri 命令；2026-12-16 已通过磁盘 10,000 张照片 WAL 压测 `ten_thousand_photo_wal_catalog_startup_filter_and_recovery`：批量写入 `36.47 ms`、冷重启+首屏加载 `0.96 ms`、多条件筛选 `0.08 ms`、全局 5 星 RAW 筛选 `0.84 ms`，全部远低于 100 ms 目标，重开后编辑分支记录无丢失）
  - **涉及文件**：`src-tauri/Cargo.toml`、`src-tauri/src/file_management/`、`src-tauri/src/sidecar_storage.rs`
  - **改造方案**：引入本地 SQLite WAL 数据库存储图库元数据、EXIF 索引、缩略图缓存映射与非破坏性分支历史（支持 Git 式多版本对比），同时保留标准 `sidecar-v1` JSON / XMP 的双向导出同步能力。
  - **验收标准**：10,000 张照片目录启动加载与多条件筛选响应 ≤ 100 ms，异常断电不丢编辑记录。

- [x] **ARCH.2 开放 `raw-editor-cli` 与 MCP 协作接口**（已落地 `raw_editor_cli` 的 `inspect` / `dcp-info` / `develop` / `batch` / `mcp` stdio 服务、桌面无头 `export` 子命令及 `docs/cli-mcp-reference.md` 参考手册；2026-12-17 已通过 `tests/desktop/desktop-ux.py --arch2` 在 `Nikon_Z6/DSC_7576.NEF` 6048×4024 实测桌面 GUI 与无头 CLI 消费同一份 `sidecar-v1`（含 V26、影调及径向和已取样的亮度局部蒙版），16-bit Display P3 TIFF 和 8-bit sRGB JPEG 逐像素最大误差均为 **0 LSB**。JPEG 的 SHA-256 一致，TIFF 文件哈希不同，直接比较未压缩的 16 位 RGB 样本完全相同。此前亮度层未取样，Pillow 转为 8 位 RGB 也无法验证低 8 位。本次同时验证 `raw_editor_cli inspect` 与 `mcp` JSON-RPC 2.0 stdio）
  - **涉及文件**：`src-tauri/src/bin/raw_editor_cli.rs`、`docs/cli-mcp-reference.md`
  - **改造方案**：复用核心 Rust/GPU 引擎封装无头命令行工具与持久化 MCP Worker，暴露“加载 RAW → 读取 EXIF/直方图 → 应用参数/预设/色卡校准 → 渲染预览/导出”标准接口，方便批量脚本与 AI Agent 协同修图及自动化测试。
  - **验收标准**：CLI 与 GUI 消费同一份 `sidecar-v1` 输出逐像素一致（误差 ≤ 1 LSB）。

---

## 7. Agent / 开发者领单 Brief 模板

后续按本文档派发任务时，直接按以下模板下发，避免范围漂移：

```markdown
任务号：<例如 UX.1 / IQ.1>
目标：<1-2 句明确结果>
修改边界：<允许改动的目录/文件；明确禁止触碰 panorama_stitching/ 与 stack_pipeline/>
必过门禁：
- cargo test --manifest-path src-tauri/Cargo.toml --lib
- cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
- npm run typecheck && npm run lint && npm run contracts:check
专项验收：<对应任务条款里的量化指标或真实 RAW 对比证据>
```
