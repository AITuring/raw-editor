# RCD 和 AMaZE 去马赛克对照

与 Rust 测试 `v16_remosaic_camera_raw_crops` 共用两份四机型清单及 104 张 `*-acr-detail.png`。测试把 Camera Raw 成片作为已知 RGB 真值重新模拟 Bayer 采样，衡量插值误差。原有显影和噪声会影响结果，不能据此判断真实传感器色准或完整 RAW 显影优劣。

在仓库根目录运行。需要 Clang++、Python 3、NumPy、Pillow 和本地 [librtprocess 源码](https://github.com/CarVac/librtprocess/tree/9a858270acb2096e2e403d932760ee688fcac425)（GPLv3，固定提交 `9a858270`）。工具离线核对三个算法源文件及头文件的 SHA-256，在临时目录编译独立测试库，不改动上游代码。

```bash
python3 scripts/remosaic-reference/run.py \
  --library /path/to/librtprocess \
  --pairs /path/to/combined/acr/pairs \
  --out output/remosaic-reference
```

- `--library` 指向含 `src/demosaic` 的源码根目录。输出目录需为空或尚未创建。`scores.csv` 记录每张裁片的两组误差、感光点保真检查及输入输出哈希。加 `--keep` 可保存 `input/`、`rcd/`、`amaze/` 中的 640 × 640 行优先、RGB 交错、小端 float32 数组，合计约 1.43 GiB。
- 对 8 位 sRGB 裁片做逆传递变换，按 RGGB 取样，白平衡增益均为 1。两算法输入与输出尺度均为 65536，AMaZE 使用完整窗口、`initGain=1` 和 `border=0`。保留各算法输出，不追加截断。
- 四边各排除 24 像素。按照片计算线性 RGB 全通道 RMSE、R−G 和 B−G 双通道 RMSE 及峰值为 1 的 PSNR，最后对 104 张的分数取中位数。脚本还检查单色还原、有限值及已采样通道的最大误差。

### 汇总四种插值结果

在同一份未改动的裁片目录上执行 Rust 测试，将两组结果按样片 ID 关联。测试包含原始和追加的两批清单。程序核对 Rust 日志、两个外部算法和当前目录的 PNG 哈希，另对三条测试路径的线性 RGB 数组校验 SHA-256。缺少样本、重复样本或外部算法改变感光点时会拒绝汇总。CSV 中两列 delta 为 V16 减 V15，负值表示误差下降。

```bash
export RAW_EDITOR_ACR_PAIRS="/path/to/combined/acr/pairs"
(cd src-tauri && cargo test --lib v16_remosaic_camera_raw_crops -- --ignored --nocapture) > output/remosaic-reference/rust.log
python3 scripts/remosaic-reference/compare.py \
  --rust-log output/remosaic-reference/rust.log \
  --scores output/remosaic-reference/scores.csv \
  --pairs "$RAW_EDITOR_ACR_PAIRS" \
  --csv output/remosaic-reference/comparison.csv
```
