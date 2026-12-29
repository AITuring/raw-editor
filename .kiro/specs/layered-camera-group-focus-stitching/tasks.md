# 书画多机位翻拍：产品分析、缺陷与开发任务

**书画堆栈的开发入口。** 先看 §1–§3 了解产品现状和问题，再按 §4 领任务；§6 起是规则和参考。其他类型的任务不在本文件：

| 类别                                      | 文件                                                         |
| ----------------------------------------- | ------------------------------------------------------------ |
| 总入口：整体状态、验收证据、文档导航      | [project-progress.md](../../../docs/project-progress.md)     |
| 工程、代码结构、打包发布（ENG、原N0–N2）  | [engineering.md](../../../docs/tasks/engineering.md)         |
| 分区亮度与接缝诊断（BR）                  | [brightness-seam.md](../../../docs/tasks/brightness-seam.md) |
| 渲染、内存与色彩（RM、CL）                | [render-color.md](../../../docs/tasks/render-color.md)       |
| 堆栈旧条目（原PF、N3–N9）的完整说明，只读 | [stack-history.md](../../../docs/tasks/stack-history.md)     |

技术合同在本目录 [requirements.md](requirements.md) 与 [design.md](design.md)。原《书画推进计划》已并入本文件并归档为 [artwork-stack-plan-2026-11-12](../../../docs/archive/artwork-stack-plan-2026-11-12.md)。

**怎么用**：一项任务交给一个 agent 一次完成，brief 按 §8 模板写。开始前检查：依赖已勾选；“冲突”里的任务没有在进行；需要的资源槽排得到（§6.1）。进行中的进展写在 lane 卡 `docs/artwork-lanes/<任务号>.md`；只有 L0（集成/守门）勾选本文件。`[x]` 表示已完成并合入 `v1`。

## 1. 产品分析

**定位（2026-11-11 用户确认）**：书画多机位翻拍专用工具。给定一幅书画的一次或多次翻拍（多机位、每机位多焦点层，可能混合焦段和相机），输出一张整幅清晰、无可见拼接块的原生分辨率成片。每个像素可追溯到源图；证据不足时明确说明哪里不足，不静默生成。固定机位微距等通用焦点堆栈只做回归保护，不追加能力。

**与开源和成熟软件比较**（详见[开源对比](../../../docs/focus-stack-open-source-comparison.md) §7）：开源的焦点堆栈工具（focus-stack、ChimpStackr、ShineStacker、PlaneFuse、OpenFocus）只处理固定机位；拼接工具（Hugin、OpenCV Stitcher、ASHLAR、BigStitcher）不处理每个机位内的焦点层。“多机位 × 多焦点层 × 平面书画 × RAW × 超大画布”这个组合目前没有现成项目覆盖。

| 方面               | 我们                                                                                      | 开源最佳实践                   | 判断                           |
| ------------------ | ----------------------------------------------------------------------------------------- | ------------------------------ | ------------------------------ |
| 来源追溯与证据门禁 | 每个像素有 owner/Coverage/alpha 和 Stack_Report；无可验证重叠就拒绝；冻结二进制逐像素回归 | 弱                             | 领先                           |
| 书法笔画细节       | 硬 owner，不平均错位细节，避免双影                                                        | 金字塔/加权融合在残差下出双影  | 领先                           |
| 特征与配准召回     | FAST/BRIEF；阆苑 0–2 的 1,061 个探针只有 23 个通过                                        | SIFT/ECC/LightGlue/RoMa 可选   | 差距大                         |
| 边接受阈值         | 按素材逐步校准的固定阈值                                                                  | 置换检验从数据估计（ASHLAR）   | 差距中高                       |
| 接缝与色调         | 低频 tone + 证据约束 owner 增益；曝光/反光差异下接缝可见                                  | 整图多频带 + 曝光/渐晕联合优化 | 差距中高                       |
| 速度与资源         | 9 张 NEF 约 330–530 秒、9–12 GB；堆栈管线无 GPU                                           | GPU/CPU 自动选择               | 差距大（任务不同，不能直接比） |
| 交互修复与复核     | 无修图入口，无对齐复核视图                                                                | 来源锁定修图、多层输出         | 缺失                           |
| 外部基准           | 无                                                                                        | MFIF benchmark、交叉验证       | 缺失                           |

**结论**：正确性和可追溯性是我们的长处，要保持；短板集中在配准召回、接缝色调、全量规模（内存和耗时）和面向用户的复核修图。改进顺序按“先让每套真实素材到 D5，再补产品能力”。

## 2. 当前缺陷

起点基于 `base-2026-11-12` 的实测，后续任务5–17、4B/4C结果在对应行更新（2026-11-23复核；[base-p1 摘要](../../../docs/benchmarks/base-p1-codex-port.json)、[I1 摘要](../../../docs/benchmarks/i1-integration-baseline.json)）。

| #   | 缺陷                                         | 证据                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | 影响                                                                                                                                                                                    | 对应任务                       |
| --- | -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| 1   | 兰亭接缝已修复并交付                         | 任务6 r2：跨owner P95 4→3、max7→6、>6处2→0；QG/严格保护和中等层通过；2026-11-23 用户复看整图+C1–C6 通过                                                                                                                                                                                                                                                                                                                                                                                                                   | 已达D5（第一套全量交付）                                                                                                                                                                | 6、2B.3（完成）、19            |
| 2   | 祁序仍未通过验收                             | 原联合0.1的owner覆盖0.889、边界失败；祁序1/2分别0.25均QG fail，2另有噪声比失败，排除与细节donor均已登记。任务11收口（2026-11-22）：DSC_3882正确factor 1.254602 clean A/B后local-scale仍6/8，boundary 3/15→4/16变差，QG fail                                                                                                                                                                                                                                                                                               | 原生全量未验收；单源factor无效                                                                                                                                                          | 11（诊断收口）、2B（C2）       |
| 3   | 枫鹰仍未通过验收                             | 原0.1尺度比/边界失败、owner证据不足、112未解析；0.25尺度比/owner失败、边界pass、未解析0，6张渲染JPEG按预期排除。任务12收口：owner fallback、resampling、DSC04916 factor均未通过；factor修复单点，但owner coverage 0.9714→0.9709并新增2个boundary失败                                                                                                                                                                                                                                                                      | 原生全量未验收                                                                                                                                                                          | 12（诊断收口）、2B（C2）       |
| 4   | 全量原生仍未验收                             | base下7次scale=0.25全量诊断（[任务5摘要](../../../docs/benchmarks/task-5-full-baseline.json)）；scale=1只有4C阆苑84张（rejected）与任务16马远2 control（diagnostic rejection）两次全量原生运行                                                                                                                                                                                                                                                                                                                            | 已能按实际阻断归组，仍不能据此交付原生成片                                                                                                                                              | 5.1–5.6、11–17、2B             |
| 5   | 阆苑全量尺度/边界仍未通过                    | 10张余量约0.012px的历史结论保留；84张0.25闭环收敛但尺度比/边界QG失败、密度保护旁路。4C scale=1 rejected：closure `unreliable`（direct P95 3.5277px）、density `invalid_native_jacobian_probes`（invalid 82）、QG local-scale两项fail。任务13收口：10个local-scale失败点residual支持区内0/外10；所需因子1.08615–1.76232，无全局倍率；offender 0↔17 support 0.42051、scale 1.17565、inliers 174<249；station17组内drift为station0的2.77×/3.81×。导出后参考配准指标失败（66匹配、内点<40）使harness exit 101，原生判定未执行 | 全量原生未验收；harness缺陷掩盖原生判定                                                                                                                                                 | 13、2B.4、2B.8、2B.9           |
| 6   | 并发负载下结果可能不同                       | I1f 的 9 张热跑与枫鹰并发时站点关系内点不同而失败，独立重跑通过。2026-11-23确认机制：需求3.5的120秒墙钟图割预算使输出随线程数和负载变化（r2：t1、t2与t5/t8不同，t2两次互不相同）。2B.12改为确定性计算量后，r3矩阵8次均为v28                                                                                                                                                                                                                                                                                               | 线程数维度已修复；并发、改名乱序、取消、OOM 仍未验证                                                                                                                                    | 2B.12（完成）、22              |
| 7   | 规模化耗时高，原生资源已测但质量未过         | 0.25阆苑84张约70.7min/14.418GiB，文苑126输入约159.3min/14.074GiB；阆苑scale=1独占试跑约163.83min/12.69GiB，84/84预检通过、未超24GiB，但harness exit101、closure/QG拒绝；重复融合仍是性能归因候选                                                                                                                                                                                                                                                                                                                          | 本轮未触发任务15硬条件；原生资源可行性与原生质量验收继续分离                                                                                                                            | 15                             |
| 8   | 固定阈值迁移性差                             | 3px、1%、相关系数 0.8/0.9 等按素材校准                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | 新素材容易误拒或误收                                                                                                                                                                    | 7                              |
| 9   | 缺少面向用户的复核与修图                     | 没有对齐复核视图、失败说明和来源锁定修图                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | 用户无法自己定位和修正问题                                                                                                                                                              | 9、20、21                      |
| 10  | 无参考图的素材只能靠人看                     | 祁序、马远2、睡觉、文苑没有参考图                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | D4 依赖用户时间                                                                                                                                                                         | §6.3 复看队列                  |
| 11  | 诊断与失败状态不统一                         | Stack_Report 诊断和最终发布状态未覆盖所有路径（原 N3.3、N7.3）                                                                                                                                                                                                                                                                                                                                                                                                                                                            | 失败难定位                                                                                                                                                                              | 储备 R1、R6                    |
| 12  | 文苑输入/色调仍有问题                        | 任务14收口：schema-8排除合同闭合，但DSC_4885物理缺失（0字节、无可恢复副本）；density两尺度均`nonidentity_world_residual` bypass；scale=1 tone max 8.778901/142处，34–39 replay 9.420790/95处；owner/source identity已核对，剩余为witness-local content/photometric mismatch                                                                                                                                                                                                                                               | 未作原生验收；scale=1唯一阻断为tone硬拒                                                                                                                                                 | 14（诊断收口）、2B（C4、2B.9） |
| 13  | 密度放大与闭环门槛冲突                       | `output_density.rs` `validate_output_closure` 把closure值乘以密度因子再与3px比较：睡觉2.5386→×1.37891→3.5005，马远2 2.6047→×1.17676→3.0651，赵佶2.768→×1.29297→3.5795。需求7.8原文单位为“世界坐标原生像素”                                                                                                                                                                                                                                                                                                                | 基础closure通过的三套素材仍被输出像素闭环拒绝                                                                                                                                           | 2B（C1、2B.10）                |
| 14  | 残差形变雅可比违反合同，被density bypass掩盖 | 任务16 residual-aware诊断合成尺度min 0.0172509 / p01 0.8607 / median 1.056，最坏station8/source18 [8097,5409]（[摘要](../../../docs/benchmarks/task-16-residual-aware-density-diagnostic-result.json)）；按需求8.3/8.4/8.9推得尺度大致不应低于0.75                                                                                                                                                                                                                                                                        | `nonidentity_world_residual` 旁路使阆苑0.25、文苑、马远2 scale=1 的密度规划不可审计                                                                                                     | 2B.8、2B（C7）                 |
| 15  | v1 HEAD 的9张输出已偏离v28，合入前未跑回归   | 二分（2026-11-23，睡觉9张scale=1、8线程）：`c9aa8950`、`01eaf132` 仍为v28 `718a903d…`，`0b6147b1` 起为 `6b7a5b26…`，约41.9%像素不同、QG仍pass；分组/融合/站点关系/闭环相同，tone与QG统计不同。`0b6147b1` 带入任务14的三条生产 owner 规则（`stale_owner_should_yield`、seam 处换到 canvas-like 一侧、`native_revisit_candidate_should_replace`），合入前没有跑中等层（最后一次是 task-6）。见[摘要](../../../docs/benchmarks/2B12-graph-cut-work-budget-control-r1.json)                                                   | 已处理（用户选a）：`72fd0df4` 只回退这三条生产规则、保留test-only诊断，本地v1快进；9张回到 `718a903d…`，中等层5/5通过（`matrix-2b13-r1-medium`）。任务14的 owner guard 需重新按§6.3提交 | 2B.13（完成）、14              |

## 3. 改进计划

**路线**：基础设施（第 0 批）→ 摸清每套素材现状并修兰亭（第 1 批）→ 按素材逐套推进到 D5（第 2 批）→ 先拿第一个 D5 并按失败类型跨素材修复（第 2B 批，2026-11-23 起；第 2 批各项均以诊断收口结束、无生产修复合入）→ 补产品能力（第 3 批）。每一批的目标：

| 批次     | 目标                                                              | 退出条件                                                   |
| -------- | ----------------------------------------------------------------- | ---------------------------------------------------------- |
| 第 0 批  | 多 agent 能安全地同时工作（一个编译、一个运行，排队，不占满机器） | 任务 1–4 完成，演练通过                                    |
| 第 1 批  | 每套素材有诊断卡；兰亭接缝回到 P95≤3；注册与阈值的离线证据        | 任务 5–9 完成                                              |
| 第 2 批  | 祁序、枫鹰、阆苑 84、文苑 126 等逐套到 D3/D4/D5                   | 至少 3 套素材 D5                                           |
| 第 2B 批 | 先拿第一个 D5；跨素材修复与 QG 合同决策                           | 兰亭 D5；决策清单经用户逐条批准；至少 2 套新 D3 入复看队列 |
| 第 3 批  | 修图、复核视图、确定性矩阵、书画几何                              | 视诊断与用户需求                                           |

**单套素材交付等级**：逐级推进，只有 D5 才算这套素材交付；任何回退都记录原因。

| 等级 | 名称             | 判据                                                                                      |
| ---- | ---------------- | ----------------------------------------------------------------------------------------- |
| D1   | 能出预览         | scale≤0.25 运行完成；每张源图要么参与，要么被明确排除并写明原因；失败时能定位到失败阶段   |
| D2   | 原生出图         | scale=1 写出 RGBA16 TIFF，来源 Coverage/owner/alpha 合同通过，`output.written` 与文件一致 |
| D3   | 门禁通过         | Quality Gate pass（足量 ROI），闭环 converged 或明确不适用；未通过项不靠改阈值消除        |
| D4   | 用户视觉确认     | 用户看过整图和关键原生裁片并确认；无参考图的素材也必须由用户确认                          |
| D5   | 可复现且资源合规 | 同一冻结二进制独立运行两次输出摘要一致；峰值 RSS 不超过资源门；回归保护已冻结             |

**资源门（本机 Apple M5，10 核，32 GiB）**：单次运行峰值 RSS ≤ 24 GiB（25,769,803,776 B），超过即判资源失败。耗时暂不设硬门槛，全量摸底后由用户给出范围。

### 3.1 基础版本与素材

- **分支（2026-12-07 用户决定）**：堆栈开发移到 `focus-stack` 分支（worktree `.worktrees/focus-stack`，自 v1 `918380a7` 分出），`v1` 留给主站开发。堆栈的代码、文档、tasks.md 只提交到 `focus-stack`；需要主站改动时把 v1 合并进来，回合 v1 须用户批准。堆栈编译用独立 target 目录，不与主站共用 `src-tauri/target`。
- **工作目录（2026-12-08 用户规定）**：只在 `.worktrees/focus-stack` 里工作，不切分支，只用 `git push origin focus-stack`；不改主目录 `/Users/dp/Desktop/raw-editor` 的代码、分支和文件，v1 的合并由用户在推送时自己处理。例外：运行工具仍把输出、冻结程序、槽状态和堆栈编译目录写到主目录的 `output/`（被 git 忽略；用户选 a）。任务 22 的提交已从 `lane/2B.31/determinism-matrix` 原样移到 `focus-stack`（`20eb4c67`），该 lane 分支与 `.worktrees/2B.31-determinism` 不再使用。
- **基础版本**：`v1` 上的标签 `base-2026-11-12`（I1 + codex 移植，回归输出与 I1 逐字节相同，见 [base-p1 摘要](../../../docs/benchmarks/base-p1-codex-port.json)）。之后每次 L0 合入并冻结的版本都直接落在 `v1` 上；其他历史分支不作开发起点。
- 素材目录 `/Users/dp/Downloads/书画拼图`（只读），清单 `tests/acceptance/focus-stack-datasets.json`。

全量素材 D5 目前 6 套：兰亭（2026-11-23）、睡觉45、赵佶、文苑、李嵩（2026-12-07）、夏圭（2026-12-09）。文苑、赵佶、李嵩、夏圭的 D5 覆盖当前堆栈代码（`2B26-cross-magnification-r1`）；睡觉45 的 D5 只覆盖 2B.20 二进制，v1 成片 `a0993728…` 变了，原因排查中（2B.33）。

D5 跨版本规则（用户 2026-12-07 批准，原话“算！”）：某成片已由同一冻结二进制两次得到相同 TIFF 并通过 D4 时，新版本（如合入后的 v1）跑一次、TIFF 逐字节相同，即视为 D5 覆盖新版本，不必再跑第二次；TIFF 有任何变化则按新成片重新走 D4 与同二进制两次。睡觉 9 张子集是回归保护用的 D5，不算全量交付。

| 数据集              | 输入         | 当前等级 / 最新证据                         | 已知情况                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ------------------- | ------------ | ------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| lanting 兰亭        | 45 JPEG      | **D5**（2026-11-23）                        | task6 r2 TIFF `29852099…`：同冻结二进制两次一致，当前v1（`bcddb6a6`）与回退版中等层仍逐字节相同；QG pass/8ROI、v4严格保护通过；峰值RSS≤12.52GiB；用户复看整图+C1–C6回复“通过”（D4）。见[D5收口](../../../docs/benchmarks/lanting-d5-closure-r1.json)                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| langyuan 阆苑女仙   | 84 NEF       | 前 10 张 D3；84 张 diagnostic rejection     | 10 张两次一致，输出 P95 距 3px 门槛约 0.012px。84 张：5.5 的 0.25（约70.7min/14.418GiB，QG fail）；4C scale=1 rejected（12.69GiB/9829.78s，closure unreliable、local-scale fail）；任务13收口                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| wenyuan 文苑图      | 126 NEF      | **D5**（2026-12-07，覆盖 v1）；前 10 张 D3  | 2B.26（`2B26-cross-magnification-r1`，v1 `728a483c` 同源）scale=1：quality_accepted / pose_review_required，同冻结二进制两次 TIFF `41259858…` 一致，峰值 RSS≤15.35GiB；用户复看 R20261207-1 回复“看起来还行，都接受”（D4）。见[D5收口](../../../docs/benchmarks/wenyuan-d5-closure-r1.json)。旧记录： 126 张：5.6 的 0.25（约159.3min/14.074GiB）；任务14收口，scale=1唯一阻断为tone（max 8.778901）；DSC_4885 为0字节文件、已显式排除；2026-12-03 C7+C4 scale=1：closure unreliable（43站），QG pass，tone degraded 5.772/53处，density 因无效探针旁路；原生拒绝原因由 tone 变为闭环                                                                                                   |
| qixu 祁序（1+2）    | 75 + 98 NEF  | 0.25 能出图，QG fail                        | 祁序1/2 分别 0.25 运行（5.3），均 QG fail（local-scale、边界、owner覆盖0.91138/0.87345，祁序2另有噪声比）；任务11收口；legacy路径；两次拍摄相隔两天；无参考图                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| fengying 枫鹰雉鸡   | 63 + 17 + 24 | 0.25 能出图，QG fail                        | 三文件夹110输入 0.25（5.4）：尺度比/owner fail（0.97136）、边界 pass、未解析0，6张渲染JPEG排除；任务12收口；legacy路径；头部倍率约1.4倍                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| mayuan-2 马远2      | 47 NEF       | diagnostic rejection                        | 5.1 的 0.25 被输出像素闭环拒绝（3.0651>3）；任务16 scale=1 control：local-scale pass、closure converged，剩余 boundary（2个可测，1个3.0px）、`effective_pixel_count` 证据不足、owner unresolved 163（5×5 stencil test-only 降到0）；2026-12-03 C7+C4 scale=1：factor 1.480，tone applied 1.125，QG 仍差 boundary（2样本，4.0/1.0px）与 owner（112处不可测）                                                                                                                                                                                                                                                                                                                             |
| sleeping 睡觉       | 45 NEF       | 9 张子集 D5；**45 张 D5**（2026-12-07）     | 9 张是全局回归保护。45 张：`2B20-median-quadrants-r1`（v1 `e62d54ba`）scale=1 quality_accepted，同冻结二进制两次 TIFF `23cf88d4…` 一致，峰值 RSS≤11.28GiB；用户复看 R20261206-1 回复“这三套可以”（D4）。若合入 2B.26，TIFF 预计会变，需重新 D4。见[D5收口](../../../docs/benchmarks/sleeping45-d5-closure-r1.json)。旧记录：5.2 的 0.25 被 `output_pixel_closure_limit_exceeded` 拒绝（2.5386×1.37891=3.5005）；任务16                                                                                                                                                                                                                                                                  |
| chibi 赤壁          | 48 NEF       | D1；diagnostic rejection                    | 任务17：local-scale 6/8失败、boundary 4/155失败、tone degraded max ΔE00 10.0429（2↔5）；source witness `native_source_sampling_unmapped`；不授予 native/D3                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| lisong 李嵩         | 46 NEF       | **D5**（2026-12-07；2026-12-09 覆盖 v1）    | `2B20-median-quadrants-r1` scale=1：quality_accepted，两次 TIFF `d6ea9761…` 一致，峰值 RSS≤12.45GiB；用户复看 R20261206-2 回复“这三套可以”（D4）；v1 `lisong-s1-v1-r1` TIFF 仍为 `d6ea9761…`（2026-12-09）。见[D5收口](../../../docs/benchmarks/lisong-d5-closure-r1.json)。旧记录： 任务17：只有 boundary fail（P95 1.7252，6个可测）；station9↔13 局部笔画内容不一致；tone max ΔE00 0.5646（D1）/0.9196（后续复核），均<1.5；density applied（factor 1.1845703125）                                                                                                                                                                                                                   |
| xiagui 夏圭         | 48 NEF       | **D5**（2026-12-09，覆盖 v1）               | 2B.20 `xiagui-s1-weekend-r1` 与 v1 `xiagui-s1-v1-r1` TIFF 均为 `32d5bc12…`（跨版本规则），峰值 RSS≤10.62GiB；用户复看 R20261206-3 回复“这三套可以”（D4）。见[D5收口](../../../docs/benchmarks/xiagui-d5-closure-r1.json)。旧记录： 任务17：boundary 7/46失败（2.4287–3.5658），station3↔9；tone 1.3807、density applied（factor 1.201171875）                                                                                                                                                                                                                                                                                                                                           |
| lidong 李东         | 25 NEF       | D1；diagnostic rejection（结构性）          | 任务17：几何3个不连通分量，桥接候选尺度1.27/1.36超范围；fallback QG也 fail；不强行桥接                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| zhaoji 赵佶         | 47 NEF       | **D5**（2026-12-03；2B.20 成片 2026-12-07） | 2B.20（`2B20-median-quadrants-r1`，v1 `e62d54ba`）scale=1：quality_accepted，factor 1.463，同冻结二进制两次 TIFF `2800c489…` 一致，峰值 RSS≤11.60GiB；用户复看 R20261207-2 回复“可以，通过”（D4）。v1 构建（`2B26-cross-magnification-r1`）`zhaoji-s1-v1-r1` TIFF 仍为 `2800c489…`（2026-12-08），按跨版本规则 D5 覆盖 v1。见[D5收口 r2](../../../docs/benchmarks/zhaoji-d5-closure-r2.json)。旧记录：C7（`2B15-c7-residual-density-r1`）scale=1：quality_accepted，factor 1.456；同冻结二进制两次 TIFF `bbad663a…` 一致；峰值 RSS≤8.74GiB；用户复看 R20261202-1 通过（D4，含上方装裱边线已知瑕疵）。C7 分支尚未合入 v1。见[D5收口](../../../docs/benchmarks/zhaoji-d5-closure-r1.json) |
| mayuan-psd 马远 PSD | 14 PSD       | 暂缓                                        | 2026-11-12 用户决定先不做；不进入任何任务和矩阵                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

## 4. 任务清单

### 已完成

- [x] S0 / ENG.6 两条代码线集成，冻结 I1（2026-11-12）。见[I1 摘要](../../../docs/benchmarks/i1-integration-baseline.json)。
- [x] ENG.7 codex 分支评估与移植，打标签 `base-2026-11-12`（2026-11-12）。见[base-p1 摘要](../../../docs/benchmarks/base-p1-codex-port.json)。

### 第 0 批：并行基础设施（N8.5）

先完成本批，之后的任务才按 §6 的槽和目录规则运行。任务1的资源槽与冻结工具已验收，使用方式见 [stack-lab说明](../../../scripts/stack-lab/README.md)。任务2的单次运行、矩阵与内存门、任务3模板与复看队列、任务4线程预算修复与真实两槽演练均已验收。第0批基础设施任务1–4完成；4A–4C补充统一报告、输入预检、确定性矩阵和一次原生资源试跑，其中4B只完成工具，真实矩阵见2B.2。

- [x] 1. 资源槽与冻结二进制工具（2026-11-17）
  - 目标：`slot.py build|run|exclusive|status` 与 `freeze.py --label <label> [--worktree <path>] [--adopt <exe>]`，行为按 §6.1、§6.2。
  - 修改：`scripts/stack-lab/slot.py`、`freeze.py`、`common.py`。
  - 资源：`build` 槽（冻结一次）。依赖：无。冲突：无。
  - 完成标准：两个同类请求确实排队，`status` 显示占用者；上限与 `nice` 生效；用 `output/acceptance/base-p1/candidate-release-binary` 冻结出 `binaries/base-2026-11-12`，SHA 与 base-p1 一致；label 重复时拒绝。
  - 验收：17项隔离进程测试通过；真实base冻结SHA与原记录一致、原始提交及523项清单保留；真实Cargo编译/冻结、执行入口及3项定向冒烟通过。见 [任务卡](../../../docs/artwork-lanes/1-resource-freeze.md)及[机器摘要](../../../docs/benchmarks/task-1-resource-freeze.json)。此条仅验收任务1；后续状态见各条，不宣称已完成完整线程确定性演练。

- [x] 2. 单次运行与回归矩阵脚本（2026-11-17）
  - 目标：`run.py`（一次素材运行，自动排队 `run` 槽，写 `execution.json`/`analysis.json`：QG、未通过项、来源计数、峰值 RSS、内存门、wall、`contended`、TIFF SHA；兰亭取景运行附纸面审计和严格保护）和 `matrix.py --tier quick|medium|extended|full`。
  - 修改：`scripts/stack-lab/run.py`、`matrix.py`、`lanting_audit.py`，新数据文件 `tests/acceptance/regression-matrix.json`（每套素材一行预期：TIFF SHA、QG、闭环、已知失败的失败特征）。
  - 资源：`run` 槽。依赖：1。冲突：无。
  - 完成标准：对 `base-2026-11-12` 跑一遍中等层，全部与 [base-p1 摘要](../../../docs/benchmarks/base-p1-codex-port.json) 一致；故意给错一条预期时矩阵报失败并自动用 `exclusive` 重跑。
  - 验收：32项工具测试、快速层7项、中等层5/5通过；5份TIFF均与冻结基线相同，兰亭严格保护通过。独立副本故意写错SHA，两轮真实运行（run→exclusive）均保留该差异，矩阵按预期返回1。7次运行最大RSS10.371GiB≤24GiB，最终产物复核通过。见[任务卡](../../../docs/artwork-lanes/2-run-matrix.md)及[机器摘要](../../../docs/benchmarks/task-2-run-matrix.json)。此条仅验收任务2；任务3–4以各条状态为准。

- [x] 3. lane 卡与复看队列模板（2026-11-17）
  - 目标：`docs/artwork-lanes/README.md`（lane 卡模板、诊断卡模板、新素材接入步骤）和 `docs/artwork-lanes/review-queue.md`（待看 ≤3 套、按批记录）。
  - 修改：`docs/artwork-lanes/`。资源：无。依赖：无。冲突：无。
  - 完成标准：诊断卡字段覆盖 §4 任务 5 的全部输出项；复看队列能看出当前待看几套、每批包含哪些路径。
  - 验收：lane/诊断卡与新素材步骤齐全，覆盖任务5的9组输出字段；复看队列含当前表、批次和历史，跨批次待看≤3且绑定整图/原生裁片路径与版本。当前已登记0/3，不自动授予D4。17项文档核对通过；纯文档不重跑素材。见[模板说明](../../../docs/artwork-lanes/README.md)、[复看队列](../../../docs/artwork-lanes/review-queue.md)及[任务卡](../../../docs/artwork-lanes/3-templates.md)。该条仅验收任务3模板；任务4以其记录为准。

- [x] 4. 线程上限核对与两槽演练（2026-11-17）
  - 目标：确认 §6.1 的上限不改变基线，并实际演练一次“一个编译 + 一个运行 + 一个排队”。
  - 内容：9 张在 `RAYON_NUM_THREADS=5` 下运行，核对 TIFF 是否仍等于 v28；同时在 `build` 槽做一次冻结，再提交第二个运行请求验证排队；核对 `contended` 标记和输出隔离。
  - 资源：`build` + `run`。依赖：1、2。冲突：无。
  - 完成标准：结果写入 lane 卡；L0 勾选本批任务 1–4。若 TIFF 不同，记为 N8.2 缺陷，基线运行改用 `exclusive` 默认线程，并请用户决定。
  - 验收：修复独立预处理池6线程绕过Rayon=5的问题；旧冻结二进制无合同验证时强制exclusive。r2真实编译+运行+排队、nice、contended和输出隔离全部通过；两次9张的全局/预处理均5，TIFF=v28。快速层7项、Rust1095/0/44、35项工具测试、中等层5个范围均通过且TIFF保持冻结值，最大RSS11.876GiB。见[任务卡](../../../docs/artwork-lanes/4-two-slots.md)及[机器摘要](../../../docs/benchmarks/task-4-two-slots.json)。不外推N8.2完整确定性或其他全量素材。

- [x] 4A. 统一报告与输入预检（R1/R3/R6，2026-11-23）
  - 目标：运行前检查缺失、非文件和零字节源；统一记录 `accepted`、`preview_only`、`degraded`、`rejected`、`resource_failed`、`cancelled` 和 `not_run`，保留旧 `status` 与拒绝返回码。
  - 修改：`scripts/stack-lab/run.py`、`tests/stack-lab/test_runs.py`。`expectedSkipped` 中的空源只能作为显式 `input_preflight.explicit_exclusions` 记录，其他空源在 native harness 启动前拒绝。
  - 验收：schema=2 的 `execution.json`/`analysis.json` 写入输入预检、统一状态和失败原因；预检失败不生成 `run.log`、不启动 native；既有QG、阈值、fallback和拒绝语义不变。

- [x] 4B. 有界确定性矩阵（N8.2/N8.3，2026-11-23；r3 真实矩阵通过，见 2B.12）
  - 目标：在 `exclusive` 槽对冻结二进制按线程 `1,2,5,8`、每档至少两次运行，比较状态、QG、闭环、来源计数、输出元数据和输出 SHA；wall/RSS/报告路径只作资源观察，不参与确定性判定。
  - 入口：`scripts/stack-lab/determinism.py`；报告写入 `output/acceptance/<lane>/determinism-<label>/determinism.json`。`--dry-run` 只验证配置，不启动素材。
  - 验收：工具单元测试通过；矩阵明确标记尚未覆盖的改名/乱序、并发、取消、OOM 和 provider fallback，不把未运行项写成通过。sandbox 中的 r1 尝试因 required nice/setpriority 以 exit `127` 阻断，已保留 `blocked` 证据；在具备同一调度权限的环境中，r2 对已有 D5 的 `sleeping-9-6479` 完成 8 次 native，全部 driver/QG pass，但矩阵判定 determinism fail：线程1两次相同，线程2两次彼此不同，线程5/8各自重复相同但与线程1/2不同。峰值 RSS `10.07GiB`、内存门通过；不把 QG pass 当作 determinism pass，不改生产路径。见 [sleeping-9 r2矩阵](../../../output/acceptance/task-4b/determinism-sleeping9-r2-escalated/determinism.json)、[r2摘要](../../../docs/benchmarks/task-4b-sleeping9-determinism-r2.json)、[r1环境阻断](../../../docs/benchmarks/task-4b-determinism-blocked-r1.json)。
  - 2026-11-23复核：`slot.py` 的 `lower_priority()` 调 `os.setpriority` 提高 nice 值，普通进程本可这样做；r1 的 EPERM 来自 agent 沙箱（macOS Seatbelt），不是合同问题。随后在具备同一调度权限的环境完成 `determinism-sleeping9-r2-escalated`：8 次 native 均退出0且QG pass，但稳定签名输出SHA不一致，线程2还出现同线程重复漂移；4B保持未勾选，N8.2缺陷交决策。后续不再用r3重跑掩盖差异，见 2B.2。

- [x] 4C. `scale=1` 独占资源试跑（2026-11-23）
  - 目标：在4A/4B通过后，对一个无物理缺失源的84/126张素材执行一次 `exclusive` 原生运行，记录 `execution.json`、`analysis.json`、Stack_Report、输出合同、峰值RSS、wall、磁盘和确定性签名；不修改共享阈值或预期。
  - 完成标准：无论通过、资源失败还是QG拒绝，都保留完整证据并更新对应诊断卡；若超过24GiB，转任务15的tile/流式方案，不能放宽资源门。
  - 验收：阆苑84张、scale=1、exclusive、84/84输入预检通过；峰值RSS `13,631,864,832B`（12.69GiB）低于24GiB，wall `9829.78s`，产物目录约`2.9GiB`。TIFF写出与artifact validation通过，TIFF与canvas均为34670×10560。harness exit 101 来自 `focus_stack_fixture.rs:750` 对验收指标的 `.expect()`：参考图 `DSC_3762_FocusStack.jpg` 配准失败（66个descriptor匹配、内点不足40，partial-reference窗口均 `fit_inliers_below_40`），panic 发生在TIFF写出之后、`focus-stack result:` 行和原生验收判定之前；runner 因缺少 result 行把它报成“verified TIFF dimensions do not match the rendered result”，这是误报（2026-11-23更正，修复见 2B.4）。其余结论不变：closure `unreliable`（max direct-pair p95 `3.5277px`）、density 因 `invalid_native_jacobian_probes` bypass，QG fail（local-scale 两项 fail），统一状态为 `rejected`；不授予D2/D3，不改阈值、bounds、fallback或拒绝语义。证据见[阆苑scale=1试跑机器摘要](../../../docs/benchmarks/task-4c-langyuan-scale1-pilot-r1.json)与[任务13诊断卡](../../../docs/artwork-lanes/13-langyuan-diagnostic.md#scale1独占资源试跑)。

### 第 1 批：第 0 批完成后

本批任务修改区域互不重叠，但都要排队用槽。任务5本轮使用缺少共享限额验证的旧冻结基线，按任务4兼容规则全部占`exclusive`（两槽）；任务6的兰亭运行使用`run`，任务6、7、8与接缝诊断共用`build`。

- [x] 5. 全量摸底（N3.5，只跑不改代码，2026-11-18）
  - 每项一套素材，彼此独立，可由不同 agent 领取；都用 `binaries/base-2026-11-12`，scale 0.25，产出一张诊断卡（参与/排除的源图及原因、实际路径和 station 数、停止阶段、N4.5 失败链计数、峰值 RSS、wall、预览和最明显问题的位置、初步判断归哪个区域组、是否需要任务 7–8 或 15 的横向能力）。
  - 修改：只写 `docs/artwork-lanes/S2-<dataset>.md` 和 `docs/benchmarks/`。冲突：无（只排队）。
  - 验收：按同一冻结base完成7次scale=0.25全量运行，585个输入均有来源账，7张诊断卡/机器记录齐全，失败、未运行和观测缺口原样保留；输入/参考/二进制摘要保持，最大RSS15.582GiB。无生产代码、质量阈值或正式基线改动，不新增原生D2/D3或用户D4。旧基线按任务4规则均独占、Rayon≤8。见[总摘要](../../../docs/benchmarks/task-5-full-baseline.json)。
  - [x] 5.1 马远2 47 张（`exclusive`；[诊断卡](../../../docs/artwork-lanes/S2-mayuan-2.md)）
  - [x] 5.2 睡觉 45 张（`exclusive`；[诊断卡](../../../docs/artwork-lanes/S2-sleeping.md)）
  - [x] 5.3 祁序1 75 张、祁序2 98 张分别跑（均`exclusive`；[祁序1](../../../docs/artwork-lanes/S2-qixu-1.md)、[祁序2](../../../docs/artwork-lanes/S2-qixu-2.md)）
  - [x] 5.4 枫鹰三文件夹110输入（`exclusive`；与base的0.1记录按相同来源范围对照，[诊断卡](../../../docs/artwork-lanes/S2-fengying.md)）
  - [x] 5.5 阆苑84张（`exclusive`；[诊断卡](../../../docs/artwork-lanes/S2-langyuan.md)）
  - [x] 5.6 文苑126张（`exclusive`；[诊断卡](../../../docs/artwork-lanes/S2-wenyuan.md)）

- [x] 6. 兰亭纸面接缝（N6.5，流式 mosaic 组，2026-11-18）
  - 目标：纸面跨 owner 阶跃 P95 从 4 降回 ≤3，边界 >6 处数不增加，QG 仍 pass，严格保护通过；视觉变化进入复看队列。
  - 修改：`mosaic/streaming_mosaic.rs`、`streaming_illumination.rs`、`quality_gate_runner/*`。
  - 资源：`build` + `run`。依赖：1、2。冲突：任务 11、12（同区域）。
  - 验收：同位重叠图直接拟合渲染增益基，独立holdout与旧场回退、8%限幅；纸面P95 4→3、max7→6、>6处2→0，QG pass/8ROI、unresolved0，输入/owner/coverage/canvas保持。快速7组、Rust1098/0/44、最新Node19项、中等5/5均过；r2同冻结二进制两次原生TIFF相同，中等最大RSS10.726GiB。只更新本素材v4加严合同及矩阵行，其他素材/旧锐度floor/共享QG阈值不变。已本地合入；[任务卡](../../../docs/artwork-lanes/6-paper-seams.md)、[机器摘要](../../../docs/benchmarks/lanting-task-6-paper-seams.json)、[复看队列](../../../docs/artwork-lanes/review-queue.md)R20261118-1待看1/3，仍D3，不自授D4/D5。

- [x] 7. 置换检验离线实验（PF.8，2026-11-18）
  - 目标：用已保存的匹配点和代理图，统计随机不相邻机位对能达到的相似度分布，与现有固定门槛对照，看能否识别重复题字/人物造成的假边；阆苑 0–2 为第一条测试边。只写 test-only 代码和报告，不改生产路径。
  - 修改：注册实验区域（新测试模块）、`docs/`。资源：少量 `build`。依赖：1。冲突：无。
  - 验收：阆苑84张只读代理/保存匹配点完成1000次确定置换，真实跨组边76条；随机NCC P99=0.976218，真实边39/76高于；0–2原生64 inliers/1.260px与代理NCC不在同一统计域。仅test-only，未改生产路径、Stack_Report、阈值或素材基线。见[任务卡](../../../docs/artwork-lanes/7-permutation.md)及[机器摘要](../../../docs/benchmarks/langyuan-task-7-permutation.json)。

- [ ] 8. 注册 provider 离线对照（PF.10 注册部分）
  - 目标：FAST/BRIEF、SIFT 或 AKAZE、ECC 精修、LightGlue+DISK/ALIKED（ONNX）对照，指标见[开源对比 §10.2](../../../docs/focus-stack-open-source-comparison.md)；provider 只提交候选，最终门禁不变；不用 SuperPoint 权重和 MASt3R。
  - 修改：注册实验区域中与任务 7 不同的文件、`docs/`。资源：少量 `build`。依赖：1。冲突：无。
  - 2026-11-19延期：provider边界、fallback和能力审计完成，OpenCV与RaCo-ALIKED-LightGlue候选均已运行；learned descriptors→Rust adapter/geometry gate 仍阻断，未写入 pose、Stack_Report 或 QG。见 [任务卡](../../../docs/artwork-lanes/8-provider-audit.md) 与 [延期决策](../../../docs/benchmarks/task-8-final-decision-r1.json)。

- [x] 9. 来源锁定修图设计（N5.5，只写文档，2026-11-18)
  - 目标：交互与数据合同：owner 覆盖层格式、可选来源的判定（有效 Coverage 且已配准）、撤销、导出与 Stack_Report 记录、人工区域不计入自动 QG。
  - 修改：`docs/` 新文件。资源：无。依赖：无。冲突：无。
  - 验收：完成来源/owner/Coverage/footprint锁定合同、撤销事件链、坐标系/digest绑定、导出sidecar和人工区域QG排除规则；仅文档，无生产实现。见[任务卡](../../../docs/artwork-lanes/9-source-lock-design.md)。

- 10. 书画接缝诊断（可选）：在 [brightness-seam.md](../../../docs/tasks/brightness-seam.md) 的 BR.5–BR.7 跟踪，本文件不另勾选。修改前端与诊断区域，少量 `build`，与本批其他任务无冲突。

### 第 2 批：按诊断卡修复（需要对应的任务 5 诊断卡）

每项的具体目标在诊断卡出来后由 L0 写入 brief。同一区域组内一次只有一项在改代码，其余可以先做诊断。

- [ ] 11. 祁序到 D3（流式 mosaic 组）
  - 依赖：5.3、6 已合入。冲突：任务 6、12。
  - 摸底brief：祁序1/2均走legacy，0.25分别因尺度/边界/owner覆盖及噪声等判据失败；按两张S2卡复核实际排除、soft-frame donor和局部几何，不先修改正式预期。
  - 2026-11-22诊断收口：固定输入/排序/source contract 后完成 DSC_3882 source-specific factor clean A/B；两组 source contract/memory gate 通过但 QG 仍 fail，停止 factor 扫描，不进入生产或D3，交接任务12。见 [任务卡](../../../docs/artwork-lanes/11-qixu-diagnostic.md) 与 [交接摘要](../../../docs/benchmarks/qixu-task-11-to-task-12-handoff-r1.json)。
- [ ] 12. 枫鹰到 D3（流式 mosaic 组）
  - 依赖：5.4；任务11已完成诊断收口且无生产合入。冲突：任务 6、11。
  - 摸底brief：0.25的DSC04916局部尺度比及owner覆盖0.971365仍失败；保留6张渲染JPEG排除、原0.1对照和曝光/反光观察，先按S2卡定位，不把边界pass外推为原生完成。
  - 2026-11-22诊断收口：owner fallback、source resampling 与 DSC04916 geometry factor 均完成 bounded 证据；QG 仍 fail，停止扫描，不进入生产或D3，交接任务13。见 [任务卡](../../../docs/artwork-lanes/12-fengying-diagnostic.md) 与 [交接摘要](../../../docs/benchmarks/fengying-task-12-to-task-13-handoff-r1.json)。
- [ ] 13. 阆苑 84 张到 D2/D3（站点求解组）
  - 依赖：5.5；任务12已完成诊断收口且无生产合入。冲突：任务 14、15。
  - 摸底brief：84张0.25尺度比/边界QG失败，非恒等残差下密度保护旁路；参考图指标失败另属导出后测量链。按S2卡先核查残差/尺度与边界，再推进原生。
  - 2026-11-23续证：scale=1独占资源试跑已完成但 closure/QG/native 拒绝；只读 residual-support 审计 inside=0/outside=10，source-to-world sensitivity 所需因子 `1.08615–1.76232` 不支持全局倍率；closure offender 候选 support `0.42051`、scale ratio `1.17565`、direct P95 `3.52766px`，且 inliers `174` 低于 accepted 最小 `249`；station Jacobian 倒数 `1.17960` 与拟合尺度接近，两站均 topology ambiguous。bounded correspondence-support、source/Jacobian witness 与 topology/source membership 审计均已完成：两站成员集合精确匹配 source-alignment capture group，但 station 17 的组内 center drift median/max `139.21/211.43px`，约为 station 0 `50.25/55.54px` 的 `2.77x/3.81x`；未产生生产修正。停止扫描，不改生产阈值/bounds/fallback，不重复全量 native；仅在出现新拓扑或来源证据时重开 test-only 审计。完整收口摘要见 [scale=1 closure](../../../docs/benchmarks/task-4c-langyuan-scale1-closure-r1.json)。
- [ ] 14. 文苑 126 张到 D2/D3（站点求解组）
  - 依赖：5.6；任务13已完成根因诊断收口且无生产合入。冲突：任务 13、15。
  - 摸底brief：先处理空源DSC_4885的完整性/排除合同，核查0.25与native入口判据范围、密度旁路及tone ΔE4.605；QG汇总pass不覆盖这些拒绝/降级，色调问题需跨组支持。
  - 2026-11-23根因诊断收口：schema-8入口合同闭合但空源物理缺失；density 两尺度均 bypass；scale1 tone boundary 仍拒绝，34–39 replay 收敛到 witness-local content/photometric mismatch；不改生产阈值/bounds/fallback，交接任务16。见 [任务卡](../../../docs/artwork-lanes/14-wenyuan-diagnostic.md) 与 [根因摘要](../../../docs/benchmarks/wenyuan-task-14-root-cause-closure-r1.json)。
- [ ] 15. 必要性能（PF.9，含未移植的 5 个接缝提速提交）
  - 只在诊断卡显示超内存门或无法跑完时启动；接缝提速修改 `stitching/station_seam_*`，属站点求解组。计时只在 `exclusive` 下。依赖：相应诊断卡。冲突：任务 13、14。
- [ ] 16. 马远2、睡觉 45 张推进
  - 依赖：5.1、5.2。本轮两套均因输出像素闭环门拒绝、未出预览，L0据诊断卡归站点求解组；与13、14、15冲突，仍按批次/依赖串行推进。
  - 诊断收口（2026-11-20起，产品决策brief 2026-11-21）：马远2 scale=1 control 的 local-scale pass、closure converged，但 boundary（2个可测，1个3.0px）fail、`effective_pixel_count` 证据不足、owner unresolved 163；5×5 owner stencil（test-only）将 unresolved 降到0，boundary 仍 fail；residual-aware density 诊断合成尺度 min 0.0172509。保留 diagnostic rejection，交接任务17；跨素材修复转入第 2B 批（C1、C3、C5–C7）。见 [任务卡](../../../docs/artwork-lanes/16-station-density.md) 与 [最终决策](../../../docs/benchmarks/task-16-final-decision.json)。
- [ ] 17. 新素材接入（以后每套新素材一项）
  - 登记 manifest → D1 → 诊断卡 → 归组。修改：`tests/acceptance/focus-stack-datasets.json`、`docs/artwork-lanes/`。冲突：无。
  - 2026-11-23当前批次：赤壁、李嵩、夏圭、李东、赵佶均完成 D1/诊断与必要 bounded 证据，全部 diagnostic rejection；赵佶 station12 A/B 仍因 output-density closure 超限，停止 factor 扫描。所有记录运行内存门通过，不改生产阈值、bounds、fallback、tone 或 pose；后续仅在新假设或新素材登记时重开。见 [五组批次收口](../../../docs/benchmarks/task-17-new-materials-closure-r2.json)。

### 第 2B 批：先拿第一个 D5，跨素材修复（2026-11-23 规划）

第 2 批的任务 11–17 都以“诊断收口、停止扫描、不进生产”结束，全量 D5 仍为 0 套。失败集中在几类跨素材问题：local-scale（祁序、枫鹰、阆苑、赤壁、李东）、边界描线（祁序、阆苑0.25、马远2、李嵩、夏圭、赤壁）、密度/闭环（睡觉、马远2、赵佶、阆苑、文苑）、tone（文苑、赤壁、阆苑0.25）。逐套调参解决不了这些问题，其中几项是合同层面的冲突（§2 第13、14行）。

本批两条线并行：

- **线A**：用户看兰亭复看包，在非沙箱终端完成确定性矩阵，让兰亭走完 D4→D5（2B.2、2B.3）。
- **线B**：跨素材修复。先修 harness，再做 what-if 工具和根因诊断，汇总成 QG 合同决策清单（C1–C7），由用户逐条批准后才落地（2B.4–2B.11）。

规则：QG 合同修订只在用户逐条批准后进入生产，未批准项不进生产；资源槽、24GiB 门、拒绝语义、只有 L0 勾选本文件的规则不变；每项按 §8 brief 模板交给一个 agent 完成。

```mermaid
flowchart LR
  T1[2B.1 文档校正] --> T4[2B.4 harness修复]
  T1 --> T5[2B.5 QG what-if]
  T1 --> T7[2B.7 有效像素元数据]
  T1 --> T8[2B.8 残差雅可比]
  T1 --> T9[2B.9 探针与tone诊断]
  T5 --> T6[2B.6 决策清单]
  T7 --> T6
  T8 --> T6
  T9 --> T6
  T6 -->|用户逐条批准| T10[2B.10 实施已批准变更]
  T4 --> T10
  T10 --> T11[2B.11 候选素材到D3]
  T2[2B.2 确定性矩阵] --> T3[2B.3 兰亭D4→D5]
  T3 --> T11
```

决策清单条目（2B.6 产出，用户逐条批准）：

| 编号 | 条目                                                                               | 主要受影响素材         |
| ---- | ---------------------------------------------------------------------------------- | ---------------------- |
| C1   | 闭环门槛单位：基础世界原生像素，还是密度放大后的输出像素                           | 睡觉、马远2、赵佶      |
| C2   | 混合倍率素材的局部尺度参考：继续以最细来源为准（放大画布），还是采用参考倍率       | 阆苑、枫鹰、赤壁、李东 |
| C3   | 边界描线可测样本 <8 时，是否只按单点 max≤3.0 判定、不算 P95                        | 马远2、李嵩            |
| C4   | tone 边界 ΔE：继续硬拒 / 只在两侧纸面内容匹配的像素上测量 / 降级后交 D4 由用户判断 | 文苑、赤壁、阆苑       |
| C5   | owner 反查 stencil 3×3→5×5                                                         | 马远2                  |
| C6   | 缺少原生采样元数据的来源如何计入 `effective_pixel_count`                           | 马远2 等含单帧站的素材 |
| C7   | residual-aware 密度规划进入生产，取代 `nonidentity_world_residual` 旁路            | 阆苑、文苑、马远2      |

- [x] 2B.1 文档校正，并把本批任务写入本文件（2026-11-23）
  - 目标：消除 tasks.md 与 [project-progress.md](../../../docs/project-progress.md) 中过时、矛盾的表述，写入本批 brief。
  - 修改：本文件 §2、§3、§3.1、§4（4B、4C、8、16、本批）；`docs/project-progress.md` §1、§2、§7.1、§7.2、§8；在 [4C机器摘要](../../../docs/benchmarks/task-4c-langyuan-scale1-pilot-r1.json) 追加 `correction` 字段（原字段不改）。资源：无。依赖：无。冲突：无。
  - 验收：纯文档；两份文件的相对链接均指向存在的文件；4C JSON 校验合法；过时表述已清除（阆苑84/文苑126张写成未运行、马远2写成无基线、project-progress §8称tasks.md只是跳转页、任务7重复日期、把4C尺寸不一致当作当前结论）；“资源门”段落只出现一次；`focus-stack-datasets:check` 与 `focus-stack-regression:check` 通过。未编译、未跑素材、未改代码或阈值，不授予任何 D4/D5。

- [x] 2B.2 4B 状态清理与确定性矩阵真实运行（线A；r2 失败已归因，修复后 r3 通过）
  - 目标：拿到第一份真实的线程确定性证据，或如实记录中断。
  - 做法：
    1. r1 的 sandbox 阻断证据保留；r2-escalated 已完成，8 次 attempt 均有 terminal `analysis.json`，不清理原始矩阵或 holder 历史。
    2. 不再启动 r3 掩盖 r2 差异；若要复核，必须使用同一冻结 binary、同一独占合同和独立输出目录。
  - 资源：`exclusive`；需非沙箱执行权限（用户已同意授予）。依赖：无。冲突：任何占槽任务（排队即可）。
  - 禁止：绕过 nice/setpriority 合同、直接调用 native、改 `slot.py` 的 fail-closed 行为。
  - 完成标准：r2 已如实记录为 `fail`：8 次均 driver/QG pass，但线程1 SHA `0c40966c…` 重复一致，线程2两次不同，线程5/8均为 `718a903d…` 且与线程1/2不同；峰值 RSS `10.07GiB`≤24GiB。该差异记为 N8.2，交用户决策，不重跑掩盖。
  - 根因（2026-11-23，只读分析 Stack_Report 与 TIFF 像素）：需求3.5的图割预算是墙钟120s（`focus_fuser/ownership_solver.rs` 约833–857行、`station_fusion.rs` 约296行），超时后返回 `per_cell_minimum()` 并记 `PerCellFallback`。图割耗时随线程数变化：t1 的 station0/2 为约145/217s，两次都回退，所以结果稳定但不同；t2 的 station2 为123.7s（回退）与117.8s（图割），同线程两次结果不同；t5/t8 均在70s内完成图割，输出等于v28。t5与t8的报告只差耗时、RSS和线程数。像素差：t1/t2 与 t5 约60–66%像素不同，t2两次之间5.75%不同。并发负载拖慢图割也可能是§2第6行 I1f 差异的原因（未验证）。见[根因补充](../../../docs/benchmarks/task-4b-sleeping9-determinism-r2-root-cause.json)。
  - 演示：`output/acceptance/task-4b/determinism-sleeping9-r2-escalated/determinism.json`；摘要为 `docs/benchmarks/task-4b-sleeping9-determinism-r2.json`。4B 保持未勾选，直到 N8.2 决策和修复验证完成。

- [x] 2B.3 兰亭 D4→D5 收口（线A，2026-11-23）
  - 目标：拿到第一套全量 D5。
  - 做法：准备一页确认清单（整图 + C1–C6 六对原生裁片及各自要看的问题，见 [复看包](/Users/dp/Desktop/raw-editor/output/acceptance/task-6/review-r2/README.md)）；用户逐项回复后，把原话记入 [复看队列](../../../docs/artwork-lanes/review-queue.md) R20261118-1 并关闭、移入历史批次。汇总 D5 证据到 `docs/benchmarks/lanting-d5-closure-r1.json`：同冻结二进制两次 TIFF SHA（`29852099…`）、峰值 RSS 11,103,862,784B（≤24GiB）、v4 严格保护矩阵行，若 2B.2 已完成则附确定性结果。
  - 资源：无（只读已有产物）。依赖：用户复看；2B.2 可选。冲突：无。
  - 禁止：用 agent 看图或机器 pass 代替用户确认；用户未回复不视为通过。
  - 完成标准：独立脚本复算 D5 证据中的全部 SHA 与文件一致；用户明确确认后 L0 在 §3.1 记 D5。用户要求修复时记录拒绝位置，回流式 mosaic 组，不授 D4。
  - 演示：§3.1 兰亭为 D5，复看队列 0/3。
  - 验收：会话中展示整图与 C1–C6 原生裁片（原 README 绝对路径在编辑器预览中无法显示，另建 `README-preview.md` 与 `view/` 8位浏览副本），用户回复“通过”。独立 `shasum` 复算4份TIFF均为 `29852099…`（task-6 r2 两次、2B.13 与 2B.12 中等层各一次）。R20261118-1 已关闭；§3.1 记 D5。未覆盖：兰亭走 legacy 路径，线程矩阵只在睡觉9张上运行；乱序/并发/取消/OOM 仍归任务22。

- [x] 2B.4 harness 修复：参考配准指标失败不中断原生判定（线B，2026-11-23）
  - 目标：参考配准失败时仍输出 result 行并执行原生验收判定，失败原因如实记录。
  - 做法：`focus_stack_fixture.rs` 的 `write_acceptance_metrics` 调用处，参考配准失败时在 metrics 写 `reference.status="registration_failed"` 与原因，不 panic；其他写入错误仍报错。`tests/focus-stack-regression.mjs` 在 `log.result` 缺失时单独报“缺少 result 行”，只在有 result 行时比较尺寸。不改任何质量判据。
  - 修改：`src-tauri/src/panorama_stitching/acceptance_tests/focus_stack_fixture.rs`、`src-tauri/src/panorama_acceptance_metrics.rs`（参考配准错误类型）、`tests/focus-stack-regression.mjs`。资源：少量 `build`。依赖：2B.1。冲突：无（不碰生产路径）。
  - 测试：Rust 单元测试（不可配准的参考图下 fixture 仍输出 result 行、metrics 记录失败）；Node 测试（用4C真实日志片段喂 `parseLog`，得到“缺少 result 行”而不是尺寸不一致）；快速层；中等层5/5 TIFF 不变。
  - 演示：用 4C 日志重放 runner，失败原因正确。不重跑84张。
  - 验收：提交 `5dc60ce6`。参考配准失败写入 `reference.status="registration_failed"` 与原因，成功时为 `measured`；解码/写入错误仍报错。runner 缺 result 行只报一次，有 result 行才比尺寸；配准失败作为显式失败（floor 比较会跳过 null，不能静默通过）。Rust 新测试与模块4项通过；Node 13/13（新增 4C 形态的 metrics-panic 与 registration-failed 场景）。冻结 `2B4-metrics-reference-r1`：快速层通过，中等层5/5、TIFF不变（`output/acceptance/2B.4/matrix-2b4-r2-medium`；首轮因 `task-2` lane 输出达20GiB上限被 runner 拒绝启动，非代码问题）。

- [x] 2B.5 QG what-if 重放工具（线B，只读离线，2026-11-23）
  - 目标：对已有 Stack_Report 在当前规则和各候选规则下重算判定，量化每个决策条目的影响。
  - 做法：新增 `scripts/stack-lab/qg_whatif.py`，读 criteria 记录、closure/density 报告与 tone 报告，用 Python 复刻 `criterion_verdict`、`overall_verdict`（`quality_gate_runner/criteria.rs`）、`validate_output_closure`（`output_density.rs`）和 `verify_layered_native_acceptance`（`focus_stack_fixture.rs`），并为 C1、C3、C5、C6 加开关；C2、C4、C7 需要新测量，只标记“需重跑”。
  - 修改：`scripts/stack-lab/qg_whatif.py`、`tests/stack-lab/`。资源：无（不编译、不跑素材）。依赖：2B.1。冲突：无。
  - 测试：合成报告单元测试；在 13 套素材最新报告上按当前规则重算的判定必须与记录完全一致，否则先修工具。
  - 演示：`docs/benchmarks/qg-whatif-r1.json`，含“当前规则判定”与“各条目单独开启时的判定”两张表。
  - 验收：提交 `ef0f565a`，`scripts/stack-lab/qg_whatif.py` + `qg_whatif_cases.json`（13套素材20个用例）+ 9项单元测试。当前规则重放与全部记录的判据、QG、density 判定一致。可算条目结果：C1 使马远2/睡觉45/赵佶（0.25）的 density 由 rejected 变 applied，QG 需重跑；C3 使李嵩 QG 变 pass（0.25 下 native 仍因 local_scale 诊断项拒绝），马远2 scale=1 QG 由 fail 变 insufficient_evidence（剩 effective_pixel_count/owner）。C2、C4–C7 标为 needs_rerun 并列出所需证据。见[r1输出](../../../docs/benchmarks/qg-whatif-r1.json)。

- [ ] 2B.6 QG 合同决策清单（线B，纯文档；2026-11-23 草稿已提交，待用户逐条决定）
  - 目标：给用户一份可逐条批准的清单。
  - 做法：新建 `docs/qg-contract-decisions-2026-11.md`。C1–C7 每条写：当前规则（需求编号与代码位置）、各素材实测数据、候选选项及取舍（正确性、可逆性、对“输出不劣于原图”的影响、画布和 RSS 增长）、what-if 预测哪些素材判定会变、风险、推荐项，并留“用户决定”栏。C1 须写明：即使闭环按基础世界像素计算，QG 的 `boundary_stroke_alignment` 仍按输出像素独立检查可见错位。
  - 资源：无。依赖：2B.5；吸收 2B.7–2B.9 的结论。冲突：无。
  - 完成标准：每个数字都附 benchmark 或 what-if 输出路径；用户逐条填写批准 / 拒绝 / 暂缓，只有批准条目进入 2B.10。
  - 草稿：[决策清单](../../../docs/qg-contract-decisions-2026-11.md)。推荐 C1 批准、C3 拒绝、C5 有条件批准（先做同二进制A/B）、C6 选a；C2、C4、C7 暂缓，等 2B.8/2B.9 数据。
  - 用户决定（2026-11-23）：C1 批准，C3 拒绝，C5 有条件批准，C6 选 a；C2、C4、C7 暂缓。批准项进入 2B.10。

- [x] 2B.7 `effective_pixel_count` 元数据缺失根因（线B，2026-11-23，转 C6）
  - 目标：查清马远2 `effective_pixel_count=insufficient_evidence` 来自哪些来源及原因。`native_coverage.rs` 的规则是任一来源缺 `native_registration` 即整项证据不足；该素材有33个 `fusion_single_frame_degraded`。
  - 做法：test-only 导出缺 `native_registration`/`source_sampling` 的来源及其站类型（单帧降级、组内被拒等）。若这些来源是合法参与者、只是缺元数据（例如单帧站应得到恒等原生配准），补齐元数据，属工程修复；若确无可校准足迹，转 C6。
  - 修改：`quality_gate_runner/native_coverage.rs` 及原生配准元数据生成处。资源：`build`；验证用 0.25 `run`，scale=1 留到 2B.10。依赖：2B.1。冲突：2B.10（同区域）。
  - 测试：合成单元测试（单帧站来源得到有效原生配准，有效像素域按需求11.4计算）；快速层；中等层 TIFF 不变。
  - 演示：马远2 来源清单 JSON，及修复前后 `effective_pixel_count` 判定。
  - 结论（只读，无生产改动）：15个分层报告中，只有含机位内配准失败帧的两次运行（马远2 scale=1 control/stencil5，各5帧）证据不足，其余全部测得并通过。失败帧在 `focus_stack_stitcher.rs` 被跳过、没有 `source_sampling`，但仍作为零像素图例成员进入 QG 来源列表，`native_coverage::measure` 因此整项判证据不足。这符合需求11.4“缺失采样元数据时记录证据不足”的字面规定，不是工程缺陷，转决策 C6。见[根因摘要](../../../docs/benchmarks/2B7-effective-pixel-root-cause-r1.json)。

- [ ] 2B.8 残差形变雅可比合同审计与修复（线B，站点求解组；2026-11-23 已派发给另一 agent，详细 brief 见 [2B.8 brief](../../../.agents/tasks/2B.8-residual-jacobian-brief-2026-11-23.md)，基于 `bcddb6a6`）
  - 目标：让 `ResidualWarp` 局部雅可比满足需求8.3/8.4/8.9推出的界限，并为 C7 准备可审计的 residual-aware 密度规划器。
  - 做法：
    1. 属性测试：合规网格位移下 `forward_world_for_station` 的奇异值落在由需求8.3/8.4/8.9推导的范围内（确切界限及推导写入测试注释）。
    2. 用任务16已导出的 residual-density 诊断，定位马远2合成尺度 <0.75 的点（最坏 station8/source18 [8097,5409]），判断原因：区域边界拼接、衰减带、外推还是多区域叠加。
    3. 修复违规。
    4. residual-aware 密度规划器先放在 test-only 开关后；是否进生产由 C7 决定。
  - 修改：`panorama_utils/stack_pipeline/residual_warp.rs` 与 `residual_warp/`、`panorama_stitching/output_density.rs`（test-only 部分）。资源：`build`。依赖：2B.1。冲突：任务13–16、2B.10（站点求解组内串行）。
  - 测试：属性与回归测试；快速层；中等层中阆苑10/文苑10 TIFF 若变须逐项说明，否则视为修复失败。
  - 演示：马远2 重新导出诊断，合成尺度最小值回到合同范围；写出 `docs/benchmarks/residual-jacobian-contract-r1.json`。
  - 进度（2026-11-26，L0 冻结 `2B8-residual-jacobian-l0-r1` 验证，提交 `21192a38` 已快进 v1）：修复选 C（同 station 重叠区域按边缘权重归一化加权，单区域保持旧位模式）。定向测试 20/20，快速层、中等层通过，TIFF 不变。见[摘要](../../../docs/benchmarks/residual-jacobian-contract-r1.json)。
    - 马远2 scale=1 诊断与任务16逐样本完全相同（1,788,082 个，0 变化），TIFF 仍为 `60f58640…`：马远2 共 17 个区域，每个 station 只有一个，没有重叠，所以修复走的是不变的单区域路径。
    - 全部样本 min 0.01725；剔除 station x≥7500 后 min 0.7999895883496015，<0.75 为 0 个；3460 个低尺度样本全部在 x≥7500。
    - 结论：重叠区域跳变是真实缺陷，已修复；但它不是马远2低尺度的原因，演示标准未达成，本项不勾选。剩余嫌疑为 `focus_layers.rs` 的源图右缘映射（与 2B.9 阆苑折叠探针一致），需新开一项。

- [ ] 2B.14 源图右缘映射折叠修复（线B，L0 自做；2026-11-26 用户批准新开，另一 agent 停止参与 2B.8/2B.14）
  - 目标：消除 `FocusSourceSampling::mapping`（`stitching/focus_layers.rs`）在源图右缘的 x 方向折叠，使马远2 station x≥7500 的低合成尺度和阆苑 82 个折叠探针消失。
  - 已定位机制（离线复现，阆苑 source 11 单行扫描）：右缘竖带内 source = (1−w)·G + w·L，L 比 G 偏左约 74px；G 一越出源图宽度就在混合前被滤掉，落入 `(None, Some(local)) => local` 硬切换，源 x 回跳 w·(G−L)≈41px（8225.3→8184.3），即折叠。之前的审计只查了局部候选是否丢失，没有查全局候选。
  - 做法：先离线确认马远2低尺度样本与回归素材是否同一机制；再把支持域检查移到混合之后（混合用未滤的 G，最终点再做 `source_is_supported`），G 无投影解时仍回退到 L；单元测试覆盖右缘行单调（`d_dx_x > 0`）、单区域/无局部带逐位不变。
  - 修改：`stitching/focus_layers.rs` `mapping` 及其测试。资源：`build` + `run`/`exclusive`。冲突：渲染与 QG 共用该映射，输出会变。
  - 测试：定向测试；快速层；中等层 TIFF 若变逐项说明（预测哪些素材有右缘竖带）；马远2 scale=1 residual-density 诊断 min ≥0.75、阆苑 scale=1 无折叠探针。
  - 禁止：放宽阈值；为过 QG 调权重；中等层 TIFF 变化未经说明即合入。
  - 结果 r1（2026-11-27，冻结 `2B14-right-edge-r1`，提交 `56ac0779`，**未合入**）：修复1（先混合、最后检查支持域）定向测试 35/35，快速层、中等层通过且 5 个 TIFF 全不变。马远2 scale=1：<0.75 样本 3460→3996，min 0.01725→0.036，仍全部在 x≥7500；输出尺寸 13299×11019→13255×10974（同一映射用于原生配准，站点求解随之移动）；QG 仍 fail（边界 1 样本 2.0px，owner 200 处不可测）。见[摘要](../../../docs/benchmarks/2B14-right-edge-mapping-r1.json)。
    - 主因是第二机制：所有低尺度来源都有右缘竖带，带内局部与全局样本相差 70–361px，而混合斜坡半宽只有约 170px；带内 x 尺度约为 1−|L−G|/半宽，偏差超过半宽的 1/4 即 <0.75。最大偏差在带的上下角（带单应外推处）。修复1把原来的折叠变成了带内压缩，所以样本数反而增加。
    - 用户决定（2026-11-27）：b（修复1不单独合入）、i（限制带内偏差为混合半宽的 1/4）。
  - 结果 r2（2026-11-29，冻结 `2B14-right-edge-r2`，提交 `bd74d46a`，**未合入**）：定向测试 36/36，快速层、中等层通过且 5 个 TIFF 全不变。马远2 scale=1：<0.75 样本 3460→943，<0.5 由 793→3，p01 0.8602，中位 1.054，min 0.048（孤立点）；剩余 940 个在 source 34/35，值 0.68–0.75，离线看聚焦映射已不低于 0.75，来源转为原生细化或残差合成。QG 由 fail 变 insufficient_evidence（边界 0 个可测样本，owner 186 处不可测，tone 0.861）。目视：画布左缘装裱绢面的块状棋盘纹明显减轻，左下只是整体平移约 30px，无新接缝。运行因机器睡眠 281 次耗时约 49 小时。见[摘要](../../../docs/benchmarks/2B14-right-edge-mapping-r1.json)。
  - 合入（2026-11-29，用户批准）：两次提交 rebase 到 v1 后为 `d901af24`、`a9eb7289`，已快进推送。中间 v1 有其他人的 `src-tauri` 改动，所以用合入后的提交重新冻结 `v1-a9eb7289-r1`，重跑快速/中等层，再做睡觉45、赵佶 scale=1（2B.11）。
  - 暂缓（用户决定）：马远2 剩余 940 个低尺度样本（source 34/35，原生细化或残差合成）与 owner 证据不足一起放到之后处理；本项因此暂不勾选。

- [x] 2B.15 C7 residual-aware 密度规划进生产（线B，L0；2026-11-30 用户批准选项 B）
  - 目标：残差非恒等的素材也按局部尺度放大输出网格，解除睡觉45、赵佶 scale=1 的 local-scale 阻断。
  - 做法（分支 `lane/2B.15/c7-residual-density`）：需求 8.8 增加 (a)–(c) 修订；`plan_output_density_with_residual` 在残差恒等时调用原规划器（逐位不变），非恒等时在原生雅可比与残差正向映射的合成上取尺度；无效雅可比与合成尺度 <0.5 的孤立点合计 ≤0.01% 时排除并逐个记入 `output_density.excluded_probes`，超过则旁路；应用因子后用 `scale_run_model_regions` 把相机残差区域共轭缩放到放大后的输出坐标（line layers 在密度之后拟合，不缩放）。
  - 测试：恒等残差与原规划器结果相同；限额内排除并按其余最小值定因子；超限旁路；缩放后的区域在放大坐标下与原映射一致、逆映射往返 <0.02px。快速层；中等层（5 套均为恒等残差）TIFF 必须不变。
  - 验证：睡觉45、赵佶 scale=1（exclusive，后台优先级）。预计因子约 1.54/1.46，像素约 2.4/2.1 倍。达 D3 者按 2B.11 流程重跑比 SHA、做复看包。
  - 禁止：调整 0.5/0.01% 以迁就某套素材；中等层 TIFF 变化未经说明即合入。
  - 结果 r1（2026-12-01，冻结 `2B15-c7-residual-density-r1`，提交 `9051bd11`，分支已推送，**未合入**）：定向测试 27/27；中等层 5/5，TIFF 全不变；快速层只因主目录他人未提交的 `downscale.rs` 格式失败（matrix 对主目录而非候选 worktree 跑 `cargo fmt`），其余 6 项通过。见[摘要](../../../docs/benchmarks/2B15-c7-residual-density-r1.json)。
    - 睡觉45 scale=1：density applied，factor 1.539（与预测一致），画布 18645×15824，排除 16 个孤立点；闭环世界原生 2.66px；**QG 全部通过**（local-scale 8 个 ROI 1.39–1.64）；峰值 RSS 8.26GiB。原生仍 rejected，**唯一原因是 tone**：10↔13 号机位一条接缝 max 2.818 ΔE00/10 处（阈值 1.5）。这属于 C4（硬拒 A / 降级交 D4 目视 C）。
    - 赵佶 scale=1：**原生验收通过（quality_accepted）**，D3 机器条件满足（同二进制复跑待做）。factor 1.456，画布 19892×14575，排除 46 个孤立点；QG 全部通过（local-scale 1.27–1.47）；闭环世界原生 2.03px；tone applied max 0.45；峰值 RSS 8.74GiB。耗时 1480 分钟，但该运行被后台 QoS 限在能效核上（`taskpolicy -b` 启动的进程无法撤销），不代表 C7 的真实耗时。复看包 R20261202-1。**用户通过 D4（2026-12-02）**，原话：“整图和裁片能接受，上方装裱边线的台阶和缺口实在不好做，也能接受”。D5 待同一冻结二进制复跑比对 SHA。
  - 合入（2026-12-04，用户批准）：2B.15/2B.16/2B.18 三个提交 rebase 到 v1 后为 `bbe00fa7`、`c5170fe0`、`252feff3`，已快进推送；期间 v1 无他人生产代码改动，`src-tauri/src`、`scripts/stack-lab`、`tests` 与冻结的 `2B18-rejected-relation-check-r1`（`ea6a5df1`）逐字节相同，验证结果直接适用。

- [x] 2B.16 C4 降级 tone 交 D4 目视（线B，L0；2026-12-01 用户批准选项 C）
  - 做法（分支 `lane/2B.16/c4-tone-degraded`，基于 2B.15）：需求 9.11 增加原生验收修订；`verify_layered_native_acceptance` 对“降级且最大值有限”的 tone 不再报错，改为输出 `NATIVE_TONE_REVIEW_REQUIRED`；恒等/未运行/非有限仍拒绝；`run.py` 对此类结果记 `acceptance_state=tone_review_required`；`qg_whatif.py` 同步。阈值 1.5 不变。
  - 测试：fixture 单元测试（降级→通过待复看，NaN/恒等/未运行/applied 超阈值→拒绝）；`test_runs.py` 新增 tone_degraded 用例（24 项通过）；`test_qg_whatif.py`（10 项通过）。
  - 验证：只改验收判据，不改生产输出。排在 2B.15 赵佶之后：冻结、快速/中等层，再用新二进制跑一次睡觉45 scale=1，TIFF 应与 2B.15 的 `2b1ac2fd…` 相同（同一生产代码两次一致），判定应为 `tone_review_required`。之后做 D4 复看包（整图 + ≥6 张 1:1 裁片，含 10↔13 边界）。
  - 说明：`run.py` 使用主目录的版本；在 2B.16 合入前，主目录 `run.py` 仍把此类结果记为 `accepted`，判读以 tone 状态为准。
  - D4 结果（2026-12-01，R20261201-1）：用户未通过。用户原话：“左下装裱纸面上那条 tone 台阶，你要是也指红框处不能接受，你要是不影响画面，那可以接受”。红框处 1:1 复查：10↔13 边界在输出 y≈12950 横穿画心左缘，绢边左右错位约 7 输出px（≈4.5 原生px），画心内同一高度也有 tone 台阶，所以影响画面。QG 的 `boundary_stroke_alignment` 在该运行为 not_applicable（0 个可测样本），没有测到这处错位。已取消 2B.16 的睡觉45复跑（保留测试、冻结、快速/中等层）。转 2B.17。
  - 合入（2026-12-04，用户批准）：2B.15/2B.16/2B.18 三个提交 rebase 到 v1 后为 `bbe00fa7`、`c5170fe0`、`252feff3`，已快进推送；期间 v1 无他人生产代码改动，`src-tauri/src`、`scripts/stack-lab`、`tests` 与冻结的 `2B18-rejected-relation-check-r1`（`ea6a5df1`）逐字节相同，验证结果直接适用。

- [ ] 2B.17 睡觉45 10↔13 边界进入画心的错位与色调（线B，L0；待用户确认后开始）
  - 现象：见 2B.16 D4 结果。三次运行（2B.10/2B.11/2B.15）tone 超限都只在 10↔13 这条边界。
  - 待查：为什么 owner 边界横穿绢边；4.5 原生px 的局部错位来自机位关系、残差场还是右缘带（该处是 station 13 的哪一侧）；QG 边界判据为何 0 样本。先只读诊断，修法另请用户批准。
  - 只读诊断 r1（2026-12-01，[摘要](../../../docs/benchmarks/2B17-sleeping45-seam-10-13-diagnosis-r1.json)）：
    - 10↔13 关系测到了（79 内点，残差中位 1.30px），但因尺度比约 1.16 超出 0.95–1.05 被拒，有界原生尺度通道也没放行（报告未记哪一项不过）；所以闭环里没有 10–13 直接约束，2.66px 的闭环指标覆盖不到这条接缝。本次共有 18 对已拟合关系因尺度被拒。
    - 10 号站的残差场（本次最大，p95 5.95px、最大位移 4.92px）下边界在世界 y=8576，衰减带 8448–8576；tone 超限带是 y 8483–8649，正好落在衰减带上：10 号的最多约 4.9px 修正恰在与 13 相接处衰减到 0。
    - QG 边界判据 1732 个候选全被判为低对比度，0 可测；报告只存 32 个样例，看不出绢边交叉处是否在候选里。
    - 假设（未验证）：错位来自“没有 10–13 直接约束”加“10 号残差场在接缝上衰减”。下一步需 test-only 导出（见摘要），可在 factor 1 下跑（约 2 小时）。
  - test-only 导出 r2（2026-12-02，冻结 `2B17-seam-diagnostics-r1`，[摘要](../../../docs/benchmarks/2B17-sleeping45-seam-10-13-diagnosis-r2.json)）：
    - 最终位姿下 10–13 对应点在整个重叠区相差中位 7.6px（p95 9.4px），不只在绢边；去掉残差场为 7.0px。残差衰减不是主因，r1 假设 (b) 否定。
    - 10 号站只被 3、6、7、8、9 定位；它与 2、12、13 的被拒关系都和这个位置不符（2/10 12.4px、10/12 6.9px、10/13 7.6px）。
    - 10/13 未过有界尺度通道，是因为四个象限中两个只有 5、4 个对应点，且中位误差 121、135px（明显错配）；另两象限约 1px；另有 refit 尺度差 0.029 超 0.01。
    - QG 边界候选导出在 5 万条上限处截断（世界 y≤3014），没到接缝，此问题仍未回答。
    - 待用户决定修法（会改需求 6 的关系接纳合同）。
    - **更正（2026-12-03）**：r2 把 121/135px 说成“错配”是错的。79 个对应点在 10/13 自己的模型下全部 ≤3.45px（中位 1.30）。有界尺度检查的留出法把点数 ≤6 的象限整个放进留出集，refit 只用一个象限的 33 个点拟合，在另外两个象限外推出 121/135px 的误差。因此用户选的 A（先剔除错配点）没有可剔除的点，不会改变 10/13 的判定；已停在实现前，重新请用户决定。

- [x] 2B.18 被拒可靠关系的位姿核查（需求 6.12，线B，L0；2026-12-03 用户批准 2B.17 方案 B）
  - 做法（分支 `lane/2B.18/rejected-relation-check`，基于 2B.16，提交 `ea6a5df1`，已推送，**未合入**）：求解后对被拒但内点 ≥24、误差中位 ≤3px、空间支持 ≥20% 的 Virtual_Tile 关系，计算其对应点在最终位姿与残差场下的落点距离；中位 >3px 记入 `station_relations.rejected_pose_disagreements` 并记降级 `station_relation_rejected_pose_disagreement`；不改位姿、owner 或像素。`run.py` 对此类原生验收通过的结果记 `pose_review_required`。需求 6.12、design 降级表同步。
  - 验证（冻结 `2B18-rejected-relation-check-r1`）：Rust 57/57，`test_runs.py` 25/25；中等层 5/5，TIFF 全不变，5 套都没有新记录；快速层仅因主目录他人未提交的 `downscale.rs` 格式失败。睡觉45 scale=1：TIFF 与 2B.15 相同（`2b1ac2fd…`），查出 2/10（中位 12.43px）、10/12（6.91px）、10/13（7.57px），三者都因尺度契约被拒；峰值 RSS 7.93GiB。
  - 2B.17 方案 C 结论：10 号站只被上半部邻站约束，y 向比例误差约 0.5–0.9%，下缘累积约 7px；要修好需要接纳 10/12、10/13，即改有界尺度检查的留出法（A2）或象限点数规则，待用户决定。
  - 合入（2026-12-04，用户批准）：2B.15/2B.16/2B.18 三个提交 rebase 到 v1 后为 `bbe00fa7`、`c5170fe0`、`252feff3`，已快进推送；期间 v1 无他人生产代码改动，`src-tauri/src`、`scripts/stack-lab`、`tests` 与冻结的 `2B18-rejected-relation-check-r1`（`ea6a5df1`）逐字节相同，验证结果直接适用。

- [x] 2B.20 有界尺度检查按中位数划分四区域（需求 6.11 修订，线B，L0；2026-12-04 用户批准；2026-12-06 用户批准合入，v1 `e62d54ba`）
  - 合入影响：赵佶 v1 成片变为 `2800c489…`，原 D5（`bbad663a…`）不覆盖 v1；需重新 D4 复看（复看队列已满 3/3，待空位）并同二进制复跑（`zhaoji-s1-mq-r2` 已排队）。
  - 目的：让睡觉45 的 10/12、10/13 进入求解，补上 10 号站下侧约束，消除 10↔13 约 7px 错位。
  - 做法（分支 `lane/2B.20/median-quadrants`）：`overlap_stratified_holdout` 与留出误差统计改用对应点 x、y 中位数切分四区域（原为包围盒中心）；“各≥6、中位误差≤3px、refit 尺度差≤1%”等阈值不变。新增单元测试：79 个点 64/5/6/4 聚集时四区域都 ≥6、误差为 0、通过。
  - 验证：快速/中等层（中等层 TIFF 若变须逐项说明，即有关系被新接纳）；睡觉45 scale=1（看 10/12、10/13 是否接纳、6.12 是否不再报警、接缝是否消失，再做 D4 复看包）；赵佶 scale=1（已有 D5 不应受影响，TIFF 若变须说明）。排在 2B.19 第二次二分之后。
  - 风险：区域不再保证铺满重叠区，点集中的关系也可能通过；由现有“留出空间覆盖≥20%”与 6.12 位姿核查兜底。
  - 结果 r1（2026-12-05，冻结 `2B20-median-quadrants-r1`，提交 `bb75fbf2`，分支已推送，**未合入**）：测试 31/31；中等层 5/5，TIFF 全不变。
    - 睡觉45 scale=1：接受关系 58→67，新接纳 (0,10)、(1,9)、(2,7)、(2,10)、(4,8)、(5,8)、(5,9)、(10,12)、(10,13)；6.12 不再报警；tone 由 degraded 2.818/10处变为 applied 0.321/0处；QG 全部通过；闭环 converged，但 p95 2.978px，离 3px 上限很近。TIFF `23cf88d4…`。红框处 1:1 复查：绢边不再错位，纸面横向台阶消失。待 D4。
    - 赵佶 scale=1：新接纳 (1,11) 一条，TIFF 由 `bbad663a…` 变为 `2800c489…`，QG 通过、tone 0.165。若合入，赵佶 v1 输出改变，需重新复看并复跑。

- [ ] 2B.19 文苑126 scale=1 闭环回退定位（线B，L0；只读 + 二分运行）
  - 现象：2026-12-03 用 `2B16-c4-tone-review-r1` 跑文苑126 scale=1，闭环 unreliable（`closure_unreliable_pair_p95`，18↔21 p95 6.73px），balanced retry 未被接受；任务14 的 `01eaf132` 同输入闭环 converged（max direct p95 1.83px），当时唯一阻断是 tone。
  - 已知差异：接受的关系 43→42；只在任务14 接受的 (2,6)、(4,12)、(5,25)、(23,39)、(32,35)，只在新版接受的 (3,25)、(5,32)、(7,12)、(18,34)。这些在新版被拒的关系多数是闭环 p95 剪除，不是单关系门槛。
  - 嫌疑：`01eaf132` 之后改变求解输入的提交，首先是 2B.14（`focus_layers.rs` 映射同时用于原生配准；马远2 的站点求解随之移动）。另有 2B.8（重叠残差区域）、2B.13（owner 规则回退）、他人对 v1 的提交。
  - 做法：用已冻结的 `v1-a9eb7289-r1`（含 2B.14，不含 C7）与 `2B8-residual-jacobian-l0-r1`（不含 2B.14）各跑一次文苑 scale=1，判定回退落在哪一段；排在 2B.18 验证之后、夜间全速时段。
  - 二分 r1（2026-12-04）：`2B8-residual-jacobian-l0-r1`（`e4567e1c`）闭环 converged、p95 1.833、接受 43 条，与任务14 相同（原生拒绝仅因 tone 5.448/52处）；`v1-a9eb7289-r1` 闭环 unreliable、p95 6.726、接受 42 条，TIFF 与 2B.16 相同（`314879fa…`）。回退在 `e4567e1c`..`a9eb7289` 之间，这一段包含 2B.14 的两个提交和他人推到 v1 的生产改动（BR.5/BR.6 接缝、CL.2/CL.3 色彩等）。已排 `2B14-right-edge-r2`（`bd74d46a`，2B.14 未 rebase、不含他人改动）再跑一次，以区分两者。
  - 二分 r2（2026-12-04）：`2B14-right-edge-r2` 闭环同样 unreliable，TIFF 与 `a9eb7289` 相同（`314879fa…`）。**回退由 2B.14 引起**，与他人改动无关。2B.20（中位数分区）下文苑闭环重新 converged（p95 1.43px），见 2B.21。

- [ ] 2B.21 周末 scale=1 普查（`2B20-median-quadrants-r1`，2026-12-05/06）
  - quality_accepted：**李嵩**（factor 1.717，闭环 1.55px，tone 0.09，RSS 11.8GiB，258min）、**夏圭**（factor 1.406，闭环 1.93px，tone 0.32，RSS 10.4GiB，234min）。两者为新的 D3 候选，待复跑比 SHA 与 D4。
  - 马远2：只差 owner（insufficient_evidence），boundary 已通过；tone 1.07；6.12 报 (6,17) 21px。
  - 文苑126：闭环 converged 1.43px，但 tone degraded 17.9/59处、noise_sigma fail；6.12 报出约 300 对，多数相差 10–130px，可能是重复纹理上的错配关系也满足“可靠”条件，6.12 在该素材上的报警需要另查。
  - 阆苑84：闭环 unreliable 3.53px、local-scale fail、参考图配准失败；6.12 报 11 对。
  - 赤壁、李东：harness 报“无已验证 TIFF / 尺寸不符”，34/27 分钟结束；原因是 runner 取了第一条 Stack_Report（被拒的 layered 尝试），见 2B.24，待用含 2B.24 的 v1 重跑。枫鹰：只用到 90/104 个输入，owner fail。
- [x] 2B.22 修复 v1 正式构建（2026-12-06，`8e846d9a`）：C7 合入后 `output_density.rs` 引用了只在测试下存在的 `super::residual_warp`，非测试构建编译失败（快速层 `cargo check` 发现；此前各分支的快速层对主目录跑 `cargo check`，没覆盖到分支代码）。改为完整路径；另把 6.12 测试里的常量断言改为 `const` 断言以过 clippy。release `cargo check` 通过。`cargo clippy --all-targets -D warnings` 仍有 3 处既有报错（`panorama_station_solver.rs:155`、`focus_stack_order.rs:305`、`source_visual_capture.rs:491`，10–11 月他人代码，rust 1.97 新 lint），未改。
- [ ] 2B.23 睡觉45（2B.20）、李嵩、夏圭 D4 复看包与同二进制复跑（2026-12-06）
  - 复看包：R20261206-1/2/3，见[复看队列](../../../docs/artwork-lanes/review-queue.md)；各包含整图、8–9 张 1:1 裁片、README 与 SHA256SUMS。李嵩上方装裱、夏圭左缘玻璃有马赛克状方块（画心外），已加 1:3 上下文裁片 09 供用户判断。
  - 复跑：`2B20-median-quadrants-r1` 依次跑睡觉45、李嵩、夏圭、赵佶 scale=1（`/tmp/2b23-repeats.sh`），TIFF 与 r1 一致且用户通过 D4 才记 D5。
    - 睡觉45 r2（2026-12-06 12:50）：TIFF `23cf88d4…` 与 r1 一致，RSS 11.3 GiB。
    - 李嵩、夏圭 r2 被 run.py 以“lane 2B.21 输出满 20 GiB”拒绝，改到 lane 2B.23 重排（`/tmp/2b26-queue.sh`，排在 2B.26 文苑之后）。
  - D4：用户 2026-12-06 回复“这三套可以”，R20261206-1/2/3 全部通过（含画心外装裱/玻璃方块）。
  - D5：睡觉45 已记（2026-12-07，独立 shasum 复算 r1/r2 均为 `23cf88d4…`，[收口](../../../docs/benchmarks/sleeping45-d5-closure-r1.json)）；李嵩已记（`lisong-s1-mq-r2` TIFF `d6ea9761…` 与 r1 一致，[收口](../../../docs/benchmarks/lisong-d5-closure-r1.json)）；夏圭 2B.20 r2 已取消，改由 v1 运行 `xiagui-s1-v1-r1` 与 r1 `32d5bc12…` 比对。
- [x] 2B.26 取消 6.11 网格尺度窗口 `[0.8,1.25]`（2026-12-06 用户选 2B.25 方案 a；分支 `lane/2B.26/cross-magnification`；2026-12-07 用户批准合入，v1 `728a483c`）
  - 做法：`bounded_native_scale_is_accepted` 只要求网格尺度为有限正值；max/min、各向异性、留出、四区域、refit、正 Jacobian 及 6.4–6.10 其他判据（含边缘强度比）不变。需求 6.11 与 `docs/focus-stack-variable-magnification.md` 同步修订。新增单元测试：0.5/0.79/1.26/1.6 倍证据良好的关系通过。
  - 离线预估（按现有 Stack_Report 重算该条件，选中假设可能变化，仅供参考）：文苑 +120 条（另有边缘强度不符的仍被拒）；马远2 +18；阆苑 +4；睡觉45 +3（(7,12) 1.247、(6,13) 1.262、(7,14) 0.768），TIFF 预计会变；赵佶、李嵩、夏圭、中等层 5 个用例均 0 条。
  - 验证（`/tmp/2b26-queue.sh`）：单元测试 → 冻结 `2B26-cross-magnification-r1` → 快速/中等层 → 文苑 scale=1 → 睡觉45 scale=1（看 TIFF 变化）。合入须用户批准；若合入，睡觉45 的 D4（2B.20 TIFF）不覆盖 v1。
  - 结果 r1（2026-12-06，提交 `b3b1f62a`，冻结 SHA `7f508907…`，**未合入**）：单元测试 61/61；中等层 5/5，TIFF 全不变；快速层只有主目录 `cargo fmt --check` 失败（他人未提交改动，分支 fmt 通过）。
    - 文苑126 scale=1：rejected → **quality_accepted，acceptance `pose_review_required`**。QG 全部通过（noise_sigma 由 fail 转 pass）；闭环 converged，p95 2.95px（门限 3px）；tone degraded 5.06/51 处（原 17.9/59），集中在 34–39 号站；6.12 报 189 条（原 308）。TIFF `41259858…`，24234×13320，RSS 14.5 GiB，331 min。
    - 接受关系仍是 44 条：新进 16 条跨倍率关系（0.72–1.49 倍，误差 0.9–1.7px），同时 16 条旧关系被闭环剪掉；`closure_unreliable_pair_p95` 237→348。图仍近乎一棵树，剩余 6.12 中 130 条只因边缘强度不符被拒。
  - 同期复跑：赵佶 `zhaoji-s1-mq-r2` TIFF `2800c489…` 与 2B.20 r1 一致。
  - 文苑 D4 复看包 R20261207-1（2026-12-07，[README](../../../output/acceptance/2B.26/wenyuan-wenyuan-s1-cm-r1/review-d4/README.md)）：整图、底部带 1:4、34–39 号站 tone 超限 1:1、位姿分歧集中区 1:3。51 处 tone 超限全部在画心下方展柜（y 12032–13056）。Stack_Report 不记录 6.12 分歧的输出位置，06/07 为估计范围。**用户通过 D4（2026-12-07）**，原话：“看起来还行，都接受”。
  - 赵佶 2B.20 成片复看包 R20261207-2（2026-12-07）：用户回复“可以，通过”（D4）；`zhaoji-s1-mq-r1/r2` 独立 shasum 均为 `2800c489…`，记 D5（[收口 r2](../../../docs/benchmarks/zhaoji-d5-closure-r2.json)）。
  - 文苑 D5（2026-12-07）：`wenyuan-s1-cm-r2`（lane 2B.27）TIFF `41259858…` 与 r1 一致，独立 shasum 复算，[收口](../../../docs/benchmarks/wenyuan-d5-closure-r1.json)。
  - D5 跨版本规则（用户 2026-12-07 批准）后，队列删去赵佶、李嵩、夏圭的 v1 第二次运行；睡觉45 预计成片会变，保留 cm-r1/cm-r2。
  - 2026-12-07 用户在 v1 提交 `9bc211d5`、`918380a7`（CI 与 Rust 1.96 lint）：堆栈相关改动只有 `panorama_station_solver.rs` 与 `focus_stack_order.rs` 的布尔表达式等价改写、`patch_refine.rs` 类型标注、`source_visual_capture.rs` 的 `is_none_or` 改写，逐条核对逻辑等价，并把 `tests/focus-stack-quality-contract.mjs` 更新为 2B.26 的新合同（L0 合入 2B.26 时漏改）。v1 `src-tauri` 树不再与 `b3b1f62a` 相同，但行为等价，`2B26-cross-magnification-r1` 仍作为当前堆栈代码的冻结版本。
  - 2026-12-07 17:08 队列改从 `.worktrees/focus-stack` 运行（`/tmp/2b28-queue.sh`，计划文件不变，输出仍在主目录 `output/acceptance`）；加入马远2、阆苑 v1 诊断运行（lane 2B.30）。
  - 2026-12-08 v1 运行结果：赵佶 `zhaoji-s1-v1-r1` TIFF `2800c489…` 与 2B.20 一致；睡觉45 `sleeping-s1-cm-r1` TIFF `a0993728…`（与 2B.20 的 `23cf88d4…` 不同）：quality_accepted / pose_review_required，接受关系 67→68，6.12 两条（1↔10、3↔12，3–4px），闭环 p95 1.53→1.70px。L0 看 1:1 裁片：画心左缘 10↔13 仍连续，但树叶（裁片 04）和右侧题签（07）比 2B.20 明显发软，绢纹看不清；原因未查，暂不提交 D4。
  - 2B.33 只读排查（2026-12-08，[记录](../../../docs/benchmarks/2B33-sleeping45-v1-softness-r1.md)）：站内焦点融合两版完全相同；变化来自站间关系，新进 (6,13)、(7,12)、(7,14)，丢掉 (0,9)（非线性闭环 p95 3.34px）和 (4,8)（polished 支持 0.37→0.17），接缝计划 67→68。256px 网格上 21/195 格变软（最软 0.57，在 y≈3000–4400、x≈3000–8000），9 格变清楚。推测丢失接缝计划后归属落到单帧站（站 4 只用 1/4 帧），待用站归属图核实。
  - 2B.33 站归属图（2026-12-09，lane 2B.33，两次成片分别仍为 `23cf88d4…`、`a0993728…`）：**推测不成立**。195 个格子中 187 个两版归属站相同，21 个变软格子全部同站（最软的一片属 focus-group-4，即站 3 的 DSC_6461/6462，两帧都参与）；该站的站内融合日志两版逐行相同。所以变软发生在站内瓦片之后、写入成片的那一步（站位场映射/重采样/接缝局部变换），不是换了站或少了帧。v1 的站间非线性验证残差也更大（中位数的中位 0.40→0.48px，0↔1 对 0.23→0.87px）。下一步读这段渲染代码定位哪一步造成模糊。
  - 2B.33 r3（2026-12-10，用户同意）：代码读到最终采样（`tile_ownership_stitcher.rs` → `FocusTileSources::sample_with_geometry`：输出像素经站位与残差场映射到站内图块，再按站内归属取该帧原图插值，不重采样融合图）。剩余两种可能：映射几何（局部尺度/亚像素位置）在 v1 改变，或部分点走了 `used_fallback` 取了别的帧。已排两次逐点追踪（`RAW_EDITOR_NATIVE_POINT_TRACE_*`，82 点：软区 32、变清楚 18、对照 32，输入 `output/acceptance/2B.33/point-trace-input.json`），2B.20 与 v1 各一次，排在 2B.34 验证之后。
  - 2B.33 r3 结论（2026-12-11，[记录](../../../docs/benchmarks/2B33-sleeping45-v1-softness-r1.md)）：更正 r2。归属图是在“站间归属复审”前写的；逐点追踪显示复审后软区 32 点中 30 点换了站（上方由站 0 改为站 7、右上由站 1 改为站 6、左下由站 11 改为站 13）。复审 `compositor::refine_station_ownership` 的能量只有接缝代价（色差、细节不一致、无关系站对 10000 惩罚），没有清晰度项，关系图一变就整片换站。修复方向 A/B/C 待用户决定。
  - 李东 `lidong-s1-v1-r2` TIFF `38548e77…` 与 r1 一致（2026-12-11，独立 shasum）；复看包 R20261211-1 已登记。远山一带偏软、画心上缘有清晰窄带，疑似同一复审问题。
  - 2B.34 结果（2026-12-11，冻结 `2B34-content-seed-r1`，`49ba4ede`）：clippy 与 192 项测试通过，快速层通过；中等层 5 例全部不同：睡觉9张冷/热与文苑10张仍 quality_accepted 但成片变（睡觉9张 15897×6720→15853×6703）；**兰亭（D5）被拒**（owner_sharpness_coverage insufficient_evidence），**阆苑10张被拒**（闭环 unreliable，harness 退出 101）。只换了 RANSAC 种子，说明这两例能否通过取决于抽样运气。2B.35 队列暂停，等用户决定。
  - 用户选 c（2026-12-12）：撤回 2B.34（`67c9791b`、`94061e86`、`377535a9` 依次 revert `9b0ee62e`、`fbbb57e4`、`ffdfebab`），种子恢复为含路径的 cache key，需求 14.6 与设计恢复原文；当前 `src-tauri` 相对 `d856f399` 只多 2B.35 的改动。改名导致成片不同记为**已知缺陷**（任务 22 A2b 未通过，暂不修）。2B.35 在原种子上单独验证。
  - [ ] 2B.36 抽样敏感性排查（用户选 c 的 b 部分，只读起步）：同样输入只换 RANSAC 种子，兰亭（owner_sharpness_coverage insufficient_evidence）与阆苑10张（闭环 unreliable）由通过变为被拒。先用 2B.34 中等层输出（`output/acceptance/2B.34/matrix-cs-r1-medium-medium/`）与基线比较关系、闭环与 owner 证据，找出哪一步对抽样敏感，再提方案。
    - 初步线索（2026-12-12）：兰亭在新种子下 owner 证据 15 处 `owner_reverse_lookup_unresolved`，世界坐标 x≈-21715，远在画布外，像是 legacy 路径里某张源的位姿被一次 RANSAC 拟合甩飞；阆苑10张是闭环 unreliable。两例都指向成对几何拟合的抽样结果不稳，下一步核对哪一对关系在两种子间差别最大。
  - 2B.34 改名复测（新种子）：8 线程×2、倒序、改名 4 次成片均为 `5ea8455e…`，证明内容种子能消除改名差异；随 2B.34 一起撤回。
  - 2B.35 结果（2026-12-12，冻结 `2B35-revisit-sharpness-r1`，`2ac188bd`）：clippy 与 142 项定向测试通过，合同通过，快速层通过；中等层 5 例全部 quality_accepted、尺寸不变，只有睡觉9张冷/热、阆苑10张、文苑10张的 TIFF SHA 变（复审归属变化），兰亭（legacy 路径）不变。睡觉45/李东运行第一次被磁盘门槛（<40 GiB）挡下，清理后重排（`/tmp/2b35-runs.sh`）。
  - 2B.35 scale=1 结果（2026-12-12～14）：睡觉45 `9481ee10…`（18623×15840）、李东 `352a7dbd…`（16746×12077）均 quality_accepted、闭环收敛；同冻结复跑 r2 两套 TIFF 与 r1 一致。睡觉45 与 2B.20 的 256px 网格（1px Laplacian RMS）：中位比 1.076，<0.85 由 v1 的 21 格降到 1 格，v1 变软的 21 格全部回到 0.99–1.21。**但李东变差**：复看裁片 03（中部树丛）左上整片换成失焦站，04（山脊）比 v1 更软且颗粒更重，11（上缘）出现矩形的清楚/软块交界；睡觉45 裁片 11 也有矩形分界、07 题签白框线 y≈3187 处新出现小错位。1px 网格在李东山脊报 1.44 倍“更清楚”，与目视相反；按 1/2/4px 三个尺度测裁片，李东 03 为 1.58/1.04/0.76 倍、04 为 1.42/1.08/0.88 倍（细节降、噪声升），睡觉45 裁片 11 为 1.17/1.40/2.17 倍（确实更清楚）。推测：每格只用中心 4 个 1px Laplacian，暗处由噪声主导，偏好噪声大的站而非清楚的站；每格取值不变，换站边界成矩形。**2B.35 现状不能推进**；基线与 D5 重跑暂缓。逐点追踪排在 18:00 后（`/tmp/2b35-trace.sh`：睡觉45 113 点含两个 4×4 邻域；李东先跑定位以求输出原点）。
  - 2B.35 逐点追踪（2026-12-14 夜，`output/acceptance/2B.35/trace-points-{sleeping,lidong-locator}/`，两次成片 SHA 与 r1 相同）：换站全部发生在 `after_seam_revisit` 与 `before_tone_harmonizer` 之间，即归属复审。睡觉45 裁片 11：站 7→10、7→3、3→2，复审格为 16px，所以交界是横竖直线；裁片 07 白框线：原来全属站 3，复审后沿线在站 5、7 之间来回切，造成错位。李东定位 9 点中 7 点换站，其中 6 点换到站 5、6、8（单帧或两帧的组，world→tile 尺度 0.85–0.97），原站尺度 0.64–0.71。**主因定为放大倍率偏差**：清晰度在 1 个世界像素间距上取样，高倍率站接近原生像素、低倍率站是插值后的平滑值，所以前者系统性得分高，与是否对焦无关；李东跨倍率，偏到景深窄的单帧站，于是整片失焦。噪声是次要因素。李东输出原点为世界 (-3064,30)（输出像素 = 世界 − 原点），以后可直接打点。
  - [ ] 2B.37 尺度公平的复审清晰度（2026-12-15 用户选 a 并批准草稿与通过标准）：需求 16.8 与设计改为在 4 世界像素间距上测量（每格 4×4 个 4px 小块，每块 2×2 原生样本平均，内侧 2×2 块的四邻域 Laplacian，再取 3×3 邻格 RMS）；权重 1.0 与噪声底 0.25 不变。新增两项单元测试（0.65/0.97 倍率同内容得分比在 0.85–1.15 且旧 1px 估计比值 >1.15；纯像素噪声得分低于同幅度细节），旧棋盘格测试改为 4px 方格。fmt、clippy、61 项定向测试与 26 项合同通过（2026-12-16）。新增 `scripts/stack-lab/band_sharpness.py`（1/2/4px 三尺度对比复看裁片）。通过标准：李东 03、04 的 4px 细节不低于 v1；睡觉45 裁片 11 保持比 2B.20 清楚；睡觉45 题签白框线不再错位。冻结 `2B37-scale-fair-sharpness-r1`（`51971e6c`，`56c7ffb5…`），快速层通过；中等层与带追踪的李东、睡觉45 scale=1 在 `/tmp/2b37-queue.sh`。
  - 与《书画拼接开发实施方案》（[docs/artwork-lanes/artwork-detail-implementation.md](../../../docs/artwork-lanes/artwork-detail-implementation.md)，2026-12-16 用户新增）的对应（2026-12-16）：方案写于 `dd88d43a`，其中“未提交的 4px 候选”即 2B.37，已提交并冻结。
    - **A1-B**＝2B.37（方案第 4 节 A1 第 1 步的 B）；A＝`2B35-revisit-sharpness-r1`。C（分尺度噪声扣除、局部雅可比共同尺度）等 B 的结果出来再定。
    - **A0**＝新任务 2B.38（见下），方案要求先于 A1，现与 2B.37 验证并行补上。
    - **A2**＝R18 中心优先，单独做消融，排在 A1 之后。**A3**（换源走廊、笔画锁定）排在 A1 之后；睡觉45、李东复审网格实测均为 16px（工作画布 18656×15990×15 站、17513×12379×11 站，都低于 4000 万上限），没有升到 32/64。
    - **B2** 含 2B.36 种子敏感性、枫鹰、祁序；**B1/C1/C2** 暂缓，等 A1–A3 验收。
    - 方案的层 3（李嵩、赵佶、兰亭、马远、夏圭）即四套 D5 重跑加兰亭、马远，等 A1 定稿后排。
    - 独立留出（2026-12-22 用户：暂时没有机会补拍）：素材目录 13 套作品都已跑过或看过，没有符合方案第 7 节的留出作品。按退一步方案执行：候选冻结后用回归集（赵佶、文苑、李嵩、夏圭、兰亭、马远2）盲评，结论标为“无独立留出、仅回归证据”；2B.37 只作实验候选，只进 focus-stack，不改 v1 默认。有新拍摄后再补留出验证。线程规则沿用现行噪声时段（夜间全速），不采用方案示例的单线程设置。
    - 运行受阻（2026-12-22 发现）：2026-12-16 22:20 起磁盘低于 40 GiB，中等层其余用例与李东、睡觉45 均被 `run.py` 拒绝（中等层 `fail` 是磁盘门槛，不是质量结论；睡觉9张冷 attempt-1 实际 quality_accepted，TIFF `3bc99428…`）。2026-12-19 04:26 前后 `output/acceptance/` 下全部大 TIFF、全部冻结可执行文件、`output/cargo-target-stack` 与 `/tmp` 队列脚本被删除（2026-12-22 用户确认为本人删除，原因是空间占用太大；报告、JSON、复看 JPEG 保留）。D5 结论不受影响，记录中的 SHA 仍可用于按原提交重跑核对。
    - 空间规则（2026-12-22 用户同意“用完就删”，选 a：保持 40 GiB 运行门槛，由用户再腾约 20 GiB）：同时最多保留一个大 TIFF；记下 SHA、切复看图、做完对比后删 TIFF，报告、JSON、复看图保留；中等层一次一例，跑完删 TIFF；冻结后删 `output/cargo-target-stack`。旧版对照不再重跑：v1/2B.35 李东、2B.20/2B.35 睡觉45 的复看 JPEG 都在（无损与 JPEG 三尺度结果已核对一致，李东 03 为 1.60/1.04/0.77 对 1.58/1.04/0.76），用 `band_sharpness.py` 对比；21 格回查改用新 TIFF 的 256px 网格对存档的 2B.20 数值。因冻结标签不可复用，重新冻结为 `2B37-scale-fair-sharpness-r2`（源码同 `51971e6c`，可与 r1 的 `56c7ffb5…` 比对构建可复现性）。队列 `output/acceptance/2B.37/queue-r2.sh`：等到夜间且空闲 ≥52 GiB 才开始。
  - 2B.37 r2 结果（2026-12-26 03:02–09:09，`queue-r3.sh`，用户允许全速；04:45 起按用户要求暂停一小时，李东耗时含暂停）：冻结 `2B37-scale-fair-sharpness-r2` 二进制 `dfcd1bcc…` 与 r1 `56c7ffb5…` 不同（同源码，构建不逐字节可复现），但睡觉9张成片与 r1 同为 `3bc99428…`。中等层 5 例全部 quality_accepted、尺寸不变、每例两次一致；睡觉9张 `3bc99428…`、阆苑10张 `526270d1…`、文苑10张 `6f93db9d…` 与基线不同（矩阵记 fail，原因同 2B.35，基线未更新），兰亭 `29852099…` 不变。李东 `6a22a96f…`、睡觉45 `0ee26080…` 均 quality_accepted；TIFF 已按规则删除，SHA 在各自 `tiff.sha256`。
    - 三条通过标准（JPEG 三尺度 1/2/4px，比值为 2B.37/旧版）：李东 03 对 v1 1.27/1.25/1.29、04 为 1.19/1.40/1.82，**通过**（对 2B.35 的 4px 为 1.69、2.07）；睡觉45 裁片 11 对 2B.20 为 1.08/1.51/2.72，**通过**（2B.35 为 1.17/1.40/2.17）；题签白框线目视连续，**通过**（追踪：35 点只有 13 点由站 3 换到站 5，不再在站 5/7 间来回切）。李东 11 上缘矩形清楚/软块消失；睡觉45 裁片 11 的 64 点全部归同一站。
    - 追踪：李东 53 点中 c03 树丛有 3 点、定位点 1 点换到单帧站 11-22（尺度 0.97），其余落在 0.64–0.71 的站；03 裁片目视无失焦块。
    - 睡觉45 256px 网格（1px，对存档的 2B.20 数值）：中位 1.031，<0.85 两格；v1 变软的 21 格 19 格 ≥0.99，(4200,13800) 0.912、(9000,12600) **0.76**（与 v1 的 0.768 相同，2B.35 为 1.065）。该格不在任何复看裁片内，TIFF 已删，未目视；1px 指标受噪声影响，待下次运行时切图核对。
    - 磁盘（2026-12-29）：又降到 10 GiB，后续运行暂停。
  - [ ] 2B.38 无损对照与换源追踪（方案 A0）：新增 `scripts/stack-lab/compare_detail.py`，直接读 16 位未压缩 TIFF 窗口（不经 JPEG），按有效 alpha 掩膜测 1/2/4px 结构并逐窗口写 JSONL，坐标按追踪得到的原点换算，越界或无法对齐时记 `not_comparable`；用它回查睡觉45 的 21 格与李东 03/04/11。追踪审计输出复审前后站号序列。2B.37 补一次不带追踪的同冻结复跑，核对带/不带追踪成片 SHA。
  - 磁盘清理（2026-12-14，同一规则）：空间被其他工作占到 8.7 GiB，删除 38 个与保留成片 SHA 相同的副本（睡觉9张 `718a903d…` 31 个、兰亭 `29852099…` 7 个未被文档引用的），每个删前重算 SHA，共 42.5 GiB；清单 `output/acceptance/tiff-cleanup-2026-12-14.json`。剩余 76 GiB。
  - 磁盘清理（2026-12-12，按 2026-12-08 批准的规则）：删除 26 个与已保留成片 SHA 相同的诊断 TIFF 副本（2B.31 A 层、2B.32 B 层、2B.33 追踪运行、2B.34 改名复测多余副本），共 30.5 GiB；清单 `output/acceptance/tiff-cleanup-2026-12-12.json`。剩余 74 GiB。
  - 2B.35（2026-12-11，用户选 A；`20133152`）：归属复审能量加每格清晰度偏好（需求 16.8，权重 1.0，噪声底 0.25×最佳清晰度中位数；`ToneTile::native_sharpness` 由格中心 4×4 个 1px 原生样本的亮度 Laplacian RMS 得到），新增两个单元测试。队列 `/tmp/2b35-queue.sh`：clippy/测试/合同 → 冻结 `2B35-revisit-sharpness-r1` → 快速/中等层（成片预计会变，不自动更新基线）→ 睡觉45、李东 scale=1 → 睡觉45 与 2B.20 的清晰度网格对比。李东复看 R20261211-1 暂缓，等这次重新出图。
  - 改名修复（2B.34，`ffdfebab`）：运行种子改为 SHA-256(流水线版本‖排序后的源内容摘要)，不含路径；需求 14.6 与设计同步修订。编译、冻结、快速/中等层（预计中等层 TIFF 全变，不自动更新基线）与睡觉9张改名复测排在李东复跑之后。
  - 磁盘清理（2026-12-08，用户批准“删不要的历史诊断 TIFF”）：删除 52 个未被文档、D5、复看包或当前 lane 引用的诊断 TIFF，共 67.1 GiB（主要是各次中等层副本与 2B.21 周末诊断）；保留枫鹰 2B.21 成片（无 v1 重跑）。报告、JSON、预览图都保留；清单 `.agents/backups/tiff-cleanup-2026-12-08.json`。剩余空间 52→112 GiB。
  - 2026-12-09/10 v1 结果（`2B26-cross-magnification-r1`）：睡觉45 `sleeping-s1-cm-r2` TIFF `a0993728…` 与 cm-r1 一致；李东 **quality_accepted**（11 站、46 条接受关系、1 个连通分量，闭环 p95 0.99px，tone 0.34，6.12 0 条；原先因桥接关系尺度 1.27/1.36 超范围分成 3 块，2B.26 后连通），TIFF `38548e77…`，待同二进制复跑与 D4；赤壁仍走 legacy 单层路径被拒，TIFF `c323a7c3…` 与 2B.21 相同；马远2 被拒（边界描线 fail、owner 证据不足，闭环 1.12px，tone 1.13）；阆苑被拒（闭环 unreliable、local-scale fail、tone degraded 6.0，6.12 10 条）。
  - 任务 22：冻结 `2B31-determinism-r1`（`a9c1a701`，binary `2dd55675…`），clippy `-D warnings` 与 88 项定向测试通过，快速层、中等层通过（TIFF 不变）。A 层（`output/acceptance/2B.31/determinism-sleeping9-a-r1`）：线程 1/2/5/8 各两次、倒序与 3 个随机顺序、缓存最小预算、并发陪跑全部为 `718a903d…`；4 个阶段的协作取消都在请求后 0.05–0.4 秒返回、报告 `cancelled`、无 TIFF、TMPDIR 清空；4 GiB/7 GiB 内存门槛都中止且无 TIFF，来源 `user_configured`，但峰值 RSS 10.8 GiB 远超门槛（检查只在阶段边界，属实测越界）。唯一不一致的是改名：同样字节、同样分组，成片 15799×6679（基线 15897×6720），原因是运行种子 = SHA256(版本‖排序路径‖内容摘要)（`determinism.rs` `derive_run_seed_from_paths`，需求 4.5），换路径即换 RANSAC 种子，0↔2 关系尺度 0.954→1.048、闭环 p95 1.29→2.31px。需求 14.6 未列改名，交用户决定是否算缺陷。B 层（赵佶）运行中。
  - D5 路径：v1 自分叉点 `6b685de9` 以来只有文档提交，合入后 v1 代码与冻结 `2B26-cross-magnification-r1` 相同。同冻结二进制复跑 `wenyuan-s1-cm-r2`（lane 2B.27，`/tmp/2b27-followup.sh`，排在 `/tmp/2b26-queue.sh` 之后）TIFF 与 `41259858…` 一致才记 D5；合入仍须用户批准。
  - 合入（2026-12-07，用户“合并 2B.26 到 v1”）：cherry-pick 为 v1 `728a483c`；v1 的 `src-tauri` 树与 `b3b1f62a` 相同（tree `65e8f52d…`），冻结 `2B26-cross-magnification-r1` 即当前 v1 构建。主目录他人未提交改动（`virtual_tile_scale_contract.rs` 删一行 clippy allow）合入前 stash、合入后原样恢复，备份在 `.agents/backups/uncommitted-2026-12-07/`。
  - 合入影响：此前 2B.20 二进制上的 D4/D5 不自动覆盖 v1。v1 复跑队列 `/tmp/2b27-queue.sh`（计划文件 `/tmp/2b27-plan.txt`）：文苑 r2 → 赵佶 v1 r1 → 睡觉45 cm-r1 → 李嵩、夏圭 v1 r1 → 赵佶、睡觉45、李嵩、夏圭第二次 → 赤壁、李东。原 2B.20 二进制的夏圭 r2 和赤壁/李东重跑取消。
- [ ] 2B.25 文苑 6.12 报警分析（只读，2026-12-06，[记录](../../../docs/benchmarks/2B25-wenyuan-6.12-analysis-r1.md)）：308 条全部是尺度比超范围被拒、自身几何良好（留出中位误差 1.1–1.6px）的关系；43 站尺度跨 0.72–1.59，接受关系 44 条近乎一棵树，闭环只验 2 个环。报警大多是链端站点的真实位姿误差（落点差中位 25.6px，176 条 ≥20px），最大 tone 超限 (35,42) 与之重合。是否放宽跨放大率关系待用户决定。
- [x] 2B.24 runner 取最后一条 Stack_Report（2026-12-06，v1 `f0561c9c`，已推送）：被拒的 layered 尝试后有重试时，原先读到第一条报告，导致赤壁/李东报“TIFF 尺寸不符”。`focus-stack-regression-verdict` 14/14。

- [x] 2B.9 阆苑无效探针与 tone 内容匹配诊断（线B，test-only，2026-11-23）
  - 目标：为 C2、C4、C7 提供缺少的测量。
  - 做法：(a) 4C 的82个 `invalid_native_jacobian_probes` 的位置与原因（站点、来源、折叠/奇异、越界），优先用已有 Stack_Report 与 test-only 导出；(b) 在文苑34–39段、赤壁2↔5、阆苑0.25 的 tone 边界带上，分别统计“全部像素”与“两侧均为纸面平坦像素”的低频 ΔE，验证“witness 内容不匹配”是否为 ΔE 偏高主因。
  - 资源：`build`；`run` 以 0.25 为主。依赖：2B.1。冲突：无（不改生产路径）。
  - 测试：test-only 代码有单元测试；快速层通过。
  - 演示：两份 benchmark JSON，作为 C4、C7 的数据依据。
  - (b) 完成（2026-11-23，分支 `lane/2B.9/probe-tone-diagnostics` 提交 `9d0647d7`，test-only）：文苑 34–39 已保存数据重放，23 个 tone 超限窗口（max 8.425）都没有纸面单元；纸面口径在其他窗口新增不稳定超限（max 3.122 / 4.878）。结论：C4 选项 B 不可取。见[摘要](../../../docs/benchmarks/2B9-tone-paper-split-r1.json)。
  - (a) 探针结果（2026-11-23，`2B9-probe-tone-r1`）：82 个全部为“折叠”，全部在源图右缘竖条（源 x 为宽度的 96.8%–98.8%，贯穿全高）；只有 x 方向导数异常（−0.01 至 −205），y 方向正常（0.857–1.011），多数是映射跳变而非平滑折叠；22 个没有原生残差位移。未验证的假设：`FocusSourceSampling::mapping` 在全局与局部带模型之间切换造成 x 方向不连续。见[摘要](../../../docs/benchmarks/2B9-langyuan-invalid-probes-r1.json)。合入：冻结 `2B9-probe-tone-r1` 快速层通过、中等层5/5 TIFF不变，提交 `b2cd3102` 已快进 v1（src-tauri 与冻结提交 `9d0647d7` 相同）。该运行已完成，首次得到阆苑84张 scale=1 的完整原生判定：rejected，原因依次为 closure unreliable（0↔17，3.5277px）、QG local-scale 两项 fail、tone degraded（max 6.0024，7 处）；参考配准失败被记为显式失败而不再中断；峰值 RSS 10.11GiB。

- [ ] 2B.10 实施已批准的合同变更（线B）
  - 目标：每次只落地一条已批准条目，用真实运行验证 what-if 预测。
  - 做法：先在 [requirements.md](requirements.md) 写明修订及理由（R2，先定数据合同）→ 代码与单元测试 → what-if 预测 → 真实对照，从便宜的开始：睡觉45（0.25）→ 赵佶（0.25）→ 马远2（scale=1，exclusive）→ 快速/中等层。C1 生效后画布像素数约为 factor² 倍（睡觉约1.9倍），scale=1 前预估 RSS，>20GiB 用 exclusive。
  - 资源：`build` + `run`/`exclusive`。依赖：2B.6 用户批准、2B.4、2B.7、2B.8。冲突：各条目所在区域组内串行。
  - 禁止：实施未批准条目；预测与实测不符时调参继续（应停下报告用户）。
  - 完成标准：每条产出同输入、前后两个冻结二进制的 A/B benchmark JSON；受影响素材实测判定与 what-if 预测一致；中等层 TIFF 变化逐项说明。
  - 进度（2026-11-23，冻结 `2B10-c1c6-r1`，提交 `1c176ab6` 已快进 v1）：快速层 7/7、中等层 5/5 TIFF 不变。见[摘要](../../../docs/benchmarks/2B10-c1-c6-c5-r1.json)。
    - C1 已合入：睡觉45 0.25 density 生效（factor 1.379），闭环收敛，QG pass；原生拒绝只因 0.25 下 `local_scale_median` 为诊断项；tone degraded 2.0746/2处。
    - C6 已合入：马远2 scale=1 `effective_pixel_count` 由证据不足变 pass（0.99848），5 个配准失败、零 owner 的来源被排除并记录；TIFF 与改前相同（`60f58640…`）。剩余 QG 失败：边界 2 样本 3.0/1.0px、owner 163 处不可测。
    - C5 未达条件、不进生产：同二进制 5×5 时 owner 一项 pass，但 TIFF 变为 `1245e891…`，约 15.2% 字节不同。原因：`resolve_native_owner_geometry` 同时用于渲染和证据重放，stencil 半径会改输出像素，并非只改 QG 测量。默认保持 3×3，半径 2 开关仍为 test-only。
    - 赵佶 0.25（C1）：density 由 rejected 变 applied（factor 1.293），闭环收敛，QG pass，与 what-if 预测一致；原生拒绝只因 0.25 下 `local_scale_median` 为诊断项。
    - 睡觉45 scale=1（首次）：density 为 `nonidentity_world_residual` bypass（factor 1.0），C1 在 scale=1 不起作用；QG fail 只在 local-scale 两项，8 个 ROI 中两处约 0.90/0.91（世界 [6724,3284] DSC_6469、[1476,3412] DSC_6488）；tone degraded max 3.336/6 处；峰值 RSS 10.34GiB，约 113 分钟。读法：local-scale 失败对应 residual warp 绕过 density 规划，属 2B.8/C7，不是 C1 的问题。
    - C1、C6 已按预测落地；2B.10 剩余内容转 2B.8/C7 之后。

- [ ] 2B.11 候选素材推进到 D3 并入复看队列（线B）
  - 目标：新合同下至少 2 套素材到 D3 并进入复看队列（总数≤3）。
  - 进度 r1（2026-11-30，冻结 `v1-a9eb7289-r1`，含 2B.14）：快速层仅 `cargo fmt --check` 失败（2B.14 两个文件的导入顺序，已由 `faa877f0` 修正，复查通过），其余 6 项通过；中等层 5/5，TIFF 全不变。
    - 睡觉45 scale=1：rejected，未到 D3。QG 只差 local-scale 两项，8 个 ROI 中两处 0.900/0.910（世界 [6216,3281] DSC_6469、[2376,3409] DSC_6490，与 2B.10 的 0.899/0.911 基本相同）；tone degraded max 2.463/7 处（2B.10 为 3.336/6）；峰值 RSS 12.07GiB，107 分钟。
    - 赵佶 scale=1（首次）：rejected，未到 D3。QG 只差 local-scale 两项，8 个 ROI 中五处 0.873–0.926；tone 通过（0.283）；13 站闭环收敛；峰值 RSS 12.78GiB，183 分钟。
    - 读法：低尺度 ROI 都在图内部，不在右缘带，所以不是 2B.14 的问题。两套的 density 都是 `nonidentity_world_residual` bypass（factor 1.0）；0.25 下 C1 生效时 factor 为 1.38/1.29 且 QG 通过。主要阻断转为 C7（residual-aware 密度规划进生产）。已启动两套的 test-only residual-density 诊断，为 C7 提供依据。
  - 做法：按 2B.10 结果排序候选（预计马远2、睡觉45、李嵩、赵佶），逐套 scale=1 原生运行，以 `run.py` 统一状态判定 D2/D3。达 D3 者：同冻结二进制重跑一次比较 SHA，为 D5 做准备；制作整图 + ≥6 张 1:1 原生裁片复看包并登记复看队列；L0 更新回归矩阵全量层。未达 D3 者写清具体判据回对应区域组，不追加 factor 扫描。
  - 资源：`run`/`exclusive`。依赖：2B.10；复看队列名额（2B.3 关闭兰亭批次后释放）。冲突：无。
  - 测试：每次运行有输入预检、内存门、输出合同记录；`npm run focus-stack-regression:check` 通过。
  - 演示：复看队列出现新批次，§3.1 至少 2 套为 D3；用户确认后按 2B.3 流程推进 D5，形成第 2 批“至少 3 套 D5”的路径。

- [x] 2B.13 回退未经回归合入的任务14 owner 规则（2026-11-23，用户选a）
  - 二分：`c9aa8950`、`01eaf132` 的9张为v28，`0b6147b1` 起变为 `6b7a5b26…`；原因是 `stale_owner_should_yield`、seam 处换到 canvas-like 一侧、`native_revisit_candidate_should_replace` 三条生产 owner 规则。
  - 回退：分支 `lane/2B.13/revert-owner-rules` 提交 `72fd0df4`，只撤这三条规则，保留 `0b6147b1` 的 test-only 诊断；冻结 `2B13-revert-owner-rules-r1`；9张8线程输出 `718a903d…`；中等层5/5通过；已快进本地 v1，未推送。见[摘要](../../../docs/benchmarks/2B12-graph-cut-work-budget-control-r1.json)。
  - 后续：任务14的 owner revisit guard 若要恢复，须重新提交并跑中等层与看图。

- [x] 2B.12 图割预算改为确定性计算量（N8.2，用户选a，2026-11-23）
  - 做法：`seam_cut::CutWork` 计量最小割检查的残量边和遍历步数；`StationFusion` 预算 = 单元数 × (帧数−1) × 16384，用尽才回退逐单元；Stack_Report 新增 `graph_cut_work`/`graph_cut_work_limit`，`graph_cut_seconds` 仅作观察。需求3.5与 design.md 已修订。分支 `lane/2B.12/graph-cut-work-budget`（基于 `72fd0df4`）。
  - 已验证：测量版与未修改 v1 输出逐字节相同；睡觉9张三个机位每单元每轮395–820单位；定向测试通过。
  - 验收：冻结 `2B12-work-budget-r1`（提交 `bcddb6a6`）。确定性矩阵 r3（睡觉9张 scale=1，线程1/2/5/8各两次，独占）`pass`：8次输出均为 v28 `718a903d…`，三个机位均 `graph_cut`，计算量在8次中完全相同（2.13亿/0.74亿/4.86亿，限额的约5%），最大RSS 10.96GiB。快速层通过，中等层5/5通过。已快进本地 v1，未推送。改名乱序、并发负载、取消、OOM、provider fallback 仍 `not_run`（任务22）。见[r3摘要](../../../docs/benchmarks/task-4b-determinism-r3.json)。

本批不包含（日后另立任务）：祁序、枫鹰走 legacy 路径（不跑密度与原生验收）的路由问题；李东不连通几何（按任务17结论不强行桥接）；任务8 learned provider adapter。

### 第 3 批：至少 3 套素材达到 D5 之后

- [ ] 18. 书画几何（N9.1），仅当诊断卡显示纸面起伏导致失败
- [ ] 19. OwnerHybrid：笔画/印章硬 owner，纸面多频带
- [ ] 20. 来源锁定修图实现（N5.5，按任务 9 的设计）
- [ ] 21. 对齐复核视图与失败说明 UI
- [ ] 22. 确定性矩阵（N8.2）：线程数、改名乱序、取消、内存超限、并发负载
  - 设计 r1（2026-12-07，[22-determinism-matrix.md](../../../docs/artwork-lanes/22-determinism-matrix.md)）。2026-12-08 用户批准两处 Rust 测试入口改动，B 层与陪跑素材由 L0 选定（赵佶；睡觉9张 scale=0.5）。实现在 `lane/2B.31/determinism-matrix`（worktree `.worktrees/2B.31-determinism`）：测试入口内存门槛、协作取消探针、回归脚本输入顺序覆盖、`determinism.py` 新探针；堆栈构建改用 `output/cargo-target-stack`。工具单元测试通过；Rust 编译、冻结 `2B31-determinism-r1`、快速/中等层、A/B 层排在 `/tmp/2b31-queue.sh`。只读核对发现：`determinism.py` 的内存超限探针设置的 `RAW_EDITOR_STACK_MEMORY_THRESHOLD_BYTES` 没有 Rust 代码读取；取消探针是杀进程，不走应用协作取消；并发负载只有单核哈希进程。
- 桌面完整流程与发布在 [engineering.md](../../../docs/tasks/engineering.md) 的 ENG.3、ENG.4 跟踪。

## 5. 储备任务（原 PF、N3–N9 中尚未排进 §4 的未完成项）

这些条目的完整说明和历次记录在 [stack-history.md](../../../docs/tasks/stack-history.md)。排进 §4 时由 L0 写成正式任务并在这里勾选；已经由 §4 任务覆盖的原条目不再列出（PF.8 置换检验→7，PF.10 注册→8、OwnerHybrid→19，PF.9→15，N3.5→5，N5.5→9/20，N6.5→6，N7.5→§3 交付等级，N8.2→22，N8.5→1–4，N9.1→18）。

- [ ] R1. 全路径统一 Stack_Report 与最终画布诊断（原 N3.3，[说明](../../../docs/tasks/stack-history.md#n3)）
- [ ] R2. 每次行为变化先定数据契约再做受影响真实回归（原 N3.4，[说明](../../../docs/tasks/stack-history.md#n3)）
- [ ] R3. 跨素材统一 proposal→measurement→shared gate 及完整失败链（原 N4.5，[说明](../../../docs/tasks/stack-history.md#n4)）
- [ ] R4. 每套素材通过关系与几何门禁后才用对应 pose/residual，否则安全回退（原 N4.6，[说明](../../../docs/tasks/stack-history.md#n4)）
- [ ] R5. owner 证据、回放与 fallback 的跨素材核对（原 N5.2、N5.3，[说明](../../../docs/tasks/stack-history.md#n5)）
- [ ] R6. 所有失败准确反映在最终发布状态，preview/not_run 不冒充通过（原 N7.3，[说明](../../../docs/tasks/stack-history.md#n7)）
- [ ] R7. 满足连续可复现门槛后再评估全面 blocking mode（原 N7.4，[说明](../../../docs/tasks/stack-history.md#n7)）
- [ ] R8. 跨机位 seam 只在双方有效 Coverage 内求解并记录 fallback（原 N6.2，[说明](../../../docs/tasks/stack-history.md#n6)）
- [ ] R9. Tone_Harmonizer 的 shared-world 证据与 owner fidelity 泛化验证（原 N6.3，[说明](../../../docs/tasks/stack-history.md#n6)）
- [ ] R10. 按需全分辨率 tile 与 BigTIFF/Pyramid 输出合同（原 N6.4；超内存时并入任务 15，[说明](../../../docs/tasks/stack-history.md#n6)）
- [ ] R11. 跨站融合评估（原 N5.4，几何闭环稳定后，[说明](../../../docs/tasks/stack-history.md#n5)）
- [ ] R12. 代理图与 feature 跨运行缓存（原 PF.7，[说明](../../../docs/tasks/stack-history.md)）
- [ ] R13. coarse retrieval→top-K 候选与 bounded rescue（原 PF.8 检索部分，[说明](../../../docs/tasks/stack-history.md)）
- [ ] R14. 统一 Rayon/OpenCV 预算、缓存 key、RSS 采样与确定性检查（原 N8.3，[说明](../../../docs/tasks/stack-history.md#n8)）
- [ ] R15. Python/OpenCV 固定 fixture 对照，未证明收益不切默认（原 N8.4，[说明](../../../docs/tasks/stack-history.md#n8)）
- [ ] R16. 新模型的独立 baseline、holdout、回退和开关规范（原 N9.2，[说明](../../../docs/tasks/stack-history.md#n9)）
- [ ] R17. scene-linear、GPU 与 learned fusion 研究（原 PF.11，暂缓，[说明](../../../docs/tasks/stack-history.md)）

### 新增储备任务

- [ ] R18. 书画近摄拼接：优先保留重叠区的清晰纹理

  对重叠区直接加权平均，可能把一张原片边缘的模糊纹理混入另一张原片中心的清晰区域。微小的配准误差还会使绢丝、细笔画和题跋出现重影。沿用现有的细节单源选择机制，评估以下策略：

  - **中心优先**：在各原片坐标中计算到光学中心的距离，距离越近，选源权重越高。
  - **清晰度优先**：对同一画作位置，在配准可靠的候选中优先选用局部细节更清晰的原片。中心权重不能压过明确的清晰度优势。
  - **限制边缘参与**：左右各取原片宽度、上下各取原片高度的 15%–20% 作为候选边缘带，尽量只用于配准。有其他可靠来源时避免用边缘带输出细节；只有边缘覆盖时保留有效来源，避免留洞。
  - **缩小融合范围**：仅在接缝附近做必要的窄带过渡，尽量让同一笔画或绢丝由单张原片提供，减少细微错位带来的纹理损失。

  验证时用同一处绢纹分别落在原片中心和边缘的重叠素材，对照现有输出检查横纵纹理、笔画重影、接缝和画幅边界覆盖。15%–20% 为待验证范围，具体宽度按实测确定。

## 6. 并行规则

### 6.1 资源槽（2026-11-12 用户确认）

- 复杂任务排队；同一时刻最多“一个开发、一个测试”，任何时候都不占满整台机器。
- **`build` 槽**（编译、Rust 单元测试）和 **`run` 槽**（真实素材运行、回归矩阵）各 1 个。同时需要两者的任务用 **`exclusive`**：84/98/126 张首次运行、性能计时、预估峰值 > 20 GiB 或没有历史峰值的运行。
- 读代码、写设计、整理报告、看已有输出不占槽，但不得编译或跑素材。
- 上限：`build` ≤ 3 个编译作业，`run` ≤ 5 个渲染线程，都以 `nice` 运行，至少留 2 核；`exclusive` ≤ 8 线程 / 6 作业。上限是否改变基线输出由任务 4 核对。
- 内存：`run` 槽单次预估峰值 ≤ 20 GiB。已知峰值：9 张 NEF 8.5–12.5 GB，阆苑/文苑 10 张 9–10 GB，兰亭 scale=1 9.7–11.4 GB，祁序/枫鹰 scale=0.1 14.8–15.5 GB。
- 拿不到槽就阻塞等待并显示占用者；槽状态和历史在 `output/acceptance/.slots/`。
- `run` 运行期间若 `build` 也被占用，报告标 `contended: true`，耗时只用于判断能否跑完。性能对比只在 `exclusive` 下做，沿用 PF.6 交错轮次。
- 回归矩阵结果与预期不符时，先用 `exclusive` 重跑一次再判定（I1f 曾在并发负载下出现站点关系不一致）。

### 6.2 代码、分支与编译

- 改代码的任务在 `.worktrees/<任务号>` 开 worktree，分支 `lane/<任务号>/<topic>`，从 `v1` 最新冻结提交开出。
- **所有 worktree 共用编译目录** `CARGO_TARGET_DIR=/Users/dp/Desktop/raw-editor/src-tauri/target`，只在 `build` 槽内编译。编完立即把测试可执行文件冻结到 `output/acceptance/binaries/<label>/`（含提交、SHA、源码清单）；运行只用冻结副本。label 不可复用。
- **代码区域组**：修改同一区域的任务先后进行，不同区域可以同时进行。

| 区域组      | 主要文件                                                                                                             | 归属的素材任务                                      |
| ----------- | -------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| 流式 mosaic | `panorama_utils/mosaic/streaming_*.rs`、`frame_exposure.rs`、focus-scan 修补、`quality_gate_runner/*`                | 任务 6、11、12（兰亭、祁序、枫鹰）                  |
| 站点求解    | `panorama_station_*.rs`、`mosaic/native_control_points.rs`、`stack_pipeline/joint_warp*`、`stitching/station_seam_*` | 任务 13、14、15、16（阆苑、文苑、性能、马远2/睡觉） |
| 注册实验    | `processing/features.rs` 旁的 test-only 新模块                                                                       | 任务 7、8                                           |
| 前端与诊断  | `src/`、接缝诊断模块                                                                                                 | 任务 10                                             |
| 工具与文档  | `scripts/stack-lab/`、`tests/acceptance/*.json`、`docs/`                                                             | 任务 1–5、9                                         |

- 新素材接入后按诊断卡里的实际路径归入已有区域组，作为组内队列的一项，不新增 lane。
- `stitch_images.rs`、`stack_pipeline/report_schema_*.rs` 是全局热点：修改前在 lane 卡登记函数和原因，L0 发现重叠时安排先后。
- 任务内禁止修改共享质量阈值、全局默认开关和其他素材的基线；确需修改时写在 lane 卡上，由 L0 汇总请用户决定。

### 6.3 合入、输出与复看

- 只有 L0 向 `v1` 合入，每次一个任务：rebase 到 `v1` → 跑回归矩阵中等层及受影响素材 → 合入 → 冻结新版本并更新矩阵预期。摘要变化若是预期效果，需逐项说明并附视觉复看；否则拒绝。
- 运行输出放在 `output/acceptance/<任务号>/<dataset>-<版本>/`，任务之间不共用目录；机器摘要写入 `docs/benchmarks/<dataset>-<版本>-<主题>.json`。版本号按任务递增（如 `qixu-r1`），不与 v28–v63 混用。
- 磁盘：共用编译目录约 30 GiB 由 L0 管理；每个任务的输出和冻结二进制合计 ≤ 20 GiB；全局剩余低于 40 GiB 时暂停新运行，请用户决定清理范围。原生 TIFF 只保留每个等级的通过版本和最近一次失败版本。
- **复看**：同时等用户看的素材不超过 3 套，L0 按批汇总到 `docs/artwork-lanes/review-queue.md`（整图 + 关键原生裁片路径）；满 3 套时其余素材停在 D3，任务转去诊断下一套。

## 7. 回归矩阵与风险

L0 合入前必跑；任务提交合入请求前至少跑快速层和受影响素材。预期值放在数据文件里，新素材到 D5 后只加入全量层，中等层保持有界。每次真实运行先完成输入预检；涉及线程、排序、缓存或并发行为时，先用 `determinism.py` 的独占矩阵核对稳定签名，再解释性能。

| 层级 | 内容                                                                                                                                                                | 估计耗时   |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------- |
| 快速 | `cargo fmt --check`、`cargo check`、Rust 库测试（当前 1098 通过/44 忽略）、`focus-stack-quality:check`、`datasets:check`、`regression:check`、`lanting:guard:check` | 十几分钟   |
| 中等 | 9 张冷/热（TIFF=v28）；阆苑 10、文苑 10（TIFF=当前冻结摘要）；兰亭 45 取景 + 严格保护                                                                               | 约 45 分钟 |
| 扩展 | 祁序联合、枫鹰 scale 0.1（已知失败，核对失败特征不变或变好）                                                                                                        | 约 80 分钟 |
| 全量 | 已达 D3 及以上的全量素材                                                                                                                                            | 随素材增加 |

### 风险与应对

| 风险                                      | 影响                   | 应对                                                                                                   |
| ----------------------------------------- | ---------------------- | ------------------------------------------------------------------------------------------------------ |
| 84/126 张超过 32 GiB 内存                 | 无法到 D2              | 任务 5.5/5.6 先用 0.25 拿峰值；超限则任务 15 提前，优先按需 tile（N6.4）                               |
| 阆苑输出 P95 余量只有约 0.012px           | 扩到 84 张后可能不过   | 任务 13 先看全量里最差的边，不调门槛                                                                   |
| 无参考图的素材（祁序、马远2、睡觉、文苑） | D4 全靠用户看          | 复看队列按批确认                                                                                       |
| 多个任务同时改流式 mosaic                 | 合入冲突、回归无法归因 | 区域组内先后进行，一次只合入一项                                                                       |
| 并发运行导致计时或结果失真                | 结论不可信             | `contended` 标记；性能只在 `exclusive` 测；矩阵不符先 `exclusive` 重跑                                 |
| 线程/排序/取消造成结果漂移                | 质量和缓存回归难归因   | 先跑4B矩阵；每次记录线程、输入/二进制/manifest摘要；未覆盖的并发、取消、OOM和provider场景保持`not_run` |
| 用户复看跟不上                            | 结果堆在 D3            | 待看 ≤3 套，满了转去诊断                                                                               |

## 8. 任务 brief 模板

```text
任务: <编号 名称>
目标: <把 <dataset> 从 D<n> 推进到 D<n+1>，或具体交付>
基础: v1 提交 <sha>，冻结二进制 output/acceptance/binaries/<label>/ (SHA-256 <...>)
工作区: /Users/dp/Desktop/raw-editor/.worktrees/<任务号>，分支 lane/<任务号>/<topic>
编译: CARGO_TARGET_DIR=/Users/dp/Desktop/raw-editor/src-tauri/target，只在 build 槽内
素材: /Users/dp/Downloads/书画拼图/<目录>（只读）
输出: /Users/dp/Desktop/raw-editor/output/acceptance/<任务号>/<dataset>-<版本>/
资源槽: <build / run（预估峰值 GiB）/ exclusive>
修改区域: <文件>；冲突任务: <编号>
已知情况: <诊断卡要点、相关 benchmark 路径>
禁止: 修改共享阈值/默认开关/其他素材基线；写入素材目录；直接合入 v1；勾选本文件或修改 docs/project-progress.md
完成时提交: lane 卡、docs/benchmarks/<...>.json、回归矩阵结果、需用户确认的问题
```
