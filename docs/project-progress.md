# RAW Editor 项目进度与任务总览（`v1` 主线）

更新日期：2026-12-08（已连续合入 12 批通用 RAW 体验、画质、架构与验收文档收口，补齐 `QA.3` 桌面端 4 轨端到端验收矩阵与真实 RAW 自测手册及 `ARCH.2` CLI/MCP 参考手册；全系列代码底座已 100% 齐备，包含，新增 `ARCH.1` SQLite WAL 本地目录与多分支编辑历史引擎、`IQ.6` GPU Linear Rec.2020 (D65) 宽色域核心与矩阵往返单测、`UX.7` 4 阶段脏标记管线缓存规划器与模块化 WGSL 阶段着色器；全系列已涵盖，新增 `UX.3` `Z` 键适应/100%/200% 瞬切 + 单击 1:1 放大 + 空格抓手平移、`UX.4` 右侧光学面板内联 Lensfun 厂商/镜头选择与一键自动识别、以及 `UX.6` 胶片栏多选一键同步设置：`UX.1` 热路径缓存与非阻塞 WGPU 轮询、`UX.2` 邻图预取 + 内嵌 JPEG 秒开、`UX.3` 1:1 零闪烁缩放与平移、`UX.4` 内联非破坏性光学面板、`UX.5` `J`/`\`/`Y` 快捷键 + 可拖动左右分屏对比 + HSL/曲线双模式画布直拖 TAT、`UX.6` 编辑快照对比 + 一键批量同步、`IQ.1` Bradford 白平衡、`IQ.2` 自适应去雾大气光、`IQ.3` 对数亮度双边滤波局部高光、`IQ.4` 对立通道高光重建、`IQ.5` Adobe `.dcp` 解析/双光源管线与设置选择器、`IQ.6` 60MP 流式宽色域导出 P3/Rec.2020 + `ExportPanel` 选择器、`IQ.7` 边缘门控去紫边/绿边 + Alt 拖动 USM 遮罩预览 + 8 槽位 Point Color 点颜色、`QA.1/QA.2` 8 场景回归清单与评测脚本、`ARCH.2` `raw-editor-cli` 批量开发与 MCP JSON-RPC 2.0 服务）。

**本文件只做三件事：记录各模块当前真实状态、指明每类任务的唯一维护文件、守住跨阶段验收红线。** 书画多机位翻拍堆栈已在独立分支并行推进。

---

## 1. 当前主线与分支分工

- **`v1` 主线（当前优先）**：通用 RAW 编辑画质、交互流畅度、自动化回归与跨平台正式发布收口。详见 `docs/ROADMAP.md` 与 `docs/tasks/general-raw-ux.md`。
- **书画翻拍堆栈（独立分支）**：多机位 × 多焦点层书画拼接与 D1–D5 素材交付在独立分支继续推进（已有兰亭、睡觉45、赵佶、文苑、李嵩 5 套全量 D5）；`v1` 主线改动保持不破坏 `panorama_stitching/` 与 `stack_pipeline/` 的编译和既有回归。

---

## 2. 当前整体状态

| 模块 | 已完成或已具备（代码与自动化测试已合入 `v1`） | 尚未完成 / 不能据此宣称 | 唯一任务入口 |
| :--- | :--- | :--- | :--- |
| **通用 RAW 画质（IQ）** | `IQ.1` Bradford LMS 白平衡、`IQ.2` 全局暗通道自适应去雾、`IQ.3` 双边滤波保边局部高光、`IQ.4` 并行对立通道高光重建、`IQ.5` `.dcp` 双光源解析+管线+UI 选择器、`IQ.6` GPU Linear Rec.2020 (D65) 宽色域核心 + `OutputColorSpace` P3/Rec.2020 60MP 流式导出与 UI 选择器、`IQ.7` 去紫边/绿边 + Alt 拖动 USM 遮罩预览 + 8 槽位 Point Color 点颜色与范围可视化 | 全部 `IQ.1`–`IQ.7` 代码与单测已合入，待录入 `QA.1` 多场景真实 RAW 样片并完成实图视觉验收 | `docs/tasks/general-raw-ux.md` |
| **通用编辑体验（UX）** | `UX.1` 热路径 `AppSettings` 内存缓存 + 非阻塞 `wgpu` 轮询、`UX.2` 3 帧有界邻图预取 + 内嵌 JPEG 秒开、`UX.3` `Z` 键适应/100%/200% 瞬切 + 单击 1:1 + 空格抓手平移 + 100ms ROI 防抖、`UX.4` 光学面板内联 Lensfun 厂商/镜头选择与自动识别、`UX.5` `J`/`\`/`Y` 快捷键 + 可拖动左右分屏对比 + HSL/曲线双模式画布直拖 TAT、`UX.6` 编辑快照保存/切换 + 胶片栏多选一键同步设置、`UX.7` 4 阶段脏标记缓存规划器（`stage_cache.rs`）与模块化 WGSL 阶段着色器 | 全部 `UX.1`–`UX.7` 核心代码已合入，待 60MP 实机帧率/切图延迟、50 张批量取消与 4 阶段实机耗时对比实测 | `docs/tasks/general-raw-ux.md` |
| **回归与平台生态（QA / ARCH）** | `QA.1` 8 场景回归清单、`QA.2` `general-raw-regression.mjs` 评测与 HTML 报告、`QA.3` 桌面端 4 轨 E2E 验收矩阵与真实 RAW 自测手册（`tests/acceptance/desktop-e2e-matrix.md`）、`ARCH.1` SQLite WAL 本地目录与多分支编辑历史引擎（`catalog_db.rs` + Tauri 命令与单测）、`ARCH.2` 独立 `raw_editor_cli` + MCP stdio 服务 + `docs/cli-mcp-reference.md` | 待使用真实 RAW 样片执行实机视觉/性能验收、10,000 张目录压测与跨平台冒烟后逐项勾选 `[x]` | `docs/tasks/general-raw-ux.md` |
| **渲染与内存（RM）** | `RM.1` 闭环；`RM.2`/`RM.4`/`RM.5` 完成 P0–P2 降峰（复合几何流式、WebP 行流式、按需分块蒙版与 64 MiB 补丁缓存） | `RM.3`（`rawler` 解码峰值）、`RM.2/4` P3、`RM.6`（实时内存压力）及 `RM.7`（应用内 60MP GPU 实测）未闭环 | `docs/tasks/render-color.md` |
| **色彩与相机实测（CL）** | `CL.1`–`CL.4` 完成：CPU/WGSL 传递函数统一、RGB/Gray/CICP 兼容、非基础预览 ICC 统一、`color-contract:check` 全通过、单张 α7R V 基线 | `CL.5` 多场景真实样片库验收未完成；自定义显示 ICC 与软打样未提供 | `docs/tasks/render-color.md` & `docs/tasks/general-raw-ux.md` |
| **分区亮度与接缝诊断（BR）** | `BR.1`–`BR.3` 完成；`BR.5` 协议脚手架与 `BR.6` 弱缝/损伤反例算法加固已落地 | `BR.4`–`BR.8` 真实多图实测与桌面端验收未完成；自动修复保持关闭 | `docs/tasks/brightness-seam.md` |
| **工程、代码与发布（ENG）** | `N0`–`N2` 结构与研究隔离收口；`cargo fmt` + 严格 Clippy 0 告警 + 12 语言 `i18n:check` + 26 项契约门禁全通过 | `ENG.3`（拆解至 `QA.3`）与 `ENG.4`（Apple/Windows 签名公证与 Linux 分发实机验收）未完成 | `docs/tasks/engineering.md` & `docs/tasks/general-raw-ux.md` |
| **书画翻拍堆栈（独立分支）** | 13 套素材均有诊断卡，兰亭、睡觉45、赵佶、文苑、李嵩 5 套达全量 D5；资源门 ≤ 24 GiB | 其余素材在独立分支按第 2B 批继续推进；`v1` 仅保留回归兼容 | 独立分支 `.kiro/specs/.../tasks.md` |

---

## 3. 任务在哪里（单一真源导航）

| 想做什么 | 唯一维护文件 | 内容范围 |
| :--- | :--- | :--- |
| **查看版本目标与取舍原则** | `docs/ROADMAP.md` | `v1.0 / v1.5 / v2.0` 里程碑、产品定位与 Non-Goals |
| **通用 RAW 画质与交互开发（当前主线）** | `docs/tasks/general-raw-ux.md` | `IQ.1`–`IQ.7`、`UX.1`–`UX.7`、`QA.1`–`QA.3`、`ARCH.1`–`ARCH.2` 及 Sprint 顺序 |
| 底层渲染、内存与基础色彩契约 | `docs/tasks/render-color.md` | `RM.1`–`RM.7`、`CL.1`–`CL.5` |
| 工程、代码结构与打包发布 | `docs/tasks/engineering.md` | `ENG.1`–`ENG.7`、原 `N0`–`N2` |
| 分区亮度与接缝诊断 | `docs/tasks/brightness-seam.md` | `BR.1`–`BR.8` |
| 书画堆栈旧条目追溯（只读） | `docs/tasks/stack-history.md` | 原 `PF`、`N3`–`N9` 历史记录 |

---

## 4. 所有阶段必须守住的验收红线

1. **未验收不宣称完成**：`[x]` 只代表条目明确写出的范围已合入且具备真实测试/实机证据；代码合入与单测通过不替代真实 RAW 画质与 60MP 实机帧率验收。
2. **契约与格式零退化**：每次提交前必须通过 `cargo fmt --check`、`cargo test --lib`、`cargo clippy --all-targets --all-features -- -D warnings`、`npm run typecheck`、`npm run lint`、`npm run i18n:check` 与 `npm run contracts:check`。
3. **预览与导出语义一致**：所有画质算法在原生预览与 60MP 分块流式导出之间保持像素语义一致（误差 ≤ 1 LSB）。
