# 全分辨率批量导出和中断恢复

后续[高感内存与异常恢复实测](high-iso-export.md)包含分带处理、磁盘写满和测试卷重新挂载的验证。

## 操作方式

在桌面版选择两张及以上照片，使用批量导出。取消或异常退出后，回到主窗口打开 **待完成的导出**。点击 **继续导出** 会补齐未完成项目，也可以在失败文件旁点 **重试**。无需重新选片。移除记录会放弃该任务的进度，原片和已导出的文件会保留。

- 导出前保存输出文件名、顺序、各图调整和 RAW 解码设置。恢复时沿用原来的序号、重名后缀和目录结构。若首次无法读取某一份侧车，修复后重试时会重新读取。
- 每个临时成片在发布前写入 BLAKE3 校验值。恢复时按内容核对，缺失的成片重新生成。目标被替换或源文件大小、修改时间改变时会报告冲突。请保留需要的文件并移开冲突的目标，再单独重试。
- 记录位于应用数据目录下的 `export-jobs-v1`，包含本机路径和显影设置。任务正常完成后自动清理。依赖的原片、外部 DCP、LUT、水印等仍需保留在原位。
- 覆盖桌面常规批量照片导出。单张另存、单独输出蒙版、CUBE、批量几何校正、无界面任务和 Android 导出不走此恢复流程。

## 2026-12-13 桌面实测

在 macOS Apple Silicon 上使用隔离的 Tauri 开发构建。旧版程序的 SHA-256 为 `1814b43601b93c2eff70adb7ca06f6da82ce63654ed255505c7ce0400e83c087`，本次为 `77a55dc7b9f033e7454a3bf220c843281d56d9fd64e5b1a9adaa11c84bcfbc1d`。真实样片显式指定 V26。

- 四张对照组依次运行旧版、新版。实际用时 18.355 秒和 16.857 秒，CPU 时间 68.509 秒和 62.673 秒，进程峰值 RSS 2,766,241,792 和 2,700,410,880 字节。用时下降 8.16%，峰值下降 2.38%。四张 JPEG 尺寸、文件 SHA-256 完全相同。更早一次高负载下旧版用时 42.520 秒，未用该次数据计算收益。
- 强制退出后重启，应用识别出 1 张已完成，继续时只提交其余 3 张。目录冲突造成 2 张失败，移除两处阻塞后仅重试第 3 张，确认第 4 张仍未写入，再重试第 4 张。前序成片时间和内容未变，4 张最终文件与旧版的哈希全部一致。成功后没有残留计划或临时成片。
- 另测取消后移除记录，保留第一张完整 JPEG，余下 3 张没有被标记为失败，恢复记录已清理。未模拟整盘写满、突然断电或跨平台恢复。

### 整批和低感照片的结果

| 实际运行顺序 | 照片 | 总用时 | CPU 时间 | 进程峰值 RSS |
| --- | --- | ---: | ---: | ---: |
| 新版首轮 | 四机型 50 张 | 482.064 秒 | 1655.517 秒 | 2.821 GiB |
| 旧版 | 同一批 50 张 | 198.837 秒 | 720.280 秒 | 3.188 GiB |
| 新版复测 | 同一批 50 张 | 167.826 秒 | 592.915 秒 | 3.156 GiB |
| 旧版 | A7R V ISO 100 共 4 张 | 14.165 秒 | 40.092 秒 | 2.532 GiB |
| 新版 | 同一批 4 张 | 13.407 秒 | 35.255 秒 | 2.361 GiB |

50 张包含 12 张 Z6、12 张 A7 IV、13 张 A7R V 和 13 张 Z7 II。三轮均逐张完整解码、确认 ICC，并按文件名核对尺寸与 SHA-256。两轮新版均与旧版 50/50 字节一致。参见[逐张核对结果](export-recovery-results.json)。

首轮新版前 8 张用时 28.64 秒，此后单张用时一度达到 23.1 秒。复测前 8 张用时 29.03 秒，整批较旧版节省 15.60% 时间，RSS 峰值下降 1.03%。首轮慢速原因尚未确定，各轮负载未受控，不能推断稳定加速比例。低感子集单独验证了 128 行分带处理和三行边界复用，成片字节一致，进程峰值下降 6.74%。高感照片的多尺度亮度和色度降噪仍需要整幅引导缓冲区。

### 2026-12-15 带蒙版全分辨率 50 张批处理与恢复复测

在同一批四机型 50 张样片（整合目录 `/Users/lishengyu/Downloads/RAW测试样片_整合_120张`）上，使用 `tests/desktop/full-size.py --legacy-masked` 复现旧配方。2026-12-17 复核发现，旧亮度图层的取样坐标为 `(-10000, -10000)`，单独设置 `targetLum` 无法选取亮度。旧版虽建立了范围采样器，真正改变成片的只有径向渐变。四机型各一张只开径向蒙版，文件哈希均与旧配方一致。下表只验证旧配方的全分辨率批处理与强制中断恢复。

| 场景 | 照片 | 总用时 | CPU 时间 | 进程峰值 RSS | 完成间隔 P50 / P95 / 最长 | 校验结果 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| 带蒙版 4 张基线 | 四机型 4 张 | 8.280 秒 | 20.827 秒 | 3.426 GiB | — | 4/4 完整解码、sRGB ICC 通过，4/4 与无蒙版基线哈希不同 |
| 带蒙版中断恢复 | 同 4 张 | 9.10 秒（恢复段） | 23.890 秒 | 2.666 GiB | — | 强制退出+冲突逐张重试后 4/4 与带蒙版基线 SHA-256 逐字节一致 |
| 带蒙版 50 张整批 | 四机型 50 张 | 79.463 秒 | 235.639 秒 | 3.850 GiB | 1.40 s / 2.50 s / 4.29 s | 50/50 完整解码、ICC 通过，50/50 与无蒙版 50 张哈希不同 |
| 无蒙版 50 张对照 | 同 50 张 | 88.649 秒 | 252.180 秒 | 2.786 GiB | — | 50/50 完整解码、ICC 通过 |

上述实测运行在空闲 32 GiB Apple Silicon 机器上。

### 2026-12-17 内存下降与整批恢复回归

批处理在保存任务计划后采样可用内存。两名 RAW 工作线程共享队列，领取第二张及后续照片前复查内存。流式 RAW 导出低于 8 GiB 时，先来领取的线程退出，另一线程继续处理剩余照片。已开始的照片不取消。非流式 RAW 沿用原来的并发阈值。

用 `compare-full-size.py` 复算 12 月 15 日的带蒙版日志。完成间隔包括发起导出至第一张发布，50 个间隔从小到大取第 48 个作为 P95，得到 2.50 秒。原记录的 2.11 秒是第 47 个值。50 张按文件名排序后拼接各自的十六进制 SHA-256，再取 SHA-256，结果为 `1a456cf11b2745dc1adc33cc8d51a0cd2feac6d0a4aaa402864f1bf5e6491857`。同日的 4 张恢复日志通过新脚本校验。

本次在 32 GiB Apple Silicon 上使用隔离调试程序和同一批四机型样片。50 张输入与两份原始清单的 SHA-256 一致。沿用 V26、旧配方（仅径向渐变生效）、5 个 Rayon 线程、全尺寸 8 位 sRGB JPEG 品质 91。另有两个后台 CPU 计算进程，调度器从第二张开始按最多 6 GiB 可用内存决定并发度。

连续导出开始时读到 26.4 GiB 可用，建立两名工作线程。第一张解码后降为一名，50 张由同一线程完成，解码与发布重叠为 0。用时 160.484 秒，应用 CPU 时间 348.035 秒，峰值 RSS 3.667 GiB，完成间隔 P50 / P95 / 最长为 3.20 / 4.82 / 8.84 秒。50 张均可完整解码且带 ICC，文件名、尺寸和 SHA-256 与 12 月 15 日带蒙版基线逐一相同。临时 RAW 副本的哈希与修改时间均未改变。前段同时运行 Rust 编译和导出测试，不能用两次耗时估算调度修改本身的性能影响。

中断测试在第 10 张发布后强制结束隔离应用，重启仅提交余下 40 张。前 38 张成功，最后两张被同名目录阻塞，移除阻塞后各重试一次。前 10 张在恢复前后、前 48 张在重试前后的哈希与修改时间均未改变。50 张与连续导出和旧基线逐字节一致，50 份 RAW 副本均未改变，未残留计划或临时成片。恢复段用时 122.830 秒，含中断前后的整轮峰值 RSS 为 4.179 GiB，超过 4 GiB 参考值。详见[逐张哈希与测量数据](export-pressure-results.json)。仍需在小内存机型上复核。

复测时按下节重新构建隔离调试程序和测试页面，准备同一批四机型样片。以下命令在仓库根目录执行。

```sh
python3 tests/desktop/full-size.py output/batch-check/ui --all --legacy-masked --pressure > output/batch-check/pressure-50.log 2>&1
python3 tests/desktop/full-size.py output/batch-check/ui --all --legacy-masked --pressure --recovery > output/batch-check/pressure-resume.log 2>&1
python3 tests/desktop/compare-full-size.py tests/acceptance/export-pressure-results.json output/batch-check/pressure-50.log output/batch-check/pressure-resume.log
```

- `--pressure` 启动两个独立的 SHA-256 计算进程。调试版通过 `RAW_EDITOR_TEST_EXPORT_RECHECK_MIB=6144` 将首次领取之后的可用内存读数限制在 6 GiB，实际内存更低时以实测为准。要求开始时满足双线程条件，随后日志记录降并发，整批只由一个线程输出且没有解码与发布重叠。该方法只模拟调度输入，不能验证小内存硬件的实际换页和内存峰值。
- `--all --recovery` 在第 10 张发布后终止隔离应用，重启后只应提交第 11 至 50 张。第 49、50 张人为制造同名目录冲突，移除冲突后按原序号逐张重试。每轮核对已发布文件的内容与修改时间，最后与连续导出逐张比对。恢复段耗时含界面操作和校验等待，单独记录，不计入连续导出的 P95。

### 2026-12-17 恢复记录所在卷写满

在 macOS Apple Silicon 上用隔离调试程序 `3f31ba1da45b8e6e7e1a4e9060b6a402c64bb65b852b61a505ac751d50d1e238`（SHA-256）测试四机型各一张 RAW，沿用 V26、旧配方（仅径向渐变生效）和 JPEG 品质 91。三种故障均只操作临时 96 MiB HFS+ 映像。

| 场景 | 暂停时的行为 | 恢复结果 |
| --- | --- | --- |
| 仅恢复记录卷写满 | 第一张完成后终止测试进程，将存放 `export-jobs-v1` 的卷写至 0 字节可用。重启点「继续导出」，第二张无法写入临时文件记录，收到 ENOSPC。界面提示清理应用数据所在磁盘，展开可见系统错误码 28。 | 主计划、备份、第一张收据及成片的哈希与修改时间未变。失败收据也无法写入，故重启时显示已完成 1 张、失败 0 张、待处理 3 张。释放空间后只补第 2 至 4 张，原片副本内容和修改时间均未变。 |
| 仅成片卷写满 | 剩余 487424 字节，第一张 JPEG 写入失败，未误报为恢复记录空间不足。 | 失败 1 张、待处理 3 张，释放空间后完成 4 张。 |
| 卸载成片卷后在原位置创建同名目录 | 拒绝写入替代目录。主计划故意损坏，使用备份恢复。 | 重挂原卷后保留第一张，只补余下 3 张。 |

三组输出均通过完整解码和 ICC 检查，每组 4 张的文件名、尺寸和 SHA-256 与带蒙版基线一致。测试映像已卸载。此次未在写入过程中拔出物理磁盘，也未写满系统盘。

按下节准备隔离测试程序和页面，运行以下命令。

```sh
python3 tests/desktop/full-size.py output/batch-check/ui --legacy-masked --checkpoint-full
python3 tests/desktop/full-size.py output/batch-check/ui --legacy-masked --disk-full
python3 tests/desktop/full-size.py output/batch-check/ui --legacy-masked --disconnect
```

### 2026-12-17 亮度取样、羽化和 CPU 原图回收

`--masked` 现在使用样片内的取样点 `(2500, 1800)`、容差 30、羽化 40，保留原径向蒙版。另有 `--radial-only` 只建立径向蒙版，`--legacy-masked` 保留未取样的旧亮度图层。旧版、新版都由新脚本写入相同配方。每轮使用同一台 32 GiB Apple Silicon、V26、5 个 Rayon 线程、两个持续 CPU 任务及首次领取后最多 6 GiB 的调度输入。所有输出均为全尺寸 8 位 sRGB JPEG，品质 91。

| 配方和构建 | 测试 | 用时 | 进程峰值 RSS | 恢复段完成事件前 RSS 的 P95 |
| --- | --- | ---: | ---: | ---: |
| 旧配方 · 旧版 | 中断恢复 | 94.290 秒 | 3.606 GiB | 3.327 GiB |
| 旧配方 · 新版 | 中断恢复 | 93.791 秒 | 2.936 GiB | 2.690 GiB |
| 有效双蒙版 · 旧版 | 中断恢复 | 757.598 秒 | 2.788 GiB | 1.786 GiB |
| 有效双蒙版 · 新版 | 中断恢复 | 131.823 秒 | 2.511 GiB | 1.800 GiB |
| 有效双蒙版 · 新版 | 连续导出 | 156.691 秒 | 2.985 GiB | — |

恢复测试用时只计重启后点击恢复至最后一次重试结束，包含冲突处理和文件校验等待。整批计时从发起导出至完成。进程峰值取 macOS 子进程资源统计，含重启前后。另以 25 ms 为间隔采样隔离桌面进程，按界面事件分段，表中 P95 取恢复段 40 次成功事件前的末次采样。界面通知可能晚于内存分配或释放。峰值对应的下一事件索引从 0 开始，不能据此认定内存由该照片独占。旧版有效双蒙版测试期间还有 Rust 编译和测试，新版有效双蒙版恢复前段同时运行了 Rust 库测试，耗时受系统负载影响。

新版连续导出的完成间隔 P50 / P95 / 最长为 3.05 / 4.69 / 6.29 秒。有效双蒙版的旧版恢复、新版恢复和新版连续导出三组文件名、尺寸及 SHA-256 逐张相同。将新版双蒙版两轮分别与新版旧配方对照，均有 50/50 张解码后的 RGB 哈希发生变化。两轮旧配方恢复均与[历史基线](export-pressure-results.json)的 50 个文件一致。恢复测试均保留前 10 张，重启后只提交剩余 40 张，最后两张各重试一次。所有 RAW 副本的内容与修改时间均未改变。详见[新基线与测量数据](export-mask-memory-results.json)。

新版有效双蒙版恢复的 50 次成功输出都记录了独占原图释放，单帧最大 722608128 字节。整轮峰值降低，恢复段完成事件前的 RSS P95 却略高。单次比较不能证明稳定的内存降幅。另测四张纯径向蒙版，4/4 与旧版逐字节相同，峰值由 3.154 GiB 变为 2.594 GiB。仍需小内存实机和物理拔盘复核。

有明确取样点的范围蒙版和超大图分块上传一直保留 CPU 原图到最后一次读取。其余流式导出在纹理上传并准备完图层后释放独占原图。借用编辑器图像和需要单独导出蒙版时不释放。亮度与色彩范围的高斯羽化以行为单位并行，按原顺序累加滤波权重，中间结果仍截断为 8 位。60MP 内部分块含边缘扩展后为 2100×2100，五线程一次同进程对照中，原实现 1468 ms，按行处理 49 ms，全部灰度样本相同。这项计时只覆盖羽化。

按下节构建隔离程序。下列命令假定使用该说明中的默认测试程序名。生成新旧版本对照时，另用 `--exe` 指向旧版隔离程序。

```sh
python3 tests/desktop/full-size.py output/batch-check/ui --all --legacy-masked --sample-rss --pixel-hashes --pressure --recovery > output/batch-check/control.log 2>&1
python3 tests/desktop/full-size.py output/batch-check/ui --all --masked --sample-rss --pixel-hashes --pressure --recovery > output/batch-check/resume.log 2>&1
python3 tests/desktop/full-size.py output/batch-check/ui --all --masked --sample-rss --pixel-hashes --pressure > output/batch-check/continuous.log 2>&1
python3 tests/desktop/compare-full-size.py tests/acceptance/export-pressure-results.json output/batch-check/control.log
python3 tests/desktop/compare-full-size.py tests/acceptance/export-mask-memory-results.json output/batch-check/resume.log output/batch-check/continuous.log --different-pixels-from output/batch-check/control.log
RAYON_NUM_THREADS=5 cargo test --manifest-path src-tauri/Cargo.toml --lib range_feather_tile_matches_imageproc -- --ignored --nocapture
```

## 复测

按[批处理实测](batch-delivery.md)准备隔离桌面构建、两批 RAW 样片、环境变量和 Pillow。在 macOS 使用临时 APFS 克隆，测试包的标识符和数据目录与日常版分开。

```sh
node tests/desktop/bundle.mjs output/batch-check/ui
python3 tests/desktop/full-size.py output/batch-check/ui
python3 tests/desktop/full-size.py output/batch-check/ui --recovery
python3 tests/desktop/full-size.py output/batch-check/ui --cancel
python3 tests/desktop/full-size.py output/batch-check/ui --all
python3 tests/desktop/full-size.py output/batch-check/ui --low-iso
```

默认从 50 张批处理样片中固定取零基序号 2、3、4、10，依次为 Nikon Z6 ISO 2000、Sony A7 IV ISO 1000、Sony A7R V ISO 100、Nikon Z7 II ISO 2000。固定 5 个 Rayon 工作线程和 V26 配方，JPEG 品质 91、8 位 sRGB、保留元数据、移除 GPS、不缩放。计时从发起导出到收到原生完成通知，排除建库和事后验图。日志中的 `maxRssBytes` 是 macOS 子进程资源统计中的最大常驻集，不能代表整机、WebView 和 GPU 合计内存。用 `--exe` 可指定旧版隔离测试程序。

`--recovery` 在第一张成片发布后强制结束应用，保留用户目录，修改测试侧车并用两个同名目录阻塞后续文件。在重启的应用内点击恢复，移开阻塞目录后依次点击两张的重试按钮。每一步都检查先前成片的 SHA-256 和纳秒级修改时间。最后逐张完整解码并检查 ICC 和恢复记录清理情况。`--cancel` 单独验证取消、移除记录和已发布文件保留。`--all` 使用全部 50 张样片。`--low-iso` 固定取序号 4、9、40、42。
