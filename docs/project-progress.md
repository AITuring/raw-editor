# RAW Editor 项目进度与任务总览（`v1` 主线）

更新日期：2026-12-07（同步分支策略：**书画多机位翻拍堆栈已迁至独立分支开发**；`v1` 主线当前聚焦**通用 RAW 编辑画质、交互体验与正式可交付收口**，新增 `docs/ROADMAP.md` 与 `docs/tasks/general-raw-ux.md`；同步 2026-11-27 至 11-30 已落地的 `CL.2/CL.3`、`RM.2/RM.4/RM.5` P0–P2 与 `ENG.4` Clippy 清零进度）。

**本文件只做三件事：记录各模块当前真实状态、指明每类任务的唯一维护文件、守住跨阶段验收红线。** 长篇历史验收日志已归档至 `docs/archive/`，不再在总入口堆叠。

## 1. 当前主线与分支分工

* **`v1` 主线（当前优先）**：补齐通用 RAW 编辑的画质（真白平衡、保边局部光照高光/阴影、真高光重建、DCP 相机配置、宽色域工作空间）与交互流畅度（原生 `wgpu` Surface 直出、切图秒开预取、消灭高频弹窗），并完成 60MP 实机实测与跨平台签名发布。详见 `docs/ROADMAP.md`。

* **书画翻拍堆栈（独立分支）**：多机位 × 多焦点层书画拼接与 D1–D5 素材交付在独立分支继续推进（截至 2026-12-07 已有兰亭、睡觉45、赵佶、文苑、李嵩 5 套全量 D5）；`v1` 主线改动保持不破坏 `panorama_stitching/` 与 `stack_pipeline/` 的编译和既有回归。

## 2. 当前整体状态

| 模块 | 已完成或已具备 | 尚未完成 / 不能据此宣称 | 唯一任务入口 | 
| ----- | ----- | ----- | ----- | 
| **通用 RAW 画质（IQ）** | `rawler` 基础解码、`AgX` 色调映射、固定 sRGB v4 ICC 闭环、基础局部蒙版与 AI 选区/降噪 | 伪 RGB 乘法白平衡、缺传感器域真高光重建、单像素 `pow` 高光/阴影缺保边局部光照、缺 DCP 相机配置与 Rec.2020 工作空间 | `docs/tasks/general-raw-ux.md` | 
| **通用编辑体验（UX）** | 四级渲染框架、基础直方图/波形图、胶片栏与多语言界面 | 默认仍走 WebView JPEG 预览（编码 \~40 ms 导致滑块发黏）、缺切图内嵌 JPEG 秒开与邻图预取、高频工具关在 Modal、缺吸管/TAT 等画布工具 | `docs/tasks/general-raw-ux.md` | 
| **渲染与内存（RM）** | `RM.1` 闭环；`RM.2`/`RM.4`/`RM.5` 已完成 P0–P2 降峰（复合几何单遍流式、WebP 行流式、按需分块蒙版与 64 MiB 有界补丁缓存） | `RM.3`（`rawler` 解码峰值）、`RM.2/4` P3、`RM.6`（实时内存压力）及 `RM.7`（应用内 60MP GPU 实测）未闭环 | `docs/tasks/render-color.md` | 
| **色彩与相机实测（CL）** | `CL.1`–`CL.4` 完成：CPU/WGSL 传递函数统一、RGB/Gray/CICP 输入兼容、5 处非基础预览 ICC 统一、`color-contract:check` 25/25 通过、单张 α7R V 基线建立 | `CL.5`（多光源/高 ISO/逆光/色卡/多机身真实样片库与画质回归）未完成；尚未支持自定义显示 ICC 与软打样 | `docs/tasks/render-color.md` & `docs/tasks/general-raw-ux.md` | 
| **分区亮度与接缝诊断（BR）** | `BR.1`–`BR.3` 完成；`BR.5` 评测协议脚手架与 `BR.6` 弱缝/损伤反例算法加固已落地 | `BR.4`（通用实图验收）、`BR.5`–`BR.7`（真实多幅标注书画实测与自动修复）、`BR.8`（桌面端完整验收）未完成；自动修复保持关闭 | `docs/tasks/brightness-seam.md` | 
| **工程、代码与发布（ENG）** | `N0`–`N2` 结构与研究隔离收口；CI 门禁与 12 语言 `i18n:check` 补齐；128 个 Rust 文件严格 Clippy 清零（0 告警）；Rust 库测试 1122 passed / 0 failed | `ENG.3`（已拆解至 `QA.3` 桌面端通用模块实机矩阵）与 `ENG.4`（Apple/Windows 签名公证与 Linux 分发实机验收）未完成 | `docs/tasks/engineering.md` & `docs/tasks/general-raw-ux.md` | 
| **书画翻拍堆栈（独立分支）** | 13 套素材均有诊断卡，兰亭、睡觉45、赵佶、文苑、李嵩 5 套达全量 D5；资源门 ≤ 24 GiB | 其余素材在独立分支按第 2B 批继续推进；`v1` 仅保留回归兼容 | 独立分支 `.kiro/specs/.../tasks.md` | 

## 3. 任务在哪里（单一真源导航）

**每类任务只在一个文件里维护和勾选。** 开工前先核对下表：

| 想做什么 | 唯一维护文件 | 内容范围 | 
| ----- | ----- | ----- | 
| **查看版本目标与取舍原则** | `docs/ROADMAP.md` | `v1.0 / v1.5 / v2.0` 里程碑、产品定位与 Non-Goals | 
| **通用 RAW 画质与交互开发（当前主线）** | `docs/tasks/general-raw-ux.md` | `IQ.1`–`IQ.7`、`UX.1`–`UX.7`、`QA.1`–`QA.3`、`ARCH.1`–`ARCH.2` 及 Sprint 顺序 | 
| 底层渲染、内存与基础色彩契约 | `docs/tasks/render-color.md` | `RM.1`–`RM.7`、`CL.1`–`CL.5` | 
| 工程、代码结构与打包发布 | `docs/tasks/engineering.md` | `ENG.1`–`ENG.7`、原 `N0`–`N2` | 
| 分区亮度与接缝诊断 | `docs/tasks/brightness-seam.md` | `BR.1`–`BR.8` | 
| 书画堆栈旧条目追溯（只读） | `docs/tasks/stack-history.md` | 原 `PF`、`N3`–`N9` 历史记录 | 

## 4. 专项技术合同文档导航

| 文档 | 用途 | 
| ----- | ----- | 
| `docs/color-pipeline.md` | 色彩空间语义、ICC 转换规则、WGSL 传递函数与导出边界 | 
| `docs/render-strategy.md` | 四级渲染策略、缓冲所有权收敛与 60MP 内存基线 | 
| `docs/adaptive-brightness.md` | 分区亮度场、自适应校正与接缝诊断能力边界 | 
| `docs/source-layout.md` | 源码模块布局与依赖方向检查清单 | 
| `tests/acceptance/sony-a7rv-60mp-baseline.md` | α7R V 60MP 单样片范围化基线（待扩展为 `QA.1` 多场景样本集） | 

## 5. 所有阶段必须守住的验收红线

1. **未验收不宣称完成**：`[x]` 只代表条目明确写出的范围已合入且具备真实测试/实机证据；合成基准或代码合并不能替代真实 RAW 画质与实机帧率验收。

2. **契约零退化**：任何改动合入 `v1` 前必须通过：

   * `cargo test --manifest-path src-tauri/Cargo.toml --lib`

   * `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings`

   * `npm run typecheck && npm run lint && npm run contracts:check`

3. **预览与导出语义一致**：所有画质算法（白平衡、去雾大气光、保边局部光照、高光重建、DCP、Rec.2020 AgX）在原生预览与 60MP 分块流式导出之间必须保持像素语义一致（误差 ≤ 1 LSB），不得引入导出无法复现的预览黑魔法。

4. **文档防漂移**：每次里程碑收口时同步刷新本文件 §2 状态表与顶部日期；禁止在总入口与子任务文件里重复维护同一份待办清单。