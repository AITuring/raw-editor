# 色彩管线契约

> [返回项目进度与任务总览](project-progress.md#render) · 专项文档。本文维护颜色语义、ICC与验证合同；当前进度与缺口汇总在总览CL条目。

2026-12-12 更新。本文记录桌面预览与导出的精度边界。实拍样片只能验证处理链路，机型校色还需配对参考图。

## 固定术语

- **sRGB 编码值**：使用 IEC 61966-2-1 分段传递函数、供显示或文件编码使用的数值。
- **线性 sRGB**：使用 sRGB/D65 原色，但数值与光强保持线性关系的工作数据。
- **输出 sRGB**：已经过 tone mapping、sRGB OETF 和最终显示域操作，可写入 8/16 位文件的数值。

CPU 的唯一标量实现是
[`color_management.rs`](../src-tauri/src/color_management.rs) 中的
`srgb_to_linear_channel` 与 `linear_to_srgb_channel`。WGSL 必须使用相同的 0.04045、
0.0031308、12.92、0.055 和 2.4 契约。`npm run color-contract:check` 会阻止 CPU 端出现第二套
实现，并检查 RAW 分支、主 shader、flare shader、GPU 输出和导出 ICC 边界。

普通图片的嵌入 RGB ICC 由 `image` 解码器读取，再由纯 Rust `moxcms` 通过线性 Rec.2020 转换到扩展 sRGB 编码。负通道使用 sRGB 线性段延伸，正通道可超过 1。profile
解析上限为 4 MiB。矩阵型 profile 优先原地转换，LUT 型 profile 才分配临时输出缓冲。无 profile、
畸形 profile 或当前不支持的非 RGB profile 会记录警告并退回兼容的 sRGB 假设，不得影响文件解码。

## 当前数据流

| 阶段                     | 输入与处理                                                                                       | 输出契约                                                     | 当前验证                                               |
| ------------------------ | ------------------------------------------------------------------------------------------------ | ------------------------------------------------------------ | ------------------------------------------------------ |
| 马赛克 RAW 开发          | rawler 执行黑/白电平、白平衡、去马赛克与 `Calibrate`，RAW Editor 明确移除 `ProcessingStep::SRgb` | `RGB32F` 线性 sRGB/D65，保留矩阵产生的负通道和高光余量 | 静态边界检查；单个授权 α7R V 长曝光样片的范围化检查    |
| LinearRaw                | 默认 `auto` 认为解码值已经线性；仅 `gamma`/`gamma_skip_calib` 模式先按标准 sRGB EOTF 解码        | 与普通 RAW 相同的线性浮点数据                                | 0.5 → 0.21404114 单元测试；已移除旧的 3.0 指数         |
| RAW 内嵌预览 | 仅供临时显示，完整解码失败时保留只读预览。桌面端可显式另存预览 JPEG，不写入完整显影缓存 | 独立 sRGB JPEG，另存按内嵌预览尺寸重新编码 | 仅含 JPEG 的 NEF 测试、混合批量测试 |
| JPEG/PNG/TIFF 等普通输入 | `image` 读取嵌入 RGB ICC，`moxcms` 转换为编码 sRGB；无效/缺失 profile 兼容回退为 sRGB 假设       | `RGB32F` 或 `RGBA32F` 扩展 sRGB 编码，独立保留透明度                   | 内存生成的 Display P3 JPEG/PNG/TIFF 与回退测试         |
| 几何与修复区块           | 几何操作保持现有编码语义；修复区块按 `isSrgbEncoded` 决定是否通过统一 LUT 转线性                 | 交给 GPU 前，RAW/线性区块保持线性，普通图片保持 sRGB 编码    | `color-contract:check` 检查 LUT 来源                   |
| GPU 上传与入口           | 预览用 `RGBA16Float`，高精度导出用 `RGBA32Float`。普通图片执行 WGSL EOTF，RAW 直接通过                               | 线性 sRGB 浮点纹理                                           | RAW/非 RAW shader 分支静态回归                         |
| 线性编辑                 | 曝光、基础影调、局部调整、降噪、锐化在线性域执行；饱和度/自然饱和度在 Linear Rec.2020 (D65) 宽色域核心执行 | 线性 sRGB / Linear Rec.2020 宽色域核心，tone mapping 前保留高光余量 | CPU/WGSL 公式、Rec.2020 矩阵往返与路由回归；节点级参考图仍需扩充 |
| 显示域编辑与预览         | AgX 或基础 RAW 映射产生显示值；随后应用 sRGB OETF、曲线、LUT、颗粒、裁切警告和抖动               | `RGBA8Unorm` 输出 sRGB，最终写入时钳制到 0…1                 | 主 shader 输出格式与钳制边界检查                       |
| WebView 预览             | 将 GPU 预览像素编码为 JPEG，通过二进制 IPC 展示；核心预览、预设、LUT 与缩略图写入 ICC  | 带固定 sRGB v4 ICC 的 sRGB 编码字节                          | ICC 往返单元测试、二进制传输与静态边界检查             |
| 文件导出                 | 高精度流式输出在线性空间中变换到目标原色，再限制目标范围、应用传递函数并量化    | JPEG、PNG、TIFF、WebP、JPEG XL 嵌入对应 sRGB / P3 / Rec.2020 ICC | 各格式尺寸与宽色域 ICC 往返单元测试                    |
| 原生显示                 | 显示 shader 原样采样输出纹理，WGPU surface 显式声明 `SurfaceColorSpace::Srgb`，由系统合成器映射  | 平台管理的 SDR sRGB surface                                  | 配置边界检查；不重复执行应用侧显示 profile 变换        |

### 桌面导出的精度选择

预览和导出共用编辑着色器。预览、普通 8 位 sRGB 和 HDR 增益图保留原有 8 位输出。以下 SDR 流式导出切换到浮点输入和输出。

- PNG 或 TIFF 选择 16 位。
- JPEG、PNG、TIFF 或 WebP 选择 Display P3、Rec.2020 或输出锐化。

浮点路径绕过显示用的 8 位抖动和最终 sRGB 钳制。几何采样和 GPU 主输入保持单精度，模糊辅助纹理仍为半精度。每次上传最多 64 行，按 512 行回读浮点条带，条带字节上限与原先 2048 行的 RGBA8 相同。GPU 仍需容纳整张输入纹理，输入显存约为每像素 16 字节。切换精度时重建不兼容的纹理缓存。

[浮点行处理](../src-tauri/src/export_processing/float_output.rs)在线性光下进行 Lanczos 缩放、输出锐化和水印合成。缩放与模糊采用预乘透明度，锐化保持原始 alpha。主图只在行编码前量化一次。PNG 和 TIFF 的 16 位输入都使用大端 RGBA 样本。TIFF 在需要时写入独立透明通道。当前三种 SDR 输出都采用 sRGB 传递函数，Rec.2020 指原色，未启用 PQ 或 HLG。

AgX、激活的 HSL、曲线和 LUT 有各自的有效范围，仍可能限制色域。独立 CPU 工具、DNG、AVIF、JPEG XL 和 HDR 增益图没有切换到这条浮点路径。

## 检查导出结果

运行 `npm run develop-output:check`。该命令需要本机桌面环境和 GPU。测试在临时目录生成色块、灰阶和仅包含内嵌预览的故障样片，检查实际文件中的 ICC、色值、风格强度、选区和批量结果。无 GPU 时可用 `cargo test --manifest-path src-tauri/Cargo.toml --test develop_output` 运行 CLI 部分。

[桌面端到端测试](../src-tauri/tests/develop_output.rs)要求 4096 级灰阶跨分块严格递增，最大误差不超过 2 个 16 位码值，并逐值回读透明度。Display P3 和 Rec.2020 各取三个高饱和色块，校验 ICC 和每个通道的回读误差。不同进程生成的 ICC 只忽略头部的创建时间。

## 已知缺口

1. **嵌入输入 ICC**：当前闭环覆盖解码器暴露的 RGB 与灰度（Gray）ICC profile（限制为 4 MiB），以及无 `iCCP` 块时的全范围 SDR RGB PNG `cICP`（CICP-only，如 Display P3 / Linear sRGB / BT.2020）。CMYK、HDR（PQ/HLG）或窄范围 CICP、畸形/超限 profile 仍显式记录警告并按 sRGB 兼容回退，且不破坏原像素与解码流程。
2. **显示器 ICC**：日常 SDR 显示依赖 WebView/系统合成器根据 sRGB ICC 或 sRGB surface 做逐显示器
   映射。应用尚未提供自定义显示 profile、软打样、纸张/油墨模拟或显示 profile 调试覆盖。
3. 核心编辑 JPEG、旧 HDR、旧全景、降噪、批量几何校正及底片反转预览均已统一通过 `color_management.rs` 嵌入固定 sRGB v4 ICC（同批非基础编码 sRGB 保存路径亦同步写入 ICC，线性 RAW 降噪 TIFF 明确保持未标 sRGB）；AVIF 导出因上游 `image` crate 编码器接口尚未暴露 `set_icc_profile`，暂依赖默认 BT.709/sRGB 信号。
4. `apply_cpu_default_raw_processing` 只服务原图对比等旧 CPU 路径，是显示近似，不是主 RAW
   管线的参考实现。
5. 用户授权的 Sony α7R V `DSC05363.ARW` 已完成范围化的真实管线画质、本机 60MP CPU 预览/导出
   基线；它没有色卡或配对参考，只覆盖有损压缩长曝光，不能替代日光、钨丝灯、高 ISO、欠曝、
   高饱和光、lossless-L、uncompressed 以及应用内 GPU 预览/导出的一致性验收。

## 修改规则

- 新增 CPU 转换必须复用 `color_management.rs`，不得复制传递函数常量。
- 修改工作原色、传递函数、tone mapper 顺序或 RAW/非 RAW 标志含义时，必须同步更新本文、
  Rust 数值测试、WGSL 边界检查和预览/导出对照；若旧 sidecar 的像素语义发生变化，还必须增加
  schema 版本或迁移规则。
- 修改输入或显示 ICC 时，应保留非 sRGB profile 的确定性内存测试，并分别验证 WebView、原生
  WGPU surface 和各导出格式；不能只检查 ICC 标签存在。
