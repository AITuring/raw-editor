# 50 张 RAW 同步与批量导出

## 验收记录

2026-12-13，macOS Apple Silicon，隔离的 Tauri 开发构建，Rayon 工作线程数为 5。主批次原生测试程序 SHA-256 为 `0772f23c7e3b87085756eb6c8c13ffac5456d1a189d67e23c8bdede5a7c814a2`。

50 张图库样片的侧车迁移和 EXIF 读取耗时 3.724 秒。进入编辑器全选，点击同步后 357 毫秒出现成功提示，50 份设置和 49 份旧版备份通过检查。计时不包括建库。修复 WebP 后，两轮 50 张选集同步分别耗时 253、406 毫秒。同盘迁移优化后，已有图库再测为 275 毫秒。四次均小于 500 毫秒，未统计 P95。

| 项目 | 实测结果 |
| --- | --- |
| 50 张一批 JPEG | 484.395 秒，50/50 完整解码，内容哈希各不相同。长边 1280、8 位、sRGB。同名照片保留原名和 `_2` 两个结果。 |
| 中途取消 | 重新提交 50 张，第一张完成后点取消。只剩 1 张可解码 JPEG，无残余临时文件。 |
| 目录只读 | 2/2 报错，提示包含文件路径及权限原因。目录为空，同一对照片改用可写目录重试，2/2 通过。 |
| PNG | 8 位 Display P3 与 16 位 Rec.2020 各 2 张通过。 |
| TIFF | 8 位 sRGB 与 16 位 Display P3 各 2 张通过。 |
| WebP | 修复后 2 张均通过，8 位 Rec.2020，含同名 RAW 中原失败样片。 |
| JPEG XL | 2 张均通过，8 位 sRGB。用 djxl 解码并提取原始 ICC。 |

主批次及后续成对格式复测中，50 份侧车 SHA-256 均未发生变化。WebP 首次测试发现 RGBA 输入的全不透明分带没有单独的透明度平面，导致一张输出失败。修复后对这类分带从输入 RGBA 读取透明度值。

修复 WebP 后，使用同一组 50 张重新同步，再取同一对照片逐格式导出。六组共 12 个文件都通过解码和 ICC 检查，程序 SHA-256 为 `0a6f709f9b7491c0401bbbcb397931b3ae65d68a7400488bfdd62a87814a4712`。整批 50 张只测了 JPEG。系统并行负载变化较大，耗时仅反映本次运行。

### 首次处理旧侧车

不提前读取全组 EXIF，用 `--cold-sync` 测首次侧车迁移。首次测得 774 毫秒。同盘普通文件改用原子移动后，三次耗时分别为 614、663 和 577 毫秒，均超过 500 毫秒。50 份设置和 49 份目标备份均已校验。脚本保留计时断言，三次均因超时返回失败。最终程序 SHA-256 为 `1814b43601b93c2eff70adb7ca06f6da82ce63654ed255505c7ce0400e83c087`。这次改动只复测同步，未重新跑整批编码。

## 如何复测

在 macOS 上使用 [V21 桌面测试的隔离构建](four-camera-v21.md)，配置两批样片路径。需要 APFS、带 Pillow 和 LittleCMS 的 Python 3、ExifTool 和 djxl。只在测试包里用临时文件夹代替系统目录选择器。同步、导出、取消、事件回调和文件写入都走应用本身。日常构建不加载测试入口。

```sh
export RAW_EDITOR_FOUR_CAMERA_DIR=/Users/dp/Downloads/RAW测试样片_四机型_2026-12-12
export RAW_EDITOR_EXTRA_CAMERA_DIR=/Users/dp/Downloads/RAW测试样片_再补40张_2026-12-13
node tests/desktop/bundle.mjs output/batch-check/ui
python3 tests/desktop/auto-batch.py output/batch-check/ui --cold-sync
python3 tests/desktop/auto-batch.py output/batch-check/ui --sync-only
python3 tests/desktop/auto-batch.py output/batch-check/ui --delivery
python3 tests/desktop/auto-batch.py output/batch-check/ui --formats-only
node --test tests/batch-delivery.test.mjs
```

脚本按清单从首批每隔 7 张取 1 张，共 10 张，再加入补充的 40 张。在临时目录克隆源文件，刻意让两张来自不同目录的 NEF 同名。临时应用配置、侧车和输出随测试结束清理。运行时保留标准输出即可复核计时和成功数。加 `--quick` 可缩到 6 张排查问题。`--cold-sync` 省略入库时的元数据读取，单独测量首次迁移尚未结束时的同步。

## 验收口径

- 用全选快捷键选中 50 张。在编辑器中选取一张参考图，点击底栏「调整设置」中的「同步设置 (49)」。从点击计到成功消息出现。测量曝光、对比度、色温、色调和阴影，不包含裁剪迁移、后台缩略图刷新和输出。
- 对 50 份私有侧车逐项检查数值。测试固定使用 V21 参考图，V19 和 V21 目标保留各自版本并换算曝光和色温。未测试 V26 特有参数。校验饱和度、星级、标签、自定义字段、目标备份和导出后的侧车哈希。检查临时 RAW 的大小和修改时间。
- 点击编辑器底栏「导出 (50)」。主批次为 50 张 JPEG，长边 1280 像素。检查输出数量、名称、同名冲突、文件类型、位深、尺寸、可解码性、图像非空、内容无重复和 ICC 描述。
- 另以 2 张为一组验证 PNG 和 TIFF 的 8 / 16 位、WebP 和 JPEG XL。覆盖 sRGB、Display P3 和 Rec.2020。ICC 检查不评判屏幕观感或色差。
- 再次提交 50 张，在首次收到进度后点击取消。对目录内所有留存文件做完整解码，拒绝残缺文件和遗留临时文件。向只读目录提交 2 张，检查失败数量、原因和空目录，改用可写目录重试。
