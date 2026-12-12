# RAW Editor 显影与导出质量复核

2026-12-12 · `v1` 工作区，基于 `be28c1e0`，包含本地开发面板调整。本文补充[原有功能清单](camera-raw-19-gap-audit-2026-12-09.md)，聚焦从打开照片到导出文件的实际结果。建议先修复会造成错误输出的路径，同时建立固定样片基线，再调整默认显影。

## 第一阶段修复记录

以下同图结果和缺陷表保留修复前的基准。第一阶段的代码改动如下。

- 彩色风格强度超过 100% 时按原差值的一半继续增加。旧编辑中超过 100% 的数值会开始生效。如需复现旧效果，将强度设回 100%。黑白风格封顶 100%。
- 植被、水面、前景肤色色域支持 HSL 参考色，兼容旧版负坐标预设，手动点取后以取样点为准。前景肤色由前景与颜色相交构成，单独创建一组。旧照片中之前未生效的预设可能改变画面。
- CLI 与 MCP 读取输入 ICC，转换并嵌入目标 ICC。RAW 解码失败时，内嵌 JPEG 仅供浏览或桌面端另存预览。另存不会覆盖已有文件。混合批次保留成功项并报告失败。
- 使用 `npm run develop-output:check` 复测实际导出的像素与退出码。测试路径见 [develop_output.rs](../src-tauri/tests/develop_output.rs)。另用 Nikon Z 7 II 的 `DSC_6479.NEF` 副本验证了 150% 中性风格全尺寸 JPEG 导出，结果为 8256 × 5504，源文件 SHA-256 未变。

复测时，同一灰阶的中性风格 100% 输出与修复前逐字节相同，150%、200% 各自不同。三档红通道取值数分别为 208、201、194，反映中性风格对反差的压缩。4 项端到端测试通过，覆盖三种 ICC 往返、两条混合批处理路径及强度和颜色选区。前景肤色用合成色块和交集测试，尚未用真人照片评估前景模型。

第一阶段未修改高位深渲染、默认显影曲线或 AI 模型。下文有关这些项目的建议仍然适用。

## 第二阶段浮点导出复测

第一阶段已推送到 `origin/v1` 的 `e75a75d9`。以下为其后本地开发版在 macOS Metal 上的结果。原有缺陷表保留改造前记录，当前实现范围见[色彩管线](color-pipeline.md)。

| 检查 | 结果 |
| --- | --- |
| 同一 4096 × 32 灰阶 PNG 转 TIFF | 红通道从 256 个不同值提高到 4096 个 |
| 跨横向分块和纵向条带的 4096 × 515 灰阶及透明度 | 16 位 PNG、TIFF 都严格递增，灰阶最大误差 0，抽查行的 alpha 逐值一致 |
| 旋转 90°、曝光 −0.5 EV、Display P3 TIFF | 输出 32 × 4096，红通道仍有 4096 个不同值 |
| 带 ICC 的 P3、Rec.2020 高饱和三原色色块 | 回读 ICC 匹配，最大通道误差分别为 43、21 个 16 位码值 |
| Z 7 II 样片，中性风格 150%，Display P3 TIFF | 8256 × 5504，RGB 各 16 位，红通道 49182 个不同值，ExifTool 验证通过 |

同一 NEF 从 2048 行改为 512 行回读后，解码像素哈希一致。两次 512 行测试用时 3.80 和 6.76 秒，峰值内存约 3.47 和 2.32 GiB。测试期间还有编译任务，这些数字只反映单次运行。原片与副本 SHA-256 一致。系统 libtiff 在新旧 TIFF 上均提示不识别 Predictor 标签 317，像素可完整读回。此次测试覆盖文件精度，未用实拍色卡验证相机色彩准确度。

## 四机型扩展复测

已完成 [64 张实拍样片的双版本对照与降噪抽测](../tests/acceptance/four-camera-baseline.md)。通用场景清单已登记 4 项。下文的 0 项为初次审计时的状态。

## 同图结果

使用本机 `output/camera-raw-workflow-check/` 留存的验收记录、XMP 和两张 Display P3 JPEG。原片为 Nikon Z 7 II 的 `DSC_6479.NEF`，ISO 1250，8256 × 5504。两张成片由 12 月 10 日的 Camera Raw 18.5 和当时的项目测试包分别导出。本次重新读取成片，未重新操作 Adobe 软件。

用 ExifTool 检查，两份 ICC 的 RGB 三原色矩阵接近。用 CoreGraphics 将两张图分别解码到 8 位 Display P3，在同一传递函数和 D65 白点下，从线性 RGB 计算相对亮度 Y，再计算全图每个像素的 CIE L*。各列为独立分布统计，L* 越高越亮。

| 成片 | 第 5 百分位 | 中位数 | 第 95 百分位 | 均值 |
| --- | ---: | ---: | ---: | ---: |
| Camera Raw 18.5 | 9.35 | 28.30 | 63.66 | 35.42 |
| RAW Editor 测试包 | 9.00 | 20.72 | 46.40 | 26.54 |

该图暗端接近，中间调和亮部差距更大。旧记录里纸面取样两边都接近中性，但明度不同。两边各自使用白平衡吸管，镜头校正、配置文件和曲线未严格统一。这组数据不能说明谁更准确，不能换算成全局曝光补偿，也不能用于机型排名。

下一轮将同一原片分成两组。第一组保留各自默认设置，评价打开后的观感。第二组固定构图、白平衡中性参考、镜头校正、锐化、降噪和输出空间，分别记录相机校准后、基础曲线后、最终输出的灰阶与色块。色卡用已知参考值计算 ΔE00，普通场景只做相对比较。书画样张单独看纸白、墨色层次和细线边缘。

## 当前代码实测

从工作区离线构建 `raw-editor` 和 `raw_editor_cli`。使用临时应用目录，在本机 Metal 上执行 `raw-editor export <输入> --output <输出> --format tiff --adjustments <参数文件>`，由 libtiff 回读全部样本。以下测试直接输入 JSON，覆盖应用导出路径，未模拟界面点击。

| 用例 | 对照与结果 |
| --- | --- |
| 16 位 RGB PNG，4096 × 32，每行从 0 到 65535 均匀递增 4096 级 | 空参数导出的 TIFF 为每通道 16 位。红通道只有 256 个不同值，全部 RGB 样本均为 257 的整数倍。libtiff 回读时对标签 317 发出警告，所有行读取成功。 |
| 同一灰阶，`cameraProfile` 为 `neutral`，依次设置 `cameraProfileAmount` | 0%、50%、100% 各有 256、227、208 个红通道取值。100%、150%、200% 三份 TIFF 的 SHA-256 一致。 |
| 512 × 128 左绿右蓝色块，RGB 分别为 (76,174,61)、(78,142,188)，颜色蒙版曝光 +1.5 EV | 按面板直接创建的植被、水面参数分别导出，文件哈希均与无蒙版一致。仅将植被取样坐标从 (−10000,−10000) 改成 (100,65) 后哈希改变。前景肤色的颜色子蒙版有同样的代码问题，未验证整个人物选区。 |

另执行 `npm run typecheck`、`npm run contracts:check`（27 项）以及 18 项定向 Rust 测试，均通过。沙箱内 3 项 GPU 测试找不到 Metal 设备，随后在本机使用同一测试程序重跑全部 18 项通过，覆盖 GPU 色彩传递、HDR 增益、高光过渡、分块蒙版、DCP 和编码位深。这些检查尚未覆盖上表的完整操作组合。

## 需要先修的路径

| 问题 | 代码依据与影响 | 建议改法与验收 |
| --- | --- | --- |
| 高位深与宽色域输出 | [主着色器](../src-tauri/src/shaders/shader.wgsl#L240)在[末尾](../src-tauri/src/shaders/shader.wgsl#L2179)加 8 位抖动并钳制。[流式导出](../src-tauri/src/export_processing/export_render.rs#L464)从 RGBA8 sRGB 转目标色域，[TIFF](../src-tauri/src/export_processing/tiff_streaming.rs#L112)和 [PNG](../src-tauri/src/export_processing/streaming_encoders.rs#L354)把样本乘 257。文件可有 16 位，已经损失的色阶与色域无法恢复。 | 独立保留快速预览。导出从浮点工作数据分支，检查[前段钳制](../src-tauri/src/raw_processing.rs#L206)，在目标色域完成映射和传递函数，最后按位深量化。缩放、水印、锐化和分块也要保留精度。用 4096 级灰阶检查有效色阶、单调性和误差，再用 sRGB 之外、P3 之内的色块检查色度。 |
| 命令行 ICC 错标 | [CLI](../src-tauri/src/bin/raw_editor_cli.rs#L99)转换像素后仍使用[固定嵌入 sRGB 的编码器](../src-tauri/src/color_management.rs#L658)。本次用 `public/favicon.png` 运行 `develop --color-space display-p3`，JSON 报告 P3，ExifTool 和 sips 读出 sRGB。桌面端留存的 P3 成片没有这一错标。 | CLI 按目标空间绑定 ICC，复用桌面端的色彩转换与编码逻辑。测试 sRGB、P3、Rec.2020 三种输出的 ICC 和回读色值。 |
| RAW 解码降级 | [解码失败或异常](../src-tauri/src/image_loader/source_decode.rs#L169)时，若能提取内嵌图，会将其[线性化并乘 0.4](../src-tauri/src/image_loader/source_decode.rs#L393)。[导出](../src-tauri/src/export_processing/batch_export.rs#L339)复用缓存或同一解码入口。存在将内嵌 JPEG 当完整 RAW 继续处理的风险，尚未用故障样片复现。 | 让解码结果携带来源、实际尺寸与失败原因，缓存和导出保留这些信息。允许浏览，明确提示降级，完整 RAW 导出应报错，另提供显式导出预览的选项。测试解码失败、取消、重新打开和批量部分失败。 |
| 预设蒙版缺少有效参考色 | [前端初始化坐标为负数](../src/components/panel/right/MasksPanel.tsx#L265)，[植被、水面和前景肤色](../src/components/panel/right/MasksPanel.tsx#L375)只补 HSL 等字段。[Rust 参数](../src-tauri/src/mask_generation/parameters.rs#L110)不读取这些 HSL 字段，[整图](../src-tauri/src/mask_generation/range_masks.rs#L155)和[分块](../src-tauri/src/mask_generation/composition.rs#L253)都拒绝负坐标。直接创建时颜色子蒙版无法按预设生效。 | 将“点取样”和“显式参考色”定义为两种输入，统一坐标、单位和颜色空间。用绿色、蓝色、肤色、灰色分区测试选区覆盖，再验证交集、拖放、重新打开和导出。保留色域命名。语义分割单独开发。 |
| 配置强度超过 100% 无效 | [前端](../src/components/panel/right/ControlsPanel.tsx#L466)允许 0–200%。[着色器](../src-tauri/src/shaders/shader.wgsl#L2020)先把结果混到 100%，再取目标与已混合结果之差，差值已为零。 | 保存混合前的像素，用原始差值做受控外推。黑白等不宜外推的风格限制范围。用非中性色块测 0、50、100、150、200 五档，并定义旧编辑参数的兼容行为。 |

## 开发顺序与验收

1. **先建立可重复的失败用例。** [通用 RAW 清单](../tests/acceptance/general-raw-datasets.json)有 8 类场景，本次 `npm run general-raw:check` 显示 0 个已登记。仓库另有专项样片，不能据此推断整个项目没有实拍验证。[当前脚本](../scripts/general-raw-regression.mjs#L105)允许无样片通过检查，即便填入文件，也只调用 [CPU 近似显影](../src-tauri/src/bin/raw_editor_cli.rs#L76)，记录数值后直接标记成功。保留快速结构检查，另设严格画质任务，接入[桌面共用的无界面导出](../src-tauri/src/export_processing/batch_export.rs#L562)，固定原片哈希、配置文件、编辑参数、软件版本和基准图。缺样本、缺指标和超阈值要分别报告。已有 NEF 先纳入独立冒烟测试，按实际拍摄条件补齐其他场景。
2. **先修小范围错误，并行改造导出。** 优先处理 ICC、降级提示与导出保护、蒙版参数、强度滑杆。精度改造从无缩放、无水印 TIFF 开始，再覆盖 PNG、输出锐化、缩放、分块、水印与透明边缘。现有[位深测试](../src-tauri/src/export_processing/tests/encoded_formats.rs#L101)直接把 RGB16 交给编码器并检查文件类型，需补从渲染到解码回读的测试。可参考 [darktable 的工作与输出色彩空间划分](https://docs.darktable.org/usermanual/development/en/special-topics/color-pipeline/color-spaces/)和 [Camera Raw 的输出设置](https://helpx.adobe.com/camera-raw/desktop/get-started/overview-and-setup/camera-raw-settings.html)。
3. **校准机型，再调整风格。** 项目已经有 [DCP 双光源矩阵、色相饱和度表和曲线](../src-tauri/src/dcp_profile.rs#L114)。[六种面板选项](../src-tauri/src/shaders/shader.wgsl#L1998)属于通用风格，[DCP 载入](../src-tauri/src/image_loader/source_decode.rs#L128)未见型号匹配校验。参考 [Camera Raw 按机型提供匹配配置](https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/adjust-color-rendering-camera-camera.html)，先做机型别名、错配警告、配置版本和缺失提示。用 Z 7 II 日光及暖光灰卡、色卡定位白平衡、基准曝光和曲线差异。调整默认行为时保留旧版渲染并测试老照片重开。
4. **分别验证高光和细节。** 现有[高光恢复](../src-tauri/src/raw_processing.rs#L151)使用全图亮部估计通道差，白平衡推算的阈值在[颜色矩阵之后](../src-tauri/src/raw_processing.rs#L471)使用。建议先保留相机域通道饱和信息，再比较局部重建与现有算法，检查金属反光、逆光树枝和霓虹边缘。当前[微反差增强](../src-tauri/src/shaders/shader.wgsl#L1889)处理已解出的 RGB。[Adobe Raw Details](https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/sharpening-and-noise/enhance.html)针对 Bayer 和 X-Trans 马赛克。优先用细线、织物、刻字和高 ISO 暗部的 100% 区域验证伪色、光晕、纹理损失，再决定是否引入新去马赛克或降噪模型。[Adobe 的人物和风景识别](https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/masking-and-local-adjustments/masking.html)也应与色域选区分开评测。
5. **按操作测性能。** [渲染器](../src-tauri/src/gpu_processing/processor/tiled_run.rs#L32)计算了阶段复用计划，结果存在 `_stage_plan`，当前没有用它跳过阶段。[缓存标识](../src-tauri/src/gpu_processing/stage_cache.rs#L86)还缺照片身份、蒙版内容和部分处理参数。先测冷开、热切图、100% 放大、滑杆拖动的中位数和 P95。只有当重复计算占主要开销时再接入缓存。要求同尺寸换片、换 DCP 和重画蒙版后与禁用缓存的结果一致。
