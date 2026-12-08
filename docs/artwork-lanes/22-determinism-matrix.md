# 任务 22 确定性矩阵（N8.2）设计 r1

2026-12-07，L0 起草；2026-12-08 用户批准第 4 节第 1–2 项 Rust 测试入口改动，B 层素材与 A4 陪跑素材由 L0 选定（见第 6 节）。本文只定范围、做法和验收；不改阈值、默认值或基线。

## 1. 为什么现在做

- D5 和 2026-12-07 批准的跨版本规则都靠“同输入两次 TIFF 逐字节相同”判定。
- 已有证据只有一份：2B.12 后的 r3 矩阵（睡觉9张 scale=1，线程 1/2/5/8 各两次，8 次 TIFF 都是 `718a903d…`，[摘要](../benchmarks/task-4b-determinism-r3.json)）。线程数这一项在小素材上已经通过；r2 的线程不一致由墙钟图割预算引起，2B.12 已修复。
- 需求 14.6 还要求结果不受 Virtual_Tile 缓存命中与否、文件导入顺序影响；14.3、14.7、14.8 规定内存超限和取消时不留部分结果。这些都还是 `not_run`。
- 全量 D5 素材（45–126 张）都只在默认 8 线程、独占槽下跑过，没有在大素材上验证线程或顺序不变。

## 2. 现状核对（只读，2026-12-07）

| 场景              | 工具现状（`scripts/stack-lab/determinism.py`）                  | 发现的问题                                                                                                                                                                     |
| ----------------- | --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 线程数            | `RAYON_NUM_THREADS` 1/2/5/8，r3 已真实通过                      | 只覆盖睡觉9张                                                                                                                                                                  |
| 改名/乱序         | 只读 symlink 视图，`reverse` 一种排列并改名                     | 回归脚本只列普通文件（`Dirent.isFile()`），symlink 视图会找不到任何输入；带子集时还会因为改名后排序变化而选到别的照片                                                          |
| 并发负载          | 一个 Python 单核哈希进程 + 非独占运行                           | 负载太轻：历史失败是与枫鹰（约 14 GiB）同时跑真实拼接，单核哈希复现不了内存带宽和页缓存竞争                                                                                    |
| 取消              | 5 秒后对 `run.py` 发 SIGTERM，检查非零退出、非接受状态、无 TIFF | 这是杀进程，不走应用的协作取消（`image_stack.rs` 的 `cancel_image_stack` 发布更新的 generation）；14.8 的 5 秒停止、临时文件删除、Source_RAW 不变、稳定原因码都没检查          |
| 内存超限          | 设置环境变量 `RAW_EDITOR_STACK_MEMORY_THRESHOLD_BYTES=64MiB`    | **Rust 代码里没有读取这个变量**，探针实际仍按默认 24 GiB 运行，不会触发超限。门槛来源逻辑已有（`resources.rs` `resolve_memory_threshold`），只是入口固定传 `None`              |
| 缓存命中/未命中   | 无                                                              | `RAW_EDITOR_STACK_SOURCE_RENDER_CACHE_MAX_BYTES`、`RAW_EDITOR_STACK_NATIVE_FUSION_CACHE_MAX_BYTES` 可调预算；Stack_Report 的 `virtual_tile_cache.total_bytes` 在文苑运行中为 0 |
| provider fallback | 不支持                                                          | 生产入口固定请求 `RustFastBrief`，没有外部入口请求 Python provider；回退逻辑只有单元测试                                                                                       |

## 3. 矩阵设计

稳定签名沿用 `stable_signature`（状态、QG、闭环、来源计数、输出元数据、输出 SHA）；耗时、RSS、报告路径只记录不比较。拒绝的运行按同一签名比较，不改判。

### A 层：睡觉9张 `sleeping-9-6479` scale=1（单次约 8–20 分钟）

| 编号 | 场景              | 做法                                                                                                                                                     | 通过条件                                                                                                                                                                                    |
| ---- | ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A1   | 线程              | 1/2/5/8 各 2 次（复用 r3 做法，用当前冻结版本重跑）                                                                                                      | 8 次 TIFF 与签名相同                                                                                                                                                                        |
| A2   | 乱序              | 倒序 + 种子 1/2/3 随机排列（回归脚本 `RAW_EDITOR_STACK_TEST_INPUT_ORDER=reverse` 或 `shuffle:<seed>`，实际顺序写入 summary）                             | 与 A1 TIFF 相同                                                                                                                                                                             |
| A2b  | 改名              | 整套素材 APFS 克隆（`cp -c`，不占空间、不碰原文件）到临时数据根，统一加前缀 `renamed_`（排序不变，子集仍选同一批照片），跑完删除克隆                     | 与 A1 TIFF 相同                                                                                                                                                                             |
| A3   | 缓存预算          | 源渲染缓存 1 字节、融合缓存 0（每次都重算）；Virtual_Tile 缓存在当前路径为 0 字节，冷/热不适用                                                           | 与 A1 TIFF 相同（需求 14.5、14.6）                                                                                                                                                          |
| A4   | 并发负载          | 探针运行持有独占槽；拿到槽后在同一窗口启动陪跑真实拼接（睡觉9张 scale=0.5，4 线程）和 4 个 CPU 负载进程                                                  | 与 A1 TIFF 相同                                                                                                                                                                             |
| A5   | 取消              | 协作取消：测试入口在首次出现指定进度消息（准备、匹配、排序、融合四段）时发布更新的 generation，与应用 `cancel_image_stack` 同一信号；每次用独立 `TMPDIR` | 请求已发出；请求到返回 ≤5 秒；无最终 TIFF；`TMPDIR` 为空；Source_RAW SHA 前后相同；Stack_Report 为 `cancelled` 或含 `run_cancelled_by_user`。14.7 的 1 秒确认是取消命令同步返回，不单独计时 |
| A6   | 内存超限          | 门槛 4 GiB（需求 14.2 下限，准备阶段即超）和 7 GiB（睡觉9张 8 线程峰值约 11 GiB 的 65%，中途超）                                                         | 非零退出；无最终 TIFF；`TMPDIR` 为空；报告 `memory_threshold_exceeded` 为真、来源 `user_configured`，记录门槛与峰值                                                                         |
| A7   | provider fallback | 生产入口没有请求其他 provider 的途径                                                                                                                     | 记 `not_applicable`；回退逻辑由 `feature_provider.rs` 单元测试覆盖（请求 Python 时回退 Rust 并记原因码）                                                                                    |

### B 层：一套全量 D5 素材（赵佶47，单次约 200 分钟，独占）

| 编号 | 场景 | 做法                                                        | 通过条件              |
| ---- | ---- | ----------------------------------------------------------- | --------------------- |
| B1   | 线程 | 2 线程、5 线程各一次（8 线程已有三次：2B.20 两次、v1 一次） | TIFF 等于 `2800c489…` |
| B2   | 乱序 | 种子 1 随机排列一次                                         | TIFF 等于 `2800c489…` |

B 层共 3 次，约 10 小时，排在夜间全速时段；用 `--expected-output-sha256 2800c489…` 判定。

## 4. 代码改动（已实现于 `lane/2B.31/determinism-matrix`）

1. **测试入口接上内存门槛**（`stitch_images.rs`，仅 `#[cfg(test)]` 编译）：读取 `RAW_EDITOR_STACK_MEMORY_THRESHOLD_BYTES`，作为“用户配置”交给 `resolve_memory_threshold`，照常受需求 14.2 的 4 GiB–0.75×物理内存限制。不放开下限，所以 A6 用 4 GiB 和 7 GiB。
2. **测试入口的协作取消**（`focus_stack_fixture.rs` 的 `CancelProbe`）：`RAW_EDITOR_STACK_TEST_CANCEL_ON_PROGRESS=<进度消息子串>`、`RAW_EDITOR_STACK_TEST_CANCEL_PROBE_JSON=<路径>`。运行先占 generation 1，首次匹配时发布 generation 2，写出请求与返回时间。未设置变量时行为与原来相同。
3. **探针**（只改 Python/JS 工具）：`determinism.py` 新增 `rename`、`cache_budget` 场景，乱序改用回归脚本的顺序覆盖，取消改为协作取消（保留 `--cancel-mode kill`），内存超限改为多门槛并检查来源，并发负载改为真实陪跑加多核负载，各探针用独立 `TMPDIR` 并检查残留与 Source_RAW SHA；新增 `--expected-output-sha256`。`tests/focus-stack-regression.mjs` 新增 `RAW_EDITOR_STACK_TEST_INPUT_ORDER`。

第 1–2 项冻结后跑快速层和中等层；中等层 TIFF 必须不变。

## 5. 验收与交付

- 矩阵报告：`output/acceptance/2B.31/determinism-<label>/determinism.json`；摘要写入 `docs/benchmarks/task-22-determinism-r1.json`。
- 任一场景不一致：记为 N8.2 缺陷，写明场景、差异字段和首个不同的阶段，交用户决定，不重跑掩盖。
- 任务 22 勾选条件：A1–A6 通过，A7 记为不适用（单元测试覆盖），B1–B2 通过。

## 6. 决定（2026-12-08）

1. 第 4 节第 1–2 项：用户同意。
2. B 层用赵佶：它的 v1 成片已与 2B.20 两次一致，可直接按 `2800c489…` 判定；睡觉45 的 v1 成片变了且需重新复看，不适合作基准。
3. A4 陪跑用睡觉9张 scale=0.5：已知素材，内存小，与探针合计不超过机器内存。
