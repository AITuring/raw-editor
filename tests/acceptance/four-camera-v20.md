# V20 多尺度 Bayer 降噪对照

2026-12-13，macOS，桌面完整显影，内置色彩，Basic，sRGB 16 位 TIFF。**V19 仍为默认。** 在「校准」中手动切到「版本 20（高感 AI 降噪，实验）」，等完整解码结束，用 100% 放大比较。V20 的暗部纹理反差和颗粒聚集度分布有所改善，但边缘梯度与参考的偏差在 29 张可测照片中有 23 张增大。已有配方不自动升级。

## 怎么测

沿用[首批 64 张](four-camera-raw.json)和[补充 40 张](four-camera-extra-40.json)，四台机身各 26 张。参考沿用同源 Camera Raw 18.5，Adobe Color、拍摄白平衡、曝光 0、锐化 40、亮度降噪 0、色彩降噪 25。未使用 Adobe AI 降噪。57 张参考启用镜头配置，中心裁片未做局部配准。

网络只用合成数据训练。开发时用首批 22 张 ISO 高于 1600 的照片试选混合参数，另用两批的低感中心裁片做模拟。补充组 12 张高感未参与这轮实拍参数筛选。两批都曾用于前几个版本的开发，仍需新场景独立验证。

从三份 TIFF 各取中心 640 × 640 原尺寸裁片，转 8 位 PNG，按 16 × 16 分块。由 Camera Raw 与 V19 决定哪些块参与计算，两个版本共用选区，每张每类少于 4 块记为缺测。上轮用 V18 选区，所以 V19 数值须重算，不能直接与[上轮表格](four-camera-v19.md)拼接。详见[测量脚本](../../scripts/four-camera-acr.py)。

- **纹理反差**看局部亮度归一化后，半分辨率梯度投影相对参考的百分比，目标为 100%。它会受锐化和配准误差影响。
- **聚集度**看每个暗部平坦块内，最集中的 8 × 8 窗口占全块粗颗粒能量的比例。W1 为同一照片内排序后逐名次平均绝对差。强聚集图块占比只统计聚集度严格超过 75% 的块。另算同位置聚集度差，保留空间误差。
- **误差统计**先对每张图算与参考的绝对差，再取有效照片的中位数。下表越小越接近参考，比例项以百分点计。更近、持平和更远按逐张误差变化统计。不同照片权重相同，缺测不计入分母。参考显影风格的相似程度不代表场景真实还原度。

## ISO 高于 1600 的 34 张

| 指标           | 有效 | V19 差距 | V20 差距 | 更近 / 持平 / 更远 |
| -------------- | ---: | -------: | -------: | -----------------: |
| 暗部纹理反差   |   22 |  11.4223 |  11.0194 |         20 / 0 / 2 |
| 聚集度分布 W1  |   30 |   1.1655 |   1.0980 |         21 / 0 / 9 |
| 强聚集图块占比 |   30 |   1.4315 |   1.1128 |         9 / 15 / 6 |
| 同位置聚集度   |   30 |   9.7971 |   9.7894 |        19 / 0 / 11 |
| 粗颗粒能量占比 |   30 |   6.7543 |   6.7740 |        14 / 0 / 16 |
| 细颗粒强度     |   30 |   0.3951 |   0.3954 |        10 / 0 / 20 |
| 粗颗粒强度     |   30 |   0.3095 |   0.3128 |        13 / 0 / 17 |
| 色斑强度       |   30 |   0.1429 |   0.1446 |        10 / 0 / 20 |
| 边缘亮度梯度   |   29 |   1.4854 |   1.4889 |         6 / 0 / 23 |
| 边缘色度起伏   |   29 |   0.2346 |   0.2315 |        15 / 0 / 14 |
| 高光亮度过渡   |   11 |   6.2570 |   6.2479 |          7 / 1 / 3 |
| 高光色度       |   11 |   2.2223 |   2.2583 |          2 / 0 / 9 |

共有 4791 个暗部纹理块和 10915 个暗部平坦块。合计强聚集块由 563 个减少到 543 个，参考为 484 个。汇总块数会给平坦面积更大的照片更高权重。补充组单列时，纹理 8/8、分布 8/11、边缘梯度 2/10 更近。该组边缘梯度差距 P90 由 3.1056 增至 3.1296。

| 机身        | 高于 ISO 1600 | 纹理更近 / 有效 | W1 更近 / 有效 | 边缘梯度更近 / 有效 |
| ----------- | ------------: | --------------: | -------------: | ------------------: |
| Nikon Z 6   |            18 |         16 / 17 |        13 / 16 |              1 / 18 |
| Nikon Z 7II |             5 |           1 / 1 |          2 / 4 |               0 / 1 |
| Sony α7 IV  |            10 |           2 / 3 |          5 / 9 |               4 / 9 |
| Sony α7R V  |             1 |           1 / 1 |          1 / 1 |               1 / 1 |

尾部表现仍不稳定。纹理差距 P90 从 22.2592 降至 21.7708 个百分点，W1 的 P90 却从 3.0785 增至 3.2761。边缘梯度的逐张差值中位数为 +0.00723，其 P90 并未明显恶化。

**优先复查 Z 6 边缘。** 从逐图平均梯度看，Z 6 有 17/18 张在 V20 中升高，超过参考的照片从 14 张增加到 15 张。反过来，α7 IV 的 9 张可测照片中，仍有 5 张低于参考。应先分离已有的过强边缘和局部细节不足，不能据此统一下调锐化。

Z 6 占 22 张纹理样本中的 17 张，α7R V 仅有一张高感实拍，不能把总体结果推广到四台相机。下一轮将网络和后处理分开开关，在独立场景测试增益与副作用。

## 其中 ISO 2500 至 6400 的 17 张

| 指标           | 有效 | V19 差距 | V20 差距 | 更近 / 持平 / 更远 |
| -------------- | ---: | -------: | -------: | -----------------: |
| 暗部纹理反差   |   11 |  13.9914 |  13.3072 |         10 / 0 / 1 |
| 聚集度分布 W1  |   16 |   1.3330 |   1.1223 |         12 / 0 / 4 |
| 强聚集图块占比 |   16 |   1.8141 |   0.9966 |          6 / 9 / 1 |
| 同位置聚集度   |   16 |   9.6617 |   9.7421 |         11 / 0 / 5 |
| 粗颗粒能量占比 |   16 |   6.6320 |   6.7740 |         5 / 0 / 11 |
| 色斑强度       |   16 |   0.1429 |   0.1446 |         5 / 0 / 11 |
| 边缘亮度梯度   |   15 |   1.6510 |   1.6855 |         3 / 0 / 12 |

2688 个纹理块，逐张纹理反差中位数由参考的 86.25% 升到 87.05%。4127 个平坦块中强聚集块为 233 → 219，参考 185。颗粒空间分布有所接近，但粗颗粒能量占比和色斑强度的差距都有增大。

### 建议逐张查看

- **Z 6 DSC_4124，ISO 5000**。纹理差距缩小 1.368 个百分点，但 W1 增大 0.212，强聚集占比差距增大 0.655 个百分点。DSC_6028 的边缘梯度差距增幅最大，1.1652 → 1.2513。
- **α7 IV DSC09380，ISO 6400**。纹理差距从 20.0807 增至 20.1985，W1 仍有 9.8672 个百分点。DSC07543 的色斑、粗颗粒能量占比差距最大。DSC04011 未测到足够暗部纹理块，不应计作持平。
- **Z 7II DSC_7343，ISO 4000**。W1 差距增幅最大，2.9399 → 3.2183。此图没有足够的边缘或暗部纹理样本。

## 网络和模拟验证

[实现与回退](../../docs/color-pipeline.md#v20-高感-ai-降噪实验)采用 32 → 16 → 8 → 1 的多尺度同相预测器。[训练](../../scripts/train-bayer-multiscale.py)固定种子 207031，从 V17 开始训练 4800 批，每批 768 个合成样本。重新训练 V17 与 V20 分别得到与仓库逐字节相同的权重文件。V20 的 648 个小端 float32 参数 SHA-256 为 `23ec38460fa3b44cf27fe945c7da02d72434b775999361630b1060650e8f30ca`。

独立合成测试中，每种噪声各 65536 个样本。单点预测归一化 RMSE 在独立噪声下由 0.55792 降至 0.54415，叠加 0.35 倍相关噪声后由 0.61364 降至 0.59514。两组交叉纹理均有轻微退步。Metal 与 CPU 的分条对照最大绝对差约 1.49 × 10⁻⁸。

另用两批 ISO ≤ 400 的 42 张参考中心裁片模拟 RGGB，按机型加入 ISO 2500 和 6400 噪声，比较中心 592 × 592 的线性 RGB RMSE。Sony 另加 0.20 倍标准差的相关噪声作为压力测试。没有低感 Z 6，该模拟无法验证 Z 6。复现 V19 的 84 组误差后，V20 有 57 组降低。逐组相对变化中位数为 −0.0699%，其中 ISO 2500 为 −0.0198%，6400 为 −0.3245%。最差的 α7R V DSC02993 在模拟 ISO 6400 增加 0.9064%。合成结果不能替代实拍高低感配对。

## 色彩与回放兼容性

104 张原片逐一核对 SHA-256、输出尺寸、ICC 和显影版本。70 张 ISO ≤ 1600 的 TIFF 与 V19 逐字节一致，34 张 ISO > 1600 均有变化。对照页 624 幅图像的链接、筛选和排序已核查，并在 1440 和 600 像素宽度测试双图、三图、同步 2× 放大、平移和复位。这只覆盖本机对照页，不代表编辑器桌面交互验收。

- **内置色彩**。长边不超过 1200 像素的 JPEG 预览中，99 张可测照片对 Camera Raw 的 ΔE00 中位数维持 1.7691，102 张中间调绝对偏差中位数维持 0.0925 EV。高于 ISO 1600 的 32 张有效照片中，ΔE00 中位数 1.6125 → 1.5895，19 张差距缩小，13 张增大，逐张差值中位数只有 −0.00048。不能据此断言色准改善。
- **外接 DCP**。四台机身各选一张高感 RAW，测内置、Adobe 校准、LookTable 和完整相机风格。指定 V19 的 16 次导出与历史 TIFF 哈希一致。切至 V20 后，12 次外接配置均改变像素，预览 ΔE00 仅 3 次降低，逐次差值中位数 +0.00493。最大增幅出现在 Z 6 DSC_1050 的完整相机风格，4.9226 → 4.9946。这些组合复用了同四张照片。
- **低感色卡**。Sony α7 II 和 Nikon Coolpix A 的三张 ISO 100 实拍，四种配置试算 25 次，选出 12 份 TIFF。与 V19 比，TIFF 哈希、Before 和 After 两套参考的 24 组结果、576 次色块测量均相同。四台目标机身仍缺高感及受控双光源色卡。
- **其他场景复现性**。另取两批清单以外的 Z 7II DSC_0973、DSC_5354、DSC_6757，在 2 和 5 个 Rayon 线程下分别导出 8256 × 5504 的 16 位 sRGB TIFF，三对文件 SHA-256 分别一致。这三张没有 Camera Raw 参考，不计入画质评分。
- **构建范围**。104 张对照用固定的 V20 测试构建。之后修正了小尺寸帧回退、Linear DNG 精度及代码检查问题。最终构建按相同 V20 配方重跑 α7 IV DSC09380、α7R V DSC06520、Z 6 DSC_1050、Z 7II DSC_0374 和低感 α7R V DSC08615，五份 TIFF 与首轮一致。未在最终构建上重复其余 99 张。

| 构建         | 桌面程序 SHA-256                                                   |
| ------------ | ------------------------------------------------------------------ |
| V19 存档     | `c5939f22c368ef4639990278a40f2b06aaeb359e40164fe9d494f19ad4afc675` |
| V20 全批     | `fc496413406a2b1aa89d6ffb6cce99c3791514e58606909332d9884c2615615f` |
| V20 最终复测 | `79629b5641b26cf5aedc680a0fdba9120be9af15e8a0d218a287d005622f05f2` |

## 复跑

从项目根目录执行。需要 macOS、Metal、项目 Rust 工具链、Python 3、Pillow、NumPy、ExifTool、本地样片、DCP 配置、V19 和 Camera Raw 存档。完整复跑会保留实拍 TIFF，使用新的输出目录并预留空间。

```bash
prev=output/raw-v19-20261213/final
out=output/repeat-v20
mkdir -p "$out"
echo '{"processVersion":20}' > "$out/v20.json"
export RAW_EDITOR_FOUR_CAMERA_DIR="$HOME/Downloads/RAW测试样片_四机型_2026-12-12"
export RAW_EDITOR_EXTRA_DIR="$HOME/Downloads/RAW测试样片_再补40张_2026-12-13"
export RAW_EDITOR_ACR_PAIRS="$PWD/$prev/combined/acr/pairs"

(cd src-tauri && cargo build --bin raw-editor)
(cd src-tauri && cargo test --lib v20_ -- --include-ignored --nocapture --test-threads=1)
(cd src-tauri && cargo test --lib dcp_shares_the_sensor -- --ignored --test-threads=1)
python3 scripts/train-bayer-multiscale.py --verify src-tauri/src/raw_processing/bayer/neural/v20.json
python3 -Werror tests/bayer-multiscale-test.py
python3 -Werror tests/four-camera-detail-test.py
python3 -Werror tests/raw-colorchecker-test.py
node --test tests/raw-defaults.test.mjs

repeat_v20() {
  part=$1
  root=$2
  shift 2
  mkdir -p "$out/$part"
  cp -R "$prev/$part/acr" "$out/$part/acr"
  python3 scripts/four-camera-raw.py --fresh --adjustments "$out/v20.json" --root "$root" --out "$out/$part/trial" "$@"
  python3 scripts/four-camera-report.py "$out/$part/trial" --root "$root" "$@"
  python3 scripts/four-camera-acr.py "$out/$part" --baseline "$prev/$part/trial" --root "$root" "$@"
}
repeat_v20 original "$RAW_EDITOR_FOUR_CAMERA_DIR"
repeat_v20 extra "$RAW_EDITOR_EXTRA_DIR" --extra
python3 scripts/four-camera-acr.py "$out/combined" --combine "$out/original" "$out/extra"
python3 scripts/four-camera-grain.py "$out/combined"
python3 scripts/four-camera-review.py "$out/combined"
python3 scripts/dcp-colorchecker.py --source output/raw-v10-review-20261213/chart-repeat \
  --profiles "/Library/Application Support/Adobe/CameraRaw/CameraProfiles/Adobe Standard" \
  --binary src-tauri/target/debug/raw-editor --process-version 20 --out "$out/charts"
```

## 本机数据

在 `output/raw-v20-20261213/final/combined/report.html` 选择 ISO、机型和「差距增大」，切换暗部纹理、粗颗粒聚集或边缘亮度梯度。点击同步放大后可用两个滑杆移动三张对照裁片。图像以缩略图和原尺寸裁片的形式保留，实拍 TIFF 在测量并核对 SHA-256 后释放。原始照片、Adobe 文件和输出目录不随代码提交。

- `combined/provenance.csv` 记录源文件、二进制和 TIFF 哈希。`combined/paired-review.csv` 由[逐张统计脚本](../../scripts/four-camera-review.py)生成，可查机型、样片批次、缺测数、中位数、P90 和退步最大的文件。逐张变化中位数小于零表示更近，它与两组中位数之差通常不同。对纹理和边缘，另列每张图的区域均值减去参考均值后的中位数（`signedMedian`）、高于参考的张数（`aboveReference`）和新版区域均值升高的张数（`meanIncreased`）。这些列只看方向，不能替代逐块求绝对差。
- `combined/detail.csv` 和 `combined/grain.csv` 用于核对中心裁片原始读数。`counts.csv` 记录有效照片数、图块数与强聚集块数。`noisy.csv` 保留 84 组模拟误差。
- `profiles/verification.csv`、`charts/comparison.csv` 和 `replay.csv` 分别记录相机配置、色卡和最终构建复测结果。
