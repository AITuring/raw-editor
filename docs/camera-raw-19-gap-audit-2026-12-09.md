# Adobe Camera Raw 19.0 与 RAW Editor 功能差距逐项清单

日期：2026-12-09。对比基准：Adobe Camera Raw（ACR）2026 年 11 月发布的 **19.0**，以 Photoshop/Bridge 中的完整 Camera Raw 界面为主；RAW Editor 以本仓库 `b9bf30d5` 的默认构建为准。ACR 在不同宿主中的按钮会不同，Photoshop 的“打开为智能对象”等宿主能力单独标注。[ACR 版本说明][adobe-new]、[界面总览][adobe-ui]。

## 读表方法与证据边界

- **已接线**：源码有可操作控件和处理路径；**部分**：有相近功能，但参数、结果或工作流缺项；**未见**：本次扫描的 UI/处理入口没有找到；**默认隐藏**：仅 `full` 模式可见；**待实机**：还没有实际点击并对真实照片验证。
- 本表逐项覆盖 ACR 完整界面的命名按钮、面板、下拉选项、开关和滑杆，以及 RAW Editor 对应入口。相同控件的“展开/收起、双击归零、数值输入”等通用操作归入统一交互行。操作系统窗口控制不算照片功能。
- 本次已静态检查 React/Tauri 源码与已有验收文档，**没有把控件存在等同于画质追平**。Computer Use 的原生 Mac 连接在用户解锁后仍返回“Mac 锁定且自动解锁因检测到实体输入而暂停”。因此另用本地 Vite 页面观察了首页及设置三个分页；单图打开在纯浏览器环境提示“无法打开所选图像”，不能用它验收 Tauri 编辑器、文件选择器、持久化或真实 RAW 结果。这些仍标为待实机。
- 默认 `basic` 模式由 [`src/basic/runtime.ts`](../src/basic/runtime.ts) 决定；`VITE_RAW_EDITOR_MODE=full` 才进入完整模式。默认模式关闭波形/矢量示波器选项、原生直出路径，并把消除面板限制为本地手工清理，见 [`DevelopHistogram.tsx`](../src/components/panel/DevelopHistogram.tsx)、[`App.tsx`](../src/App.tsx)。以下“默认可用”以 `basic` 为准。
- 对 ACR 的“未见”是基于官方帮助和 19.0 发布说明的**文档核实**，不是对 Adobe 本机安装版的逐像素点检。某些新功能可能仅适用于特定文件、GPU 或宿主。

## 结论先行

RAW Editor 已具备完整的基础曝光/色彩、曲线、HSL、局部蒙版、裁剪几何、镜头校正、预设、快照、多图管理和多格式导出的**入口**。追赶的关键不在继续增加同名滑杆，而在四处：① 相机配置文件、RAW 颜色与局部算法的真实样片结果；② ACR 19 的新工具完整参数和交互；③ AI/增强功能的语义及可复现工作流；④ 预览、sidecar、批量与全分辨率导出的一致性。现有 [`docs/tasks/general-raw-ux.md`](tasks/general-raw-ux.md) 已列出大量画质任务，但许多只完成代码接线，尚未通过真实素材和桌面端验收。

## 2026-12-09 `v1` 分支 4 批次补齐进展（代码已接线，待实机与真实 RAW 验收）

在基线 `b9bf30d5` 之后，`v1` 分支已完成 4 批次代码补齐（单测与静态契约通过，仍需实机与真实 RAW 样片验收才可升格为“已验收”）：

1. **Batch 1（`36f5c4d`）**：6 套 Camera Profiles + Amount 强度滑杆、B&W 8 通道混色器、Process Version v1/v2、Alt/Option 裁切高光/阴影预警、Raw Details 开关、Sharpening Radius/Detail、NR Detail/Contrast/Smoothness、Defringe Hue Range、5 种 Glow 风格、Vignette Highlights + 3 种风格、Pentagon 焦外光斑、RGB/Lab + 9 点取色器、Revert to Opened / Apply Previous、EXIF Match Exposure、AI Background 蒙版、双向线性渐变 + Flip、导出 DPI + 输出锐化、`UX.7` 与 `ARCH.1`。
2. **Batch 2（`c79351b`）**：Visualize Spots 污点可视化 + 阈值、蒙版叠加色（红/绿/蓝/白）与模式（Color / White on Black / Black on White）、3 层 Multi-LUT 链（GPU 33³ 组合 + 显隐/排序/强度）、Lens Blur 猫眼 + Bokeh Boost + 深度图叠加 + 画布点击对焦、Crop Trim、AI Edit Status 状态卡片。
3. **Batch 3（`f1aac4a`）**：HDR 编辑模式 + HDR `+1..+4 EV` 直方图扩展条 + SDR 预览 + Visualize HDR Ranges + UltraHDR Gain Map JPEG 导出、纯 Rust Linear DNG 1.4 写入器（`dng_writer.rs`）、语义蒙版预设（People Skin、Landscape Vegetation/Water、Objects）。
4. **Batch 4（本批收口）**：Red Eye / Pet Eye 真实像素级校正与 `Pupil Size` / `Darken` 控件、Anamorphic Desqueeze（`1.0×`–`2.0×` 变形宽银幕还原预设）、HDR Merge（`Auto Align` / `Auto Tone` / `Deghost Amount`）与 Panorama Merge（`Projection` / `Boundary Warp` / `Fill Edges` / `Auto Crop`）模态控件、AI Edit Status 一键 `Refresh All` 刷新。

**明确不纳入本轮的范围**：ACR 宿主专属集成（Photoshop 智能对象/图层桥接）、Adobe 云端生成式 AI（Generative Expand / Reflection Removal 云模型）及真机 RAW 样片对比验收。

## 1. 打开、浏览、选择与界面控制

ACR 依据 [界面总览][adobe-ui]、[多图处理][adobe-open]、[快捷键][adobe-keys]、[19.0 新功能][adobe-new]。RAW Editor 依据 [`MainLibrary.tsx`](../src/components/panel/MainLibrary.tsx)、[`LibraryHeader.tsx`](../src/components/panel/library/LibraryHeader.tsx)、[`Filmstrip.tsx`](../src/components/panel/Filmstrip.tsx)、[`BottomBar.tsx`](../src/components/panel/BottomBar.tsx)、[`EditorToolbar.tsx`](../src/components/panel/editor/EditorToolbar.tsx)、[`useAppContextMenus.ts`](../src/hooks/useAppContextMenus.ts)。

| ACR 入口 / 逐项操作                                               | RAW Editor 当前入口与差异                                                                    | 状态 / 优先级       |
| ----------------------------------------------------------------- | -------------------------------------------------------------------------------------------- | ------------------- |
| Bridge/Photoshop 打开 RAW、JPEG、TIFF；多文件一起进入 ACR         | 文件/文件夹导入与图库打开，独立桌面程序；跨宿主打开需单独集成                                | 部分 / P2           |
| 文件格式兼容与相机支持更新                                        | `rawler` RAW 解码与普通图解码；需按相机、压缩模式、HEIC/WebP/JXL/AVIF/PSD 建实测兼容表       | 部分 / P0           |
| 胶片栏显隐、横竖方向切换、单击/多选/全选/只选主图                 | 胶片栏、多选、快速切图；方向切换与“仅主图”同语义入口未见                                     | 部分 / P2           |
| 2026 新增 Grid 网格浏览、评分筛选                                 | 独立图库网格/列表与过滤，比 ACR 会话范围更广；需核对快捷切换和多选后同步                     | 已接线，待实机 / P1 |
| 评分 0–5 星、拒绝标记、颜色标签、多色标联合过滤                   | 星级/色标和多色过滤有入口；“拒绝”与“隐藏会话照片”未见等价工作流                              | 部分 / P1           |
| 仅显示所选、隐藏/恢复照片（19.0）                                 | 图库搜索/筛选；会话级临时隐藏/只显示所选未见                                                 | 未见 / P2           |
| 手动/按元数据自动堆叠（19.0），堆叠展开/移除                      | RAW/JPEG 分组、相册、图像堆栈合成属于不同语义；ACR 式工作区折叠堆叠未见                      | 部分 / P2           |
| 创建/切换/保留虚拟副本（19.0）                                    | 创建虚拟副本、编辑器显示 VC 标识；重启恢复与独立导出需实机                                   | 已接线，待实机 / P1 |
| 向前/向后切图、相邻预取                                           | 胶片栏/方向键及有界预取代码；首帧延迟和旧图覆盖竞态待真实 60MP 测试                          | 已接线，待实机 / P0 |
| 查找照片、排序、按元数据筛选                                      | 图库搜索文本/标签、排序、RAW/已编辑/评分/色标筛选；ACR 会话内语义不完全相同                  | 已接线，待实机 / P2 |
| 导入、刷新文件夹、创建/重命名相册、虚拟/实体复制、文件重命名/删除 | 本地图库右键菜单已有这些入口；比 ACR 独立插件范围更广                                        | 已接线，待实机 / P2 |
| 顶栏保存选项、首选项、全屏、全屏放映                              | 设置、导出、编辑器全屏存在；ACR 式放映背景/布局/评分/信息菜单未见                            | 部分 / P2           |
| 编辑面板展开/折叠、聚焦模式                                       | 11 个可折叠面板和单面板聚焦模式                                                              | 已接线，待实机 / P2 |
| 长按面板眼睛暂时隐藏该面板处理                                    | 当前全局调整面板 `canToggleVisibility={false}`；有逐面板右键复制/粘贴/重置，但缺临时眼睛预览 | 未见 / P1           |
| 全局“自动”、恢复默认、恢复打开时、套用上一张                      | 自动/重置存在；“恢复打开时”和“上一张”需明确独立入口及语义                                    | 部分 / P1           |
| 预览右键：套用快照、收藏预设、复制全部/选择性设置、粘贴           | 本地快照、预设、复制/粘贴入口散布在右侧和底栏；右键菜单有部分对应项，需核对选择性复制范围    | 部分 / P1           |
| 预览右键：更新 AI 设置、忽略更新、扁平化、恢复扁平化              | 本地未见 AI 模型版本升级后的四项显式管理命令                                                 | 未见 / P2           |
| 预览右键：标记删除、存储图像、显示自动对焦点                      | 本地图库删除/导出有入口；自动对焦点未见                                                      | 部分 / P2           |
| 撤销、重做、历史步骤跳转                                          | 顶栏撤销/重做，右键打开历史弹层；历史是编号而非命名操作                                      | 已接线，待实机 / P2 |
| 复制全部/选择性复制/粘贴/同步所选照片                             | 底栏、右键和选择性复制弹窗/同步入口存在；批量取消及重启一致性待测                            | 已接线，待实机 / P1 |
| 根据相机设置、设置与光照两种曝光匹配（18.7）                      | 自动调节不等于跨照片曝光匹配；两个算法/入口未见                                              | 未见 / P1           |

## 2. 预览、信息、直方图和颜色检查

ACR 依据 [预览/直方图/右键菜单][adobe-ui]、[颜色与色调][adobe-tone]、[快捷键][adobe-keys]。RAW Editor 依据 [`DevelopHistogram.tsx`](../src/components/panel/DevelopHistogram.tsx)、[`Waveform.tsx`](../src/components/panel/editor/Waveform.tsx)、[`ImageCanvas.tsx`](../src/components/panel/editor/ImageCanvas.tsx)、[`MetadataPanel.tsx`](../src/components/panel/right/MetadataPanel.tsx)。

| ACR 入口 / 逐项操作                                      | RAW Editor 当前入口与差异                                                          | 状态 / 优先级        |
| -------------------------------------------------------- | ---------------------------------------------------------------------------------- | -------------------- |
| 适合窗口、100%、预设缩放比、缩放工具 Z、抓手 H           | 底栏缩放输入/重置、画布单击 1:1、Z 快捷切换、空格平移；行为仍待 60MP 实机          | 已接线，待实机 / P0  |
| 放大缩小、滚轮围绕指针、平移、导航预览                   | 控件/代码存在；高倍率 ROI 锐度与闪烁待验证                                         | 已接线，待实机 / P0  |
| 原图/编辑后切换、并排/分屏循环、长按预览                 | 顶栏原图/分屏、可拖动分割线、快捷键；ACR 所有排列方式未见                          | 部分 / P1            |
| 直方图 RGB 分布与指针 RGB 读数                           | RGB 直方图、拍摄参数条；ACR 式指针 RGB/Lab 数值及最多 9 个固定采样点未见           | 部分 / P1            |
| 阴影/高光裁剪三角按钮、蓝/红叠加                         | 本地可点击两角并有裁剪叠加、J 快捷键；阈值和色彩空间需对照                         | 已接线，待实机 / P1  |
| 矢量示波器、肤色线、红在 3 点钟、Lab 数值、脱离/浮动停靠 | `full` 模式有矢量示波器/波形；默认 `basic` 只显示直方图；肤色线、Lab、浮动停靠未见 | 默认隐藏 + 部分 / P2 |
| 2026 元数据 Info 面板                                    | 元数据面板含 EXIF/GPS/自定义字段，比 ACR 只读信息更广；读写与导出一致性待测        | 已接线，待实机 / P2  |
| 显示支持机型的相机自动对焦点                             | 未见 AF 点元数据解析与图像叠加                                                     | 未见 / P2            |
| 2026 AI Edit Status、逐项刷新/全部刷新/扁平化            | 本地 AI 模型/任务进度存在，但没有统一的 AI 设置版本和重算顺序面板                  | 未见 / P1            |

## 3. 编辑 > 配置文件、光线、颜色

ACR 依据 [界面总览][adobe-ui]、[颜色与色调][adobe-tone]、[相机颜色配置文件][adobe-profiles]。RAW Editor 依据 [`ControlsPanel.tsx`](../src/components/panel/right/ControlsPanel.tsx)、[`Basic.tsx`](../src/components/adjustments/Basic.tsx)、[`Color.tsx`](../src/components/adjustments/Color.tsx)、[`dcp_profile.rs`](../src-tauri/src/dcp_profile.rs)。

| ACR 控件（每个命名项）                                                                                    | RAW Editor 当前控件与差异                                                                      | 状态 / 优先级       |
| --------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------- |
| Profile 下拉、浏览器、收藏、配置文件预览                                                                  | 顶部“配置文件”下拉实际绑定 `toneMapper` 的 Basic/AgX；这不是 ACR 的相机/创意 Profile，容易误导 | **语义错误** / P0   |
| Adobe Color/Neutral/Portrait/Landscape/Vivid/Monochrome、Camera Matching、Adaptive/创意 Profile 及 Amount | DCP 解析和设置中导入 `.dcp` 已接线；编辑器未见对应配置文件浏览/强度/收藏                       | 部分 / P0           |
| 黑白模式切换及黑白混色                                                                                    | 黑白预设/色彩调整可做近似，未见独立黑白模式和 8 色黑白混色控制                                 | 未见 / P1           |
| 白平衡：原样、自动、日光、阴天、阴影、钨丝灯、荧光灯、闪光灯、自定义                                      | 白平衡模式下拉、色温/色调和吸管存在；需核对每个预设映射与 RAW/非 RAW 数值范围                  | 部分，待实机 / P0   |
| 白平衡吸管                                                                                                | 画布吸管和快捷键存在；灰卡误差、旋转/裁剪坐标及非中性点击处理待实机                            | 已接线，待实机 / P0 |
| 色温 Temperature、色调 Tint                                                                               | 两滑杆存在，Bradford 管线已接；1500K 下限、钨丝灯/混光肤色待实测                               | 部分 / P0           |
| Light：Exposure                                                                                           | 有曝光滑杆，范围 ±5 EV；需校准 0、±1、极端高光的数值与画质                                     | 已接线，待实机 / P0 |
| Contrast                                                                                                  | 有 ±100；需确认中间灰与局部对比行为                                                            | 已接线，待实机 / P0 |
| Highlights                                                                                                | 有 ±100；局部边缘 halo 与 RAW 高光重建待样片                                                   | 已接线，待实机 / P0 |
| Shadows                                                                                                   | 有 ±100；高 ISO 暗部噪声与 halo 待样片                                                         | 已接线，待实机 / P0 |
| Whites                                                                                                    | 有 ±100；按 Option/Alt 拖动裁剪辅助未见                                                        | 部分 / P1           |
| Blacks                                                                                                    | 有 ±100；按 Option/Alt 拖动裁剪辅助未见                                                        | 部分 / P1           |
| Auto、Reset                                                                                               | 均有顶栏按钮；Auto 算法和只重置当前图/全部分组的边界需测                                       | 已接线，待实机 / P1 |
| ACR 当前 Light 面板无独立 Brightness（旧处理版本才有）                                                    | 本地多出 Brightness ±5，应解释与 Exposure 区别，避免误用为 ACR 同名功能                        | 本地扩展 / P2       |
| Color：Vibrance、Saturation                                                                               | 两滑杆均有；肤色保护和溢出控制需画质基准                                                       | 已接线，待实机 / P1 |
| Color 面板白平衡复位和吸管状态                                                                            | 下拉/吸管存在；归零/原样、自动结果与原图对比待测                                               | 部分 / P1           |
| 全局配置文件默认值按相机型号、ISO、序列号                                                                 | 本地有 DCP 用户选择；未见按机身/ISO/序列号设置 RAW 默认值的完整规则 UI                         | 未见 / P1           |

## 4. 曲线、混色、调色与校准

ACR 依据 [界面总览][adobe-ui]、[颜色与色调][adobe-tone]。RAW Editor 依据 [`Curves.tsx`](../src/components/adjustments/Curves.tsx)、[`Color.tsx`](../src/components/adjustments/Color.tsx)、[`PointColorPanel.tsx`](../src/components/adjustments/PointColorPanel.tsx)。

| ACR 控件（每个命名项）                                   | RAW Editor 当前控件与差异                                                       | 状态 / 优先级       |
| -------------------------------------------------------- | ------------------------------------------------------------------------------- | ------------------- |
| Parametric Curve：白点、高光、亮部、暗部、阴影、黑点     | 本地六项均有并有曲线图；分区边界与数值语义需对照                                | 已接线，待实机 / P1 |
| Point Curve：主 RGB、红、绿、蓝通道、加/拖/删点          | 点曲线和通道按钮存在；曲线点插值、端点锁定、历史/预设兼容待测                   | 已接线，待实机 / P1 |
| 曲线目标调整工具（TAT）                                  | 曲线图按钮和画布直拖存在；调节区域、坐标映射、撤销单位待测                      | 已接线，待实机 / P1 |
| 曲线预设/切换、重置单个曲线                              | 面板中有切换/归零入口；逐按钮实机核对                                           | 部分 / P2           |
| Color Mixer：Hue/Saturation/Luminance，8 色各 3 个滑杆   | H/S/L 标签和 8 色滑杆存在，另有“全部”展示；共 24 个滑杆                         | 已接线，待实机 / P1 |
| Color Mixer 目标调整工具                                 | HSL TAT 按钮和画布直拖存在                                                      | 已接线，待实机 / P1 |
| Point Color：吸样、色相/饱和度/明度/范围、范围预览       | 8 个颜色槽、吸样、H/S/L/范围及预览代码存在；ACR 多样本/精细范围及色域边界待对照 | 部分 / P1           |
| Color Grading：阴影/中间调/高光/全局色轮                 | 四个色轮入口存在                                                                | 已接线，待实机 / P1 |
| Color Grading：每轮色相/饱和度/明度、Blending、Balance   | 色轮和混合/平衡滑杆存在；数值刻度与预览一致性待测                               | 已接线，待实机 / P1 |
| Calibration：处理版本 Process Version                    | 未见处理版本下拉或旧版本迁移 UI；本地 sidecar 算法变更需独立版本管理            | 未见 / P0           |
| Calibration：Shadows Tint                                | 阴影色调滑杆存在                                                                | 已接线，待实机 / P1 |
| Calibration：Red/Green/Blue Primary 各 Hue 与 Saturation | 三原色六个滑杆存在；DCP 与校准执行顺序需核对                                    | 已接线，待实机 / P1 |

## 5. 效果、细节、镜头模糊、光学与几何

ACR 依据 [界面总览][adobe-ui]、[Glow/暗角/颗粒][adobe-effects]、[LUT][adobe-lut]、[增强细节][adobe-enhance]、[镜头模糊][adobe-blur]、[裁剪几何][adobe-crop]。RAW Editor 依据 [`Effects.tsx`](../src/components/adjustments/Effects.tsx)、[`Details.tsx`](../src/components/adjustments/Details.tsx)、[`Optics.tsx`](../src/components/adjustments/Optics.tsx)、[`Geometry.tsx`](../src/components/adjustments/Geometry.tsx)、[`DenoiseModal.tsx`](../src/components/modals/DenoiseModal.tsx)。

| ACR 控件（每个命名项）                                                       | RAW Editor 当前控件与差异                                                                        | 状态 / 优先级       |
| ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ------------------- |
| Texture、Clarity、Dehaze                                                     | 本地“结构/纹理”、清晰度、去雾在效果区域；算法近似与 halo/色偏待实样验收                          | 已接线，待实机 / P0 |
| Glow Amount、Style：Bloom/Diffusion/Halation/Motion/Streak                   | 本地 Glow 和 Halation 分立强度、光晕；未见 ACR 五种风格选择及 Motion/Streak 参数                 | 部分 / P2           |
| Glow Range、Spread、Warmth、Direction、Softness；蒙版局部 Glow               | 本地未见对应独立参数；局部效果有部分强度控制，但与 ACR 共享全局风格语义不同                      | 部分 / P2           |
| Post-Crop Vignetting Amount、Style、Midpoint、Roundness、Feather、Highlights | 本地暗角量/中点/圆度/羽化；风格与 Highlights 未见                                                | 部分 / P2           |
| Grain Amount、Size、Roughness                                                | 三滑杆齐全                                                                                       | 已接线，待实机 / P2 |
| LUT Select/Amount、选择 Color/B&W LUT、导入 `.cube`/ZIP                      | 本地 `.cube` 载入、悬停预览、强度、清除；ZIP 批量导入和 Color/B&W 分类未见                       | 部分 / P2           |
| LUT Add another、最多 3 层、重排/替换/移除、眼睛临时预览                     | 本地仅单个全局 LUT 槽；ACR 19 的多 LUT 顺序链与逐项眼睛未见                                      | 未见 / P2           |
| 蒙版内 Color Grading > Apply LUT，每蒙版 1 个 LUT                            | 本地蒙版效果区未见独立 LUT 选择/强度；全局 LUT 不等价                                            | 未见 / P2           |
| Detail：Sharpening Amount、Radius、Detail、Masking                           | 本地 Amount 和 Masking（边缘阈值）及 Alt 遮罩预览；Radius/Detail 未见                            | 部分 / P1           |
| Detail：Luminance NR、Detail、Contrast                                       | 本地亮度降噪一滑杆；Detail/Contrast 未见                                                         | 部分 / P1           |
| Detail：Color NR、Detail、Smoothness                                         | 本地色彩降噪一滑杆；Detail/Smoothness 未见                                                       | 部分 / P1           |
| Denoise 复选框与 Amount，RAW/多种非 RAW                                      | 本地单图/批量 AI/BM3D 弹窗、方法/强度/预览；与 ACR 面板内非破坏工作流不同，格式覆盖需测          | 部分 / P1           |
| Raw Details 开关                                                             | 本地“RAW 有效”提示，但未见用户可切换的 Raw Details 增强开关；不要将普通 RAW 去马赛克算作同等能力 | 部分 / P1           |
| Super Resolution 开关，2× 宽高                                               | 本地 UI 明示不可用                                                                               | 未实现 / P2         |
| Lens Blur Apply、Amount                                                      | 本地开关/强度及深度图生成                                                                        | 已接线，待实机 / P2 |
| Lens Blur 五种 Bokeh、Cat Eye、Bokeh Boost                                   | 本地形状选择和扩散；需核对五形状，Cat Eye/Bokeh Boost 未见                                       | 部分 / P2           |
| Lens Blur 焦点：主体/点/区域、焦点范围、深度可视化                           | 本地深度范围控件；主体/画布选焦与深度可视化、手工 Focus/Blur 修正未见完整闭环                    | 部分 / P2           |
| Optics：Remove Chromatic Aberration、Use Profile Corrections                 | 两开关存在                                                                                       | 已接线，待实机 / P1 |
| Optics：镜头厂商/型号、EXIF 自动匹配、畸变/暗角/色差量                       | 内联 Lensfun 下拉、自动识别及补偿滑杆存在；镜头库覆盖/启用状态需测                               | 已接线，待实机 / P1 |
| Optics：Defringe Purple/Green Amount 与 Hue Range 取样                       | 本地红青、蓝黄、紫边、绿边强度滑杆；紫/绿色相区间和取样吸管未见                                  | 部分 / P1           |
| Geometry：Upright Auto/Level/Vertical/Full/Guided                            | 本地裁剪面板有这些按钮及引导线；需验证线数限制和透视结果                                         | 已接线，待实机 / P1 |
| Geometry：Vertical/Horizontal/Rotate/Aspect/Scale/X Offset/Y Offset          | 本地七类滑杆齐全，另有投影滑杆                                                                   | 已接线，待实机 / P1 |
| Geometry：Constrain Crop                                                     | 裁剪面板有约束裁剪复选框；面板间状态联动待测                                                     | 已接线，待实机 / P1 |
| 2026 Projection Correction / Anamorphic Desqueeze                            | 本地投影滑杆和比例调整不一定等价；脸部广角拉伸校正及变形镜头倍率选择需专门验收                   | 部分 / P2           |

## 6. 裁剪、扩展和局部修复

ACR 依据 [裁剪与旋转][adobe-crop]、[Remove 工具][adobe-remove]、[19.0 更新][adobe-new]、[红眼][adobe-red]。RAW Editor 依据 [`CropPanel.tsx`](../src/components/panel/right/CropPanel.tsx)、[`AIPanel.tsx`](../src/components/panel/right/AIPanel.tsx)、[`Masks.tsx`](../src/components/panel/right/Masks.tsx)。

| ACR 按钮 / 功能                                                    | RAW Editor 当前入口与差异                                                         | 状态 / 优先级       |
| ------------------------------------------------------------------ | --------------------------------------------------------------------------------- | ------------------- |
| Crop & Expand：自由/比例预设/自定义、旋转比例、锁定比例            | 本地比例下拉、自定义宽高、横竖切换、锁定和拖裁剪框                                | 已接线，待实机 / P1 |
| Straighten 画线、Auto Straighten、Angle                            | 本地画线/自动拉直、角度滑杆及复位                                                 | 已接线，待实机 / P1 |
| Rotate Left/Right、Flip Horizontal/Vertical                        | 四按钮齐全                                                                        | 已接线，待实机 / P2 |
| 裁剪参考线、叠加切换、Done/Cancel/Reset                            | 本地覆盖层、完成/取消/重置；各参考线切换和 Esc/Enter 需实机                       | 已接线，待实机 / P2 |
| Trim 透明裁切（18.6）                                              | 未见透明外区/Trim 动作，普通裁剪不等价                                            | 未见 / P2           |
| Generative Expand：向外扩画布并生成填充                            | 未见对应编辑入口                                                                  | 未见 / P3           |
| Remove：Clone、Heal、Content-Aware Remove、Generative Remove       | 本地 Clone/Heal/快速擦除/去线条/减反射；生成式与 ACR 内容感知算法、云模型语义不同 | 部分 / P1           |
| Remove：画笔大小、羽化、透明度、采样点调整、Visualize Spots 与阈值 | 本地各清理工具有设置，需逐个点击核对；ACR 式斑点可视化未见                        | 部分 / P1           |
| Remove：自动传感器灰尘、额外人物、反射、皮肤瑕疵                   | 本地“减反射”是局部手工工具；自动分类检测、Amount/Fade/恢复点的 ACR 工作流未见     | 未见等价 / P2       |
| 19.0 Mark to Remove：跨照片标记、批量生成式移除                    | 本地多选批处理存在，但没有跨照片延迟标记再统一生成移除的入口                      | 未见 / P3           |
| Red Eye / Pet Eye，Pupil Size、Darken                              | 未见红眼/宠物眼专用工具和两滑杆                                                   | 未见 / P2           |

## 7. 蒙版：创建、组合、调整、管理

ACR 依据 [蒙版官方说明][adobe-masks]。RAW Editor 依据 [`Masks.tsx`](../src/components/panel/right/Masks.tsx)、[`MasksPanel.tsx`](../src/components/panel/right/MasksPanel.tsx)、[`MasksPanel/SettingsPanel.tsx`](../src/components/panel/right/MasksPanel/SettingsPanel.tsx)、[`MasksPanel/subMaskConfig.ts`](../src/components/panel/right/MasksPanel/subMaskConfig.ts)。

| ACR 按钮 / 功能                                                                              | RAW Editor 当前入口与差异                                                                 | 状态 / 优先级       |
| -------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | ------------------- |
| Create New Mask：Subject、Sky、Background                                                    | 本地主体、天空、前景；前景近似背景反选但非同名自动背景入口                                | 部分 / P1           |
| People：逐人及皮肤、头发、牙齿等部位                                                         | 未见人物识别和部位选择                                                                    | 未见 / P2           |
| Landscape：Sky/Snow/Architecture/Vegetation/Water/Natural Ground/Artificial Ground/Mountains | 未见景观类别选择                                                                          | 未见 / P2           |
| Objects：笔刷粗框、矩形框、物体自动分割                                                      | 本地主体分割；物体级刷选/框选入口未见                                                     | 未见 / P2           |
| Brush：Size、Feather、Flow、Density、Auto Mask                                               | 本地笔刷、羽化、流量等设置；颜色边缘 Auto Mask 与 ACR 结果需核对                          | 部分 / P1           |
| Linear Gradient、Bidirectional Gradient、Flip Orientation                                    | 线性渐变已有；双向渐变和方向翻转未见                                                      | 部分 / P2           |
| Radial Gradient：内/外反选、Feather                                                          | 径向、反转、羽化可设置                                                                    | 已接线，待实机 / P1 |
| Color Range：单点/框采样、最多 5 色、Refine                                                  | 本地颜色范围蒙版；多样本与 Refine 刻度需核对                                              | 部分 / P1           |
| Luminance Range：取样/滑杆、Show Luminance Map                                               | 本地明度范围与范围预览；取样方式/地图样式待测                                             | 部分 / P1           |
| Depth Range：范围与 Show Depth Map                                                           | 本地 AI 深度蒙版和深度范围控件；无元数据照片能否稳定生成需实机                            | 部分 / P2           |
| Mask Add/Subtract/Intersect，组件内反转/整体反转                                             | 三种组合模式和反转结构存在；边缘数学、重叠处输出需测                                      | 已接线，待实机 / P1 |
| 重命名、复制、粘贴、重复、隐藏、删除、拖动重排                                               | 本地容器/子蒙版菜单与拖放存在；全局/子组件可见性和跨图粘贴需实机                          | 已接线，待实机 / P1 |
| Overlay 显隐、颜色、B&W/White on Black 等叠加模式                                            | 本地蒙版叠加/预览；ACR 多种叠加视图和颜色切换未见完整选项                                 | 部分 / P2           |
| AI Feather / Edge（2026）、局部 Color Grading                                                | 本地子蒙版羽化/透明度与局部基本/曲线/颜色/细节/效果；AI 专用 Edge、三向色轮是否完整需核对 | 部分 / P1           |
| 蒙版局部曝光/对比/高光/阴影/白黑、色温/色调、纹理/清晰度/去雾、锐化/降噪、色相/饱和度        | 本地局部各分组存在；逐项参数域、预览/导出、组合应用顺序待真实样片检查                     | 已接线，待实机 / P0 |
| 局部预设与 Amount、重置单蒙版                                                                | 本地局部应用预设和面板重置；Amount 及撤销行为待核对                                       | 部分 / P2           |

## 8. 预设、快照、批量合成、输出与设置

ACR 依据 [预设][adobe-presets]、[多图与保存][adobe-open]、[全景合成][adobe-pano]、[HDR/高级输出][adobe-hdr]、[设置与工作流][adobe-settings]、[快捷键][adobe-keys]。RAW Editor 依据 [`PresetsPanel.tsx`](../src/components/panel/right/PresetsPanel.tsx)、[`ControlsPanel.tsx`](../src/components/panel/right/ControlsPanel.tsx)、[`ExportPanel.tsx`](../src/components/panel/right/ExportPanel.tsx)、[`ExportImportProperties.tsx`](../src/components/ui/ExportImportProperties.tsx)、[`HdrModal.tsx`](../src/components/modals/HdrModal.tsx)、[`PanoramaModal.tsx`](../src/components/modals/PanoramaModal.tsx)、[`SettingsPanel.tsx`](../src/components/panel/SettingsPanel.tsx)。

| ACR 按钮 / 功能                                                          | RAW Editor 当前入口与差异                                                                                                         | 状态 / 优先级       |
| ------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------- | ------------------- |
| 预设浏览/悬停预览/单击应用/收藏/搜索                                     | 本地预设列表、缩略预览、应用；Adobe Premium 分类、收藏与搜索未见对应完整库                                                        | 部分 / P2           |
| 新建、导入、导出、复制、重命名、删除、分组/排序预设                      | 本地导入/导出/新建、文件夹及右键操作存在                                                                                          | 已接线，待实机 / P2 |
| Preset Amount 0–200%                                                     | 本地预设强度滑杆存在；包含曲线/蒙版/LUT 的插值语义需实测                                                                          | 已接线，待实机 / P1 |
| 快照新建、应用、删除、跨次会话保留                                       | 本地保存/切换/删除按钮；命名和重启保留需实机                                                                                      | 部分 / P1           |
| HDR Merge：自动对齐、自动色调、去重影量/预览                             | 本地 HDR 弹窗有启动/预览/保存；这些 ACR 分项控件未见                                                                              | 部分 / P2           |
| Panorama Merge：球面/柱面/透视、Boundary Warp、Fill Edges、Auto Crop     | 本地全景弹窗偏启动/结果/保存；投影选择和四项参数未见                                                                              | 部分 / P1           |
| HDR Panorama 一步合成                                                    | 本地 HDR/全景分立；一步 HDR 全景未见                                                                                              | 未见 / P2           |
| 保存 JPEG/TIFF/PSD/DNG，命名、位置、质量、尺寸                           | 本地 JPEG/PNG/TIFF/WebP/JXL/AVIF/CUBE LUT；PSD/DNG 未见；批量命名/尺寸/质量已有                                                   | 部分 / P1           |
| 工作流 Space/Depth/Resize Resolution/Output Sharpening                   | 本地 sRGB/P3/Rec.2020、8/16 位、尺寸；分辨率 DPI 和输出锐化未见                                                                   | 部分 / P1           |
| Render to DNG（18.5）、原始 RAW 到 DNG 转换                              | 未见 DNG 写出/渲染 DNG                                                                                                            | 未见 / P2           |
| HDR Optimization、Gain Map HDR 导出                                      | 本地宽色域 TIFF 不等于 HDR 亮度编码/增益图；未见等价                                                                              | 未见 / P2           |
| HDR 编辑按钮（开/关）与默认自动开启偏好                                  | 本地未见 HDR 编辑模式；多张合成 HDR 是另一种功能                                                                                  | 未见 / P2           |
| HDR 直方图 SDR 白线、+EV 区域、显示器可见亮度/超界提示                   | 本地一般 RGB 直方图，没有 HDR 亮度范围指示                                                                                        | 未见 / P2           |
| Visualize HDR / HDR Ranges 叠加                                          | 本地一般裁剪警告；没有按 +EV 分区的 HDR 可视化                                                                                    | 未见 / P2           |
| HDR 下的 SDR Preview / SDR 输出调整                                      | 本地 Basic/AgX 色调映射不是完整的 HDR→SDR 双版本预览与输出控制                                                                    | 未见等价 / P2       |
| 保存时 HDR Output 与 HDR sRGB/P3/Rec.2020                                | 本地同名 SDR 色域选择器不代表 HDR 输出；需另建信号编码与文件元数据契约                                                            | 未见 / P2           |
| Content Credentials                                                      | 未见内容凭证签名与导出                                                                                                            | 未见 / P3           |
| Save / Done / Cancel、Open Image / Copy / Smart Object（Photoshop 宿主） | 本地独立程序侧车保存、导出/外部编辑；Photoshop 智能对象是宿主集成，不能直接算核心缺口                                             | 不同产品边界 / P3   |
| 元数据保留/GPS 移除                                                      | 本地 JPEG 元数据开关及 GPS 移除、作者版权描述编辑；其他格式一致性待实机                                                           | 部分 / P1           |
| 输出水印、保留目录/时间戳、导出蒙版                                      | 本地额外能力；与 ACR 核心追赶无关，继续维护                                                                                       | 本地优势 / P3       |
| 首选项：文件处理、性能/GPU、缓存、默认 RAW、保存位置、快捷键             | 本地常规/处理/控制三类；XMP 评分/色标/标签同步、GPU 后端、画质、DCP、缓存量已在界面确认；按机型 ISO 默认、ACR 参数级 XMP 交换未见 | 部分 / P1           |
| 首选项：启用/关闭生成式 AI                                               | 本地默认 `basic` 隐藏生成式消除，但设置页仍显示“生成式 AI”说明；未见独立开启/关闭策略开关                                         | 部分 / P2           |
| 快捷键：编辑工具、面板、复制/同步、合成、评分/色标等                     | 本地可自定义快捷键；建议逐项映射 ACR 官方表，避免 W/I、Y、Z、C 等冲突                                                             | 部分 / P1           |

### 8.1 RAW Editor 本地页面逐按钮确认记录

以下为 **本地 Vite 页面实际可见** 的入口，记录“点到哪里”与“与 ACR 的关系”；各按钮调用的 Tauri 结果仍需原生实机。按显示控件逐项列出，便于下一轮逐按钮点击测试。下拉菜单的每一个选项也应进入测试用例。

| 界面       | 可见按钮 / 控件                                                                             | 已观察结果、差异与下一步                                                                                      |
| ---------- | ------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| 首页       | 打开文件夹                                                                                  | 入口可见；浏览器版不可验收原生文件选择/导入；ACR 从 Bridge/Photoshop 打开。                                   |
| 首页       | 打开单张图像                                                                                | 入口可见；浏览器版点击提示“无法打开所选图像”，因此不能推断原生版坏了。                                        |
| 首页       | 批量校正                                                                                    | 入口可见；属于本地批量几何流程，需核对多文件输入、预览、保存。                                                |
| 首页       | 区域亮度工具                                                                                | 入口可见；本地独有。                                                                                          |
| 首页       | 图像堆栈                                                                                    | 入口可见；合成堆栈与 ACR 会话堆叠不同。                                                                       |
| 首页       | 风格实验室                                                                                  | 入口可见；本地独有色彩迁移。                                                                                  |
| 首页       | 通用设置                                                                                    | 进入设置页成功。                                                                                              |
| 设置页导航 | 返回首页、通用、处理、控制                                                                  | 三分页切换已观察；回首页可用。                                                                                |
| 通用       | 主题下拉、语言下拉、字体下拉                                                                | 入口可见；这些不是 RAW 画质功能。                                                                             |
| 通用       | 启用 XMP 同步、缺失时创建 XMP                                                               | 复选框可见；界面说明仅同步评分、色标、标签，**不是 ACR 全编辑参数 XMP 兼容**。                                |
| 通用       | 显示文件夹图像计数、显示编辑图标、专注模式                                                  | 三复选框可见；专注模式与编辑面板展开行为相关。                                                                |
| 通用       | 调整可见性：色差、颗粒、颜色校准、降噪                                                      | 四复选框可见；此机器上色差默认关闭，其他三项开启。后续验收需注意隐藏后参数仍应用。                            |
| 通用       | 我的镜头：厂商、型号、添加到我的镜头                                                        | 厂商下拉可见；未选择厂商时型号和添加按钮禁用。                                                                |
| 通用       | 自动 AI 标签、标签快捷方式输入/添加、清除 AI 标签、清除所有标签                             | 入口可见；无图库根文件夹时两个清除按钮禁用。                                                                  |
| 处理       | 固定分辨率、动态                                                                            | 两模式按钮可见；与 ACR 预览策略不同，须用默认构建测切图与缩放。                                               |
| 处理       | 静态预览分辨率、渲染分辨率缩放、以原生 DPI 渲染                                             | 两下拉一复选框可见；需测 Retina 100% 清晰度。                                                                 |
| 处理       | 启用实时预览、实时预览质量                                                                  | 开关和下拉可见；拖动滑杆与全质量停手结果都要测。                                                              |
| 处理       | 缩略图分辨率、始终为缩略图解码 RAW                                                          | 下拉与开关可见；机内 JPEG/RAW 初始色差要测。                                                                  |
| 处理       | 缩略图工作线程数、已解码图像缓存                                                            | 两个滑杆/数值按钮可见；按 60MP 样片测内存限制。                                                               |
| 处理       | 启用直接 WGPU 渲染、处理后端                                                                | 开关显示为开启，但默认 `basic` 代码路径明确阻断原生直出；**设置 UI 与默认执行模式不一致**，需修正显示或行为。 |
| 处理       | 堆栈诊断输出目录、Linux 兼容模式                                                            | 输入框与开关可见；后者 macOS 页面也显示。                                                                     |
| 处理       | RAW 高光恢复、基础颜色降噪、基础预锐化                                                      | 三滑杆及归零/数值按钮可见；这是预处理，不应与 ACR 后期 Detail/Noise Reduction 混为一谈。                      |
| 处理       | 对非 RAW 图像启用预处理、线性 RAW 处理                                                      | 开关和下拉可见；须测 DNG/非 RAW 边界。                                                                        |
| 处理       | 选择 `.dcp`、全局色调映射覆盖                                                               | 按钮/开关可见；DCP 是设置级选取，不是 ACR 每图 Profile 浏览器。                                               |
| 处理       | 清除所有附属文件、清除缩略图缓存、打开应用日志                                              | 无根目录时附属文件清除禁用；缩略图清除可点但未执行，避免影响用户数据；浏览器版日志打开禁用。                  |
| 控制       | 鼠标/触控板、缩放速度                                                                       | 两模式按钮及滑杆可见。                                                                                        |
| 控制       | 图库快捷键：打开、复制/粘贴文件、复制路径、全选、删除、上一张/下一张、EXIF 叠加、设置、搜索 | 每项均有可编辑按键按钮；默认键值以该页显示为准。                                                              |
| 控制       | 编辑快捷键：撤销、重做、复制/粘贴调整、左右旋转、裁剪/拉直、画笔大小增减                    | 每项均有可编辑按键按钮；须检查与画布工具态冲突。                                                              |
| 控制       | 视图快捷键：放大/缩小/适应/100%、循环缩放、全屏、原图对比                                   | 每项均有可编辑按键按钮；页面显示循环缩放为 Space，源码文档另称 Z，需实机核对最终行为。                        |
| 控制       | 评分 0–5、色标无/红/黄/绿/蓝/紫                                                             | 12 个可编辑按键按钮可见。                                                                                     |
| 控制       | 面板：调整/裁剪/蒙版/AI/预设/元数据/分析/导出                                               | 8 个可编辑按键按钮可见；页面未列 J/Y/反斜杠等新快捷键，需核对是否遗漏于自定义列表。                           |
| 控制       | 全部重置为默认值                                                                            | 按钮可见；未点击，避免改写用户自定义键位。                                                                    |

### 8.2 尚需在原生编辑器逐按钮点检的清单

按源码可达入口列出，不写“UI 已确认”：编辑器顶栏 **返回图库、变体切换、撤销、重做、历史步骤、原图、分屏、区域亮度、全屏**；右侧工具轨 **调整、裁剪、蒙版、消除、预设、信息、导出**；直方图 **折叠、阴影裁剪、高光裁剪、模式切换（full）**；调整页 **自动、重置、配置文件、快照保存/应用/删除、11 面板标题展开、各面板右键复制/粘贴/重置**；底栏 **评分、复制、粘贴、同步、选择性设置、快速筛选、预览、信息、导出、编辑、缩放适应、缩放滑杆、数值缩放、胶片栏折叠**。每个命名入口的功能行已经在上表对应章节说明；原生点检完成后应回填“可见/禁用/结果/错误/截图”。

## 9. RAW Editor 独有能力，避免误列为 ACR 缺口

图库相册和标签管理、书画扫描拼接、焦点堆栈、区域亮度工具、参考图色彩迁移、负片转换、拼图和水印，是 RAW Editor 自身产品线。它们可以保留，但不应抵消上表对基础 RAW 颜色、预览和导出一致性的验收。独立功能的范围见 [`README.md`](../README.md) 与 [`docs/project-progress.md`](project-progress.md)。

## 10. 开发追赶顺序与可验收交付

### P0：建立可信 RAW 开图和编辑基线（先于继续加滑杆）

1. **修正“配置文件”控件语义**：把 Basic/AgX 改称“色调映射”，单独做 DCP/相机配置文件选择、默认值、强度与侧车记录；支持重新打开完全复现。`ControlsPanel.tsx` 是第一处显性问题。
2. **落实画质基准**：按已有 `QA.1/QA.2` 登记 Sony/Nikon/Canon/Fuji 至少 8 个真实 RAW 场景，并固定 ACR 19.0 同图导出作为**人工参考**（不要求逐像素模拟 Adobe 私有算法）。测试白平衡灰卡、中性肤色、高光、阴影、去雾、纹理与 16 位输出。参考 [`tests/acceptance/general-raw-datasets.json`](../tests/acceptance/general-raw-datasets.json) 与 [`docs/tasks/general-raw-ux.md`](tasks/general-raw-ux.md)。
3. **默认路径性能**：60MP 首图、连续切 20 张、100%/200% 缩放、滑杆拖动、局部蒙版、全尺寸导出记录 P50/P95、峰值内存、预览/导出差异。当前 `basic` 默认不用原生直出，需以默认产品构建评估。
4. **修复处理版本契约**：白平衡/DCP/去雾/局部细节算法变更需要可重现的 process version；旧 sidecar 重开不可无提示变色。对照 ACR 的 Process Version 思路。

### P1：完成日常摄影师闭环

5. **按表补足关键编辑控制**：锐化 Radius/Detail；亮度降噪 Detail/Contrast；色彩降噪 Detail/Smoothness；镜头去边色相范围/取样；黑白混色；白/黑裁剪辅助；面板临时眼睛；固定 RGB 采样点。
6. **局部工具一致性**：主体/天空/前景、刷子、渐变、色/明度/深度范围、加减相交、复制同步，均测旋转与裁剪后坐标、60MP 预览/导出和重启 sidecar。每一项至少覆盖 1 个极端边缘样片。
7. **批量可靠性**：50 张选择性同步/导出、取消、失败恢复；实现或明确放弃 ACR 两种曝光匹配、全景投影/边界控制。输出 JPEG/TIFF/P3/Rec.2020 校验 ICC、位深、元数据和尺寸。
8. **可解释的增强**：Raw Details 应有明确开关与结果；AI Denoise 应报告源文件支持、处理进度、输入/输出关系及能否无损重调。Super Resolution 不应以灰置入口冒充可用。

### P2/P3：覆盖 ACR 19 的高级与生成式功能

9. P2：Lens Blur 五种光斑与修正笔刷、Glow 五风格及参数、Trim 透明裁切、红眼/宠物眼、固定采样器、景观/人物/物体蒙版、自动灰尘/反射/瑕疵、DNG/HDR 增益图、会话堆叠与隐藏。
10. P3：Generative Expand/Remove、跨图 Mark to Remove、Content Credentials、Adobe Bridge/Photoshop 特有的智能对象集成。先评估本地模型/服务成本、隐私和许可，再决定是否追赶。

### 每项“完成”的统一门槛

一个表格项只有同时满足 **控件可达、真实素材视觉检查、预览/全尺寸导出一致、撤销/重做、sidecar 重启恢复、批量作用范围、错误/取消可恢复**，才从“已接线”升为“已验收”。与 ACR 对比时记录版本、输入文件 SHA-256、色彩配置、GPU/系统和输出设置。对 Adobe AI 结果只比较用户任务完成度，不宣称算法等价。

## Adobe 官方依据

[adobe-new]: https://helpx.adobe.com/camera-raw/desktop/whats-new/whats-new.html
[adobe-ui]: https://helpx.adobe.com/camera-raw/desktop/get-started/overview-and-setup/introduction-camera-raw.html
[adobe-open]: https://helpx.adobe.com/camera-raw/desktop/get-started/overview-and-setup/navigate-open-save-images-camera.html
[adobe-keys]: https://helpx.adobe.com/camera-raw/desktop/get-started/overview-and-setup/default-keyboard-shortcuts.html
[adobe-tone]: https://helpx.adobe.com/camera-raw/desktop/using/make-color-tonal-adjustments-camera.html
[adobe-profiles]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/adjust-color-rendering-camera-camera.html
[adobe-effects]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/vignette-grain-effects-camera-raw.html
[adobe-lut]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/apply-luts-to-photos-in-camera-raw.html
[adobe-enhance]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/sharpening-and-noise/enhance.html
[adobe-blur]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/sharpening-and-noise/lens-blur.html
[adobe-crop]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/crop-rotate-and-geometry/rotate-crop-retouch-images-camera.html
[adobe-remove]: https://helpx.adobe.com/camera-raw/desktop/ai-and-generative-features/enhanced-spot-removal-tool-camera-raw.html
[adobe-red]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/masking-and-local-adjustments/red-eye-camera-raw.html
[adobe-masks]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/masking-and-local-adjustments/masking.html
[adobe-presets]: https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/presets.html
[adobe-pano]: https://helpx.adobe.com/camera-raw/desktop/hdr-and-advanced-output/create-panoramas.html
[adobe-hdr]: https://helpx.adobe.com/camera-raw/desktop/hdr-and-advanced-output/hdr-output.html
[adobe-settings]: https://helpx.adobe.com/camera-raw/desktop/get-started/overview-and-setup/camera-raw-settings.html
