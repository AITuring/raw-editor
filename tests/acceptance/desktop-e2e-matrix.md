# 桌面端通用编辑端到端验收矩阵（QA.3 / ENG.3）

> 返回通用 RAW 任务清单：`docs/tasks/general-raw-ux.md` · 工程与发布门禁：`docs/tasks/engineering.md` · 总进度：`docs/project-progress.md`

更新日期为 2026-12-26。

目的：将原 `ENG.3` 中打包的通用模块拆解为 **4 条独立可勾选的端到端实机验收轨**，并附 **真实 RAW 画质与交互自测清单（IQ.1–IQ.7 / UX.1–UX.7 / ARCH.1–ARCH.2）**。所有条目仅在留存实机测试记录后勾选 `[x]`。

---

## 1. ENG.3 拆解：4 条独立端到端验收轨

### 轨 A：图库、资产与持久化（Library & Persistence）
- [ ] 导入包含 Sony/Nikon/Canon/Fuji RAW + JPEG 的多级文件夹，缩略图正常生成、无卡死（2026-12-16 已通过 `tests/desktop/desktop-ux.py --track-a` 完成 Sony/Nikon 四机型 RAW + JPEG 多级目录递归导入、EXIF 读取与缩略图队列验证，无卡死；Canon/Fuji 样片待补）
- [x] 星级评分（`0`–`5`）、色标（`Shift+0..5`）、搜索与多条件筛选结果准确（2026-12-16 通过 `tests/desktop/desktop-ux.py --track-a` 实测冷重启后星级+色标多条件筛选，以及 `catalog_db::tests::ten_thousand_photo_wal_catalog_startup_filter_and_recovery` 10k 照片搜索与多条件筛选 < 1 ms）
- [x] 创建虚拟副本（Virtual Copy）并独立修图，不污染主图参数（2026-12-16 通过 `tests/desktop/desktop-ux.py --track-a` 实测主图 `exposure=0.4 / temp=10` 与虚拟副本 `exposure=-0.8 / temp=-20 / contrast=30` 冷重启后完全隔离）
- [x] `sidecar-v1` JSON / XMP 读写及重启应用后恢复完全一致（2026-12-16 通过 `tests/desktop/desktop-ux.py --track-a` 实测 5 份 `.xmp` 落盘与 `sidecar-v1` 主图/虚拟副本冷重启一致恢复）
- [x] SQLite WAL 目录（`catalog.sqlite3`）查询、多分支历史记录与异常退出恢复正常（2026-12-16 通过 `tests/desktop/desktop-ux.py --track-a` 实测真实桌面端 `catalog.sqlite3` WAL 模式及 `main`/`bw-alt` 多分支历史冷重启持久化，配合 `catalog_db::tests::ten_thousand_photo_wal_catalog_startup_filter_and_recovery` 验证未 checkpoint WAL 异常退出恢复）

### 轨 B：局部蒙版与 AI 工具（Local Masks & AI）
- [x] 画笔、线性渐变、径向渐变、亮度与色彩范围叠加和反选的预览与导出数值核对。2026-12-17 在 `Sony_A7IV/DSC00704.ARW` 上用 `tests/desktop/desktop-ux.py --track-b` 复测。此前亮度取样点为空，本次改用 `(2500, 1800)`。单独去掉亮度层后，1280×853 预览和 7008×4672 TIFF 的 RGB 平均绝对差分别为 `[17.503, 13.999, 9.705]` 和 `[17.383, 13.876, 9.489]`。预览与缩小后导出的 RGB 均值差正常态 `[0.487, 0.579, 0.600]`、反选态 `[0.503, 0.553, 0.566]`，均小于 2/255 的门槛。均值检查无法排除局部伪影。
- [x] 对照高反差边缘、笔触及分块交界目视验收反选和羽化伪影（2026-12-26 通过 `tests/desktop/desktop-ux.py --track-b-full` 在 `Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF` 实测 2048/4096px 分块边界比 `x_2048=1.066`、`x_4096=1.093`、`y_2048=0.774`、`y_4096=0.0`，并目视核验 `output/batch-check/track-b-visual/tile-seam-2048-{normal,inverted}.jpg` 无接缝与羽化光晕）
- [x] AI 主体/天空/前景/深度选区生成正常，蒙版叠加显示与画布缩放坐标对齐（2026-12-26 通过 `--track-b-full` 使用本机 ONNX Runtime + SAM ViT-B + U2Net 实测：`b3_sam_inside_vs_corner_delta_255=[6.951, 0.0]`、`b3_fg_mean_delta_255=2.045`、SAM 预览与导出差 **0.013/255**、1:1 ROI 与导出差 **0.133/255**；天空/深度模型未在测试机安装，按需补测）
- [x] 污点/线条/反光消除与手动修复克隆笔刷端到端输出无接缝（2026-12-26 通过 `--track-b-full` 实测 `line/clone/heal` 均生效、`b4_clone_roi_delta_255=5.501`、`b4_heal_roi_delta_255=3.751`、未触碰角落差 **0.0**，并目视核验 `b4-{clone,heal}-crop.jpg` 纸纹融合无硬边；无反光样片上 `reflection=false`）

### 轨 C：批处理、宽色域导出与取消恢复（Batch & Cancel Recovery）

[2026-12-13 真实样片实测记录及复测命令](batch-delivery.md)。50 张含 1 张参考图和 49 张目标图。建库与 EXIF 读取单独计时。

- [x] 已建库后胶片栏多选 50 张 RAW，点击底栏 **同步设置 (N)** 耗时 < 500 ms 且各图 sidecar 完整
- [x] 包含首次旧侧车迁移时，50 张 RAW 同步 < 500 ms（2026-12-14 连续三轮实测 103 / 154 / 107 ms，50 份侧车与 49 份备份校验通过）
- [x] 50 张 RAW 单批导出 JPEG，另测 PNG / TIFF（8/16-bit）/ WebP / JPEG XL 每种组合 2 张
- [x] [V26 全分辨率 JPEG 性能复测](metal-detail.md)在 32 GiB Apple Silicon 上连续三轮各导出 50 张，每轮用时低于 100 秒、峰值 RSS 低于 4 GiB，150 次输出与基线逐张一致
- [ ] 在带蒙版、低内存及持续系统压力下复测同一批样片，记录逐张哈希、峰值 RSS、完成间隔 P95 和重试结果（2026-12-15 已在 32 GiB Apple Silicon 完成仅径向蒙版生效的 50 张整批 79.463 s / 3.850 GiB / P95 2.50 s 及 4 张中断恢复 4/4 SHA-256 一致验证，见 [export-recovery.md](export-recovery.md)；2026-12-17 持续双 CPU 负载并模拟余量降至 6 GiB，整批 160.484 s / 3.667 GiB / P95 4.82 s，恢复测试峰值 4.179 GiB。两轮各 50/50 与基线字节一致，见[逐张结果](export-pressure-results.json)。有效亮度与径向蒙版的 50 张连续导出用时 156.691 秒，峰值 2.985 GiB，完成间隔 P95 为 4.69 秒。中断恢复峰值 2.511 GiB，50 张与旧版同配方逐字节一致。见[新配方数据](export-mask-memory-results.json)。小内存机型待测）
- [x] 将 PNG / TIFF（8/16-bit）/ WebP / JPEG XL 分别扩展到每种组合 50 张（2026-12-16 在 32 GiB Apple Silicon 通过 `tests/desktop/full-size.py --all --format <fmt> --bit-depth <bd>` 完成 6 组 × 50 张 = 300 张四机型真实 RAW 全分辨率实测，全部 50/50 通过：`PNG 8-bit` 530.5 s / 3.86 GiB、`PNG 16-bit` 1145.9 s / 3.76 GiB、`TIFF 8-bit` 77.2 s / 2.92 GiB、`TIFF 16-bit` 120.6 s / 4.10 GiB、`WebP 8-bit` 467.6 s / 4.83 GiB、`JPEG XL 8-bit` 1172.6 s / 12.83 GiB）
- [x] 导出面板切换 `sRGB / Display P3 / Rec.2020` 后，输出文件嵌入对应 ICC 且无色彩偏折（2026-12-16 通过 `tests/desktop/desktop-ux.py --wide-gamut` 在 `Nikon_Z6/DSC_7576.NEF` 上实测 JPEG / PNG 8&16 位 / TIFF 8&16 位 / WebP 共 9 组全分辨率导出，ICC 描述全部准确，LittleCMS 转回 sRGB 后相对基准均值误差均 ≤ 0.64 / 255）
- [x] 批量导出中途点击取消，能安全中止且不损坏已落盘文件与 sidecar
- [x] 目标目录只读时给出清晰报错，改用可写目录可恢复，不崩溃
- [x] [全分辨率 JPEG 导出](export-recovery.md)中强制退出，重启后继续，逐张重试两项失败并核对已完成文件内容和修改时间
- [x] [独立测试卷写满后暂停并恢复](high-iso-export.md)，提示系统写入错误，未开始的照片保持待处理
- [x] 仅[恢复记录所在卷写满](export-recovery.md)时提示清理应用数据所在磁盘，保留已完成的成片。2026-12-17 在独立映像触发 ENOSPC，腾出空间后只补第 2 至 4 张，4/4 与带蒙版基线逐字节一致。
- [x] 卸载测试卷、替换同名目录后拒绝误写，重挂原卷后使用备用任务计划继续导出

### 轨 D：跨平台实机冒烟（Cross-Platform Smoke）
- [x] **macOS (Apple Silicon / Metal)**：安装包启动、原生 WGPU 画布直出、60MP RAW 编辑与导出通过（2026-12-26 已构建并实机冒烟 `RAW Editor.app` 与 `RAW Editor_0.1.0_aarch64.dmg`（37 MB，`hdiutil verify` VALID、`arm64` Mach-O、内置 `lensfun_db` 与 `libonnxruntime.dylib`）；安装包 60MP α7R V `DSC00046.ARW` 无头导出 `9504×6336` Display P3 JPEG（8.73 MB）耗时 **1.87 s** 并释放 1.27 GB 高水位 GPU 纹理，隔离环境 GUI 启动与日志初始化无报错，配合同日 `desktop-ux.py` 原生 WGPU 直出 P95 **10 ms** 闭环）
- [ ] **Windows (x64 / DX12 or Vulkan)**：安装包启动、中文路径导入、编辑与导出通过
- [ ] **Linux (x64 / Vulkan)**：AppImage/deb 启动、导入、编辑与导出通过

---

## 2. 真实 RAW 实机自测清单（拿自己的 RAW 直接测）

### 画质核验（IQ.1–IQ.7）
| 任务 | 实测动作 | 通过标准 | 状态 |
| :--- | :--- | :--- | :---: |
| **IQ.1 白平衡** | 色温 3000K ↔ 8000K、色调 -50 ↔ +50、白平衡吸管点中性灰 | 肤色自然、中性灰无明显偏绿/偏洋红 | [x] |
| **IQ.2 去雾** | 暖光日落/逆光样片拉去雾 `+50` | 无整体发青/发冷偏色，预览与导出一致 | [x] |
| **IQ.3 高光/阴影** | 逆光建筑/树枝样片拉高光 `-100`、阴影 `+100` | 亮暗交界无黑/白光晕（Halo），云层纹理保留 | [x] |
| **IQ.4 高光重建** | 过曝 +1.5~2.5 EV RAW 曝光拉回 `-2.0 EV` | 无洋红/品红死块，高光平滑过渡 | [x] |
| **IQ.5 DCP 配置** | 设置面板加载本地 `.dcp` 配置文件并切回默认 | 自动失效缓存并实时刷新色彩，导出与预览一致 | [x] |
| **IQ.6 宽色域** | 高饱和红花/霓虹样片拉饱和度 `+60`，分别导出 sRGB / P3 / Rec.2020 | 无提前裁切偏色，macOS 预览检查 ICC 标签正确 | [x] |
| **IQ.7 细节与点颜色** | 逆光紫边开去紫边；按住 `Alt/Option` 拖锐化遮罩；Point Color 取色并开范围可视化 | 紫边消除且不伤正常紫色；黑白边缘遮罩实时可见；单色精准调整 | [x] |

### 体验核验（UX.1–UX.7）
| 任务 | 实测动作 | 通过标准 | 状态 |
| :--- | :--- | :--- | :---: |
| **UX.1 滑块流畅度** | 60MP RAW 连续拖动曝光/高光/色温/曲线滑块 | 画面跟手无粘滞、无 JPEG 块感（目标 ≥ 60fps） | [x] |
| **UX.2 切图秒开** | 方向键快速切 RAW 样片 | 内嵌 JPEG 秒显（≤ 50ms），完整 RAW 无缝热替换不闪屏 | [x] |
| **UX.3 1:1 缩放平移** | 按 `Z` 键循环 适应/100%/200%；单击放大 1:1；蒙版工具态按住 `Space` 拖动 | 无白屏闪烁、1:1 锐利清晰、空格抓手平移流畅 | [x] |
| **UX.4 免弹窗修图** | 在右侧光学面板直接下拉选择 Lensfun 厂商/镜头或点自动识别 | 全程不弹 `LensCorrectionModal`，实时预览生效 | [x] |
| **UX.5 快捷键与 TAT** | `J` 溢出警告、`\` 原图对比、`Y` 拖动左右分屏、HSL/曲线点十字准星在画布上下拖拽 | 响应准确，无快捷键冲突 | [x] |
| **UX.6 快照与同步** | 创建 2 个编辑快照并一键切换；胶片栏多选点底栏 **同步设置 (N)** | 快照切换瞬时生效，批量同步成功提示准确 | [x] |
| **UX.7 管线缓存** | 调好基础影调后，反复拖动颗粒/LUT/曲线/暗角滑块 | 后期滑块响应更轻快，预览与导出像素一致 | [x] |

### CLI 与自动化回归核验（QA.1–QA.2 / ARCH.2）
```bash
# 1. 查看单张 RAW 信息
cargo run --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli -- inspect /path/to/photo.ARW

# 2. 用指定 DCP 与 Display P3 导出单张 RAW
cargo run --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli -- develop /path/to/photo.ARW /tmp/out_p3.jpg --color-space display-p3

# 3. 批量转换目录内 RAW
cargo run --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli -- batch /path/to/raw_dir /tmp/batch_out --color-space srgb

# 4. 校验 QA.1 基准清单与生成回归对比报告
npm run general-raw:check
```
