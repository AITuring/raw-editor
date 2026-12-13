# V17 AI RAW 降噪验证

2026-12-13，macOS，桌面版完整显影。V17 在去马赛克之前加入一个本地训练的残差网络，同时调整插值后的亮度降噪。新照片默认使用 V17。对照旧照片时，可在「校准」中切换版本 16 和版本 17，保留相同的 DCP、白平衡、曝光、锐化和影调设置，等完整解码完成再看 100% 裁片。[显影顺序及回退条件](../../docs/color-pipeline.md#v17-ai-raw-降噪)列出适用范围。

**高感暗部纹理有所改善，粗颗粒仍有差距。** 在 ISO 2500 至 6400 的 17 张实拍中，11 张具备足够的暗部纹理，其中 9 张的纹理反差更接近 Camera Raw。平坦暗部的细颗粒、色斑差距中位数缩小，但两项逐张改善的数量都未过半。粗颗粒差距中位数略有增加。这里的参考是 Camera Raw 的常规显影，亮度降噪设为 0，未启用 Adobe 的 AI 降噪。

## 四机实拍

[原始 64 张](four-camera-raw.json)和[追加 40 张](four-camera-extra-40.json)包含 Nikon Z 6、Z 7II、Sony α7 IV、α7R V 各 26 张。模型训练只用了合成数据。两批实拍均用于选择融合与纹理恢复强度，不能视为盲测。最终构建使用空配方，逐张核对源文件、导出程序、输出回执、位深和尺寸，与归档的 V16 和同源 Camera Raw 18.5 输出进行对照。

- 参考使用 Adobe Color、拍摄白平衡、曝光 0、锐化 40、亮度降噪 0、色彩降噪 25。57 张启用了镜头配置文件。未做局部几何配准，细节差距可能含取景偏移。
- 三组都从全尺寸 16 位 sRGB TIFF 取中心 640 × 640 像素，转成 8 位 PNG 进行[分块测量](../../scripts/four-camera-acr.py)。只用 Camera Raw 和 V16 选区。两者在 16 × 16 块内平均亮度均在 6 至 64，方向一致性均低于 0.60。平坦区要求 4 × 4 池化后亮度标准差不超过 4。纹理区要求该标准差为 6 至 24，半分辨率亮度梯度能量均至少为 16，梯度相关性至少为 0.60。每类至少 4 块才计分。
- 细颗粒取原始亮度与 2 × 2 均值的差，粗颗粒取 4 × 4 与 8 × 8 均值的差，色斑取相同粗尺度的红绿、蓝绿色差信号。三项均报告均方根。纹理反差把局部亮度归一化后的半分辨率梯度投影到参考梯度上，参考为 100%。无关的噪声不能直接当成纹理。
- 各项先在每张照片内取均值，再跨照片取中位数。差距先逐块取与参考的绝对差，避免过强和过弱相互抵消。下表的数值和差距分别汇总，不能用前三列的中位数相减来计算后两列。

| ISO 2500 至 6400 | 有效 | Camera Raw |    V16 |    V17 |       V16 差距 |       V17 差距 | 更近 / 持平 / 更远 |
| ---------------- | ---: | ---------: | -----: | -----: | -------------: | -------------: | -----------------: |
| 暗部细颗粒       |   16 |     2.6569 | 2.8025 | 2.7370 |         0.3784 |         0.3423 |          7 / 0 / 9 |
| 暗部粗颗粒       |   16 |     2.0604 | 2.0637 | 2.0555 |         0.3101 |         0.3216 |          8 / 0 / 8 |
| 暗部色斑         |   16 |     0.3975 | 0.3528 | 0.3300 |         0.1632 |         0.1485 |         6 / 0 / 10 |
| 暗部纹理反差     |   11 |       100% | 82.26% | 83.01% | 17.79 个百分点 | 17.06 个百分点 |          9 / 0 / 2 |

Z 6 的 DSC_4124（ISO 5000）暗部纹理反差差距缩小约 1.95 个百分点。两张退步样片是 α7 IV 的 DSC09380（ISO 6400）和 α7R V 的 DSC06520（ISO 2500），差距分别增加 0.58 和 1.62 个百分点。前者在原尺寸仍有成团颗粒。整块中心裁片含边缘与亮部，高感组整个裁片的粗颗粒指标差距从 0.2281 增至 0.2548，仅 2 / 17 张更接近参考。

### 哪些机型获益

将 ISO 2000 的 17 张也计入后，34 张触发降噪，30 张有足够平坦暗部，22 张有足够暗部纹理。纹理反差与参考的差距中位数从 14.66 降至 13.26 个百分点。18 张的差距缩小，其中 17 张来自 Z 6。其余三台机身合计只有 5 张能评估纹理，结果不足以推断普遍改善。

| 机型  | ISO 超过 1600 | 纹理有效 | 纹理更近 | 平坦区有效 | 细颗粒更近 | 粗颗粒更近 | 色斑更近 |
| ----- | ------------: | -------: | -------: | ---------: | ---------: | ---------: | -------: |
| Z 6   |            18 |       17 |       17 |         16 |          9 |          9 |        5 |
| Z 7II |             5 |        1 |        0 |          4 |          0 |          1 |        4 |
| α7 IV |            10 |        3 |        1 |          9 |          7 |          7 |        2 |
| α7R V |             1 |        1 |        0 |          1 |          0 |          0 |        1 |

Z 6 的暗部纹理反差差距从 14.45 降到 13.14 个百分点。平坦暗部的色斑差距从 0.1173 增到 0.1195，只有 5 / 16 张更接近参考。色斑强度与色卡色准是不同的问题。

### 曝光、色彩与边缘

104 张完整 TIFF 中，ISO 不超过 1600 的 70 张与 V16 的 SHA-256 全部一致，超出阈值的 34 张全部变化。普通实拍保留原片哈希、输出回执、缩览和裁片，测量后清理临时 TIFF。下表的整幅曝光和色彩使用 JPEG 缩览，与参考成片比较。方向边缘和高光采用[与 V16 相同的分块测量方法](four-camera-v16.md)，固定参考和 V16 选区。

| 指标                         | 有效 | V16 差距中位数 | V17 差距中位数 | 更近 / 持平 / 更远 |
| ---------------------------- | ---: | -------------: | -------------: | -----------------: |
| 全组中间调曝光绝对差（档）   |  102 |         0.0925 |         0.0925 |         4 / 91 / 7 |
| 全组预览 ΔE00                |   99 |         1.7691 |         1.7691 |       10 / 67 / 22 |
| ISO 超过 1600 的预览 ΔE00    |   32 |         1.6012 |         1.5934 |        10 / 0 / 22 |
| ISO 超过 1600 的边缘亮度梯度 |   29 |         1.5552 |         1.5448 |        13 / 0 / 16 |
| ISO 超过 1600 的边缘色度起伏 |   29 |         0.2286 |         0.2316 |        11 / 0 / 18 |
| ISO 超过 1600 的亮部亮度跳变 |   11 |         6.6720 |         6.6938 |          3 / 0 / 8 |
| ISO 超过 1600 的亮部色度跳变 |   11 |         2.5158 |         2.4921 |          4 / 1 / 6 |

ISO 超过 1600 的 Z 6 有 17 张能评价缩览色差，其中 12 张 ΔE00 增加。所有机型的单张缩览 ΔE00 变化绝对值均小于 0.024。细小差异可能受 JPEG 量化、镜头配置和选区影响，不能据此判断机型的绝对色准。

## 模型与已知目标测试

[训练脚本](../../scripts/train-bayer-denoise.py)用种子 174103 生成平坦面、斜坡、阶跃边缘、细线、周期纹理和混合纹理，叠加泊松散粒噪声和高斯读出噪声，实际散粒方差系数在估计值的 70% 至 130% 之间变化。共 5600 批，每批 1024 个 5 × 5 同相位样本。24 → 16 → 8 → 1 的网络无偏置，共 520 个权重。运行时内嵌[权重文件](../../src-tauri/src/raw_processing/bayer/neural/v17.json)。本机 NumPy 1.26.4 单线程复训得到逐字节相同的 JSON，小端 float32 权重 SHA-256 为 `beaf7958c4df5badd6d895a804688ee03845d64b848992f4daf59144f94c607a`。不同线性代数库的浮点舍入可能有差异。

用独立种子 174104 生成 65,536 个样本，比较按噪声标准差归一化的中心点 RMSE。这里单测未经传统算法混合的预测器，不能把降幅直接用于描述成片。

| 合成信号 |  输入 | 网络预测后 |
| -------- | ----: | ---------: |
| 平坦     | 0.971 |      0.300 |
| 斜坡     | 0.954 |      0.379 |
| 阶跃     | 0.922 |      0.521 |
| 细线     | 0.946 |      0.591 |
| 周期     | 0.963 |      0.631 |
| 混合     | 0.949 |      0.814 |

[模拟加噪测试](../../src-tauri/src/raw_processing/bayer/neural/tests.rs)另取 42 张 ISO 不超过 400 的 Camera Raw 中心裁片，逆 sRGB 后按 RGGB 重新采样。用固定白平衡增益 1.9、1、1.55 和 Z 6 噪声参数，在 ISO 2500 与 6400 各加噪一次。用种子 712381 对每点累加 12 个独立均匀随机数近似正态噪声，再按信号相关标准差缩放。V16、V17 使用相同的带噪输入，执行传感器预滤波、方向去马赛克、白平衡与 RGB 增强，去掉四边各 24 像素后，对线性 RGB 计算 RMSE。跳过色彩映射和影调曲线。目标源于已经显影的低感照片，不能替代同场景高低感配对 RAW。

| 模拟 ISO | 样本 | RMSE 下降 | V16 中位数 | V17 中位数 | 逐样本相对变化中位数 |
| -------- | ---: | --------: | ---------: | ---------: | -------------------: |
| 2500     |   42 |        40 |   0.009525 |   0.009461 |               −0.76% |
| 6400     |   42 |        41 |   0.012862 |   0.012544 |               −1.81% |
| 合计     |   84 |        81 |   0.011863 |   0.011569 |               −1.12% |

各样本相对变化按 `V17 / V16 − 1` 计算，再取中位数。三次退步分别为 DSC02993 的 ISO 6400（+0.103%）、DSC08355 的 ISO 2500（+0.368%）和 DSC01950 的 ISO 2500（+0.004%）。目标裁片来自 α7R V 23 张、Z 7II 12 张和 α7 IV 7 张，不含 Z 6。所有合成噪声使用相同的 Z 6 参数，不能据此判定某款相机的真实传感器误差。

独立的四机型斜线测试使用 ISO 2500 至 12800，预滤波后传感器 RMSE 相对 V16 下降 7.1% 至 11.4%。最弱的斜线响应出现在模拟 α7R V 的 ISO 12800，从 0.961 降至 0.928。另一组在四个方向、三种周期下经过插值及 RGB 增强的测试中，平坦区 RMSE 在 ISO 2500 和 6400 分别下降 3.8% 和 4.4%，纹理区分别下降 0.3% 和 1.0%。该组的纹理响应仍高于目标，不能把增强反差全部当作细节恢复。

## 兼容性与验证

三张既有 ISO 100 实拍色卡（Sony ILCE-7M2 两张、Nikon Coolpix A 一张）各运行内置、Adobe Standard 仅校色、LookTable 和完整风格，25 次曝光试算后保留 12 份 TIFF。12 份与 V16 完整 SHA-256 一致。按 Before 和 After 两套参考复核的 24 组分数、576 次色块测量已完成，24 组汇总与 V16 一致。这覆盖低感色彩回归，无法代表四台目标机身的高感色准。

使用 Z 6 的 DSC_4124 和合成双光源 DCP 验证 V15、V16、V17 传感器处理和 RGB 增强的先后顺序。仅校色、LookTable、完整风格均与分步计算结果一致。快速预览独立验证风格顺序。跨段推理测试确认实际使用了 Metal，CPU 与 Metal 的最大绝对差为 7.45 × 10⁻⁹。这个误差只描述测试输入的预滤波结果，不能保证不同 GPU 导出文件逐字节相同。

本次桌面构建 SHA-256 为 `699ec1539505534372a1e360935eb0893943453c189ab4dc6633b0951dd79d87`。Rust 全库常规测试通过 1272 项，0 项失败，61 项标记为忽略。显影专项筛选通过 168 项，另通过 1 项 Metal 一致性、1 项模拟加噪、3 项真实 RAW 的 DCP 顺序、8 项 GPU、3 项 CLI 及 6 项桌面导出测试。28 项 Python 评价测试、5 项前端默认值与缓存测试、类型检查、lint、前端构建和 28 项项目检查均通过。12 个语言包都有 V17 选项，运行时与语言解析检查通过。全库国际化提取检查仍有既有缺项和排序差异，移除 V17 相关文本的对照得到相同诊断。未进行桌面界面的人工点击验收。

四机型各选一张高感 RAW，分别用内置配置、Adobe Standard 仅校色、相机配置色彩风格和相机配置完整风格锁定 V16。新构建的 16 份输出与旧回执 SHA-256 全部一致。再检查 V17 的 12 份外部 DCP 输出，全部为 16 位，均与 V16 有差别。相对 Camera Raw 的缩览 ΔE00 变化绝对值最大为 0.03132。对照网页经 Node 模拟 DOM 验证 624 个图片链接、100 组常规筛选、1500 组色差筛选与排序、45 组细节筛选。

## 复跑

在项目根目录执行。需要项目 Rust 工具链、Python 3、NumPy、Pillow、ExifTool、本地样片和已归档的 V16 与 Camera Raw 参考。桌面导出、Metal 与真实 DCP 测试在 macOS 上执行。训练脚本的 `--out` 只写新文件，复核现有模型仅需 `--verify`。完整实拍复跑默认保留 TIFF，请为输出预留空间。

```bash
prev=output/raw-v16-final-20261213
out=output/repeat-v17
mkdir -p "$out"
export RAW_EDITOR_FOUR_CAMERA_DIR="$HOME/Downloads/RAW测试样片_四机型_2026-12-12"
extra="$HOME/Downloads/RAW测试样片_再补40张_2026-12-13"
export RAW_EDITOR_ACR_PAIRS="$PWD/$prev/combined/acr/pairs"

python3 scripts/train-bayer-denoise.py --verify src-tauri/src/raw_processing/bayer/neural/v17.json
OPENBLAS_NUM_THREADS=1 python3 scripts/train-bayer-denoise.py --out "$out/weights.json"
(cd src-tauri && cargo build --bin raw-editor)
(cd src-tauri && cargo test --lib v17_ -- --nocapture)
(cd src-tauri && cargo test --lib v17_metal_matches_cpu_across_bands -- --ignored --nocapture)
(cd src-tauri && cargo test --lib v17_noisy_remosaic -- --ignored --nocapture)
(cd src-tauri && cargo test --lib dcp_shares_the_sensor -- --ignored --test-threads=1)
python3 -Werror tests/four-camera-detail-test.py
python3 -Werror tests/raw-colorchecker-test.py
node --test tests/raw-defaults.test.mjs

repeat_v17() {
  part=$1
  root=$2
  shift 2
  mkdir -p "$out/$part"
  cp -R "$prev/$part/acr" "$out/$part/acr"
  python3 scripts/four-camera-raw.py --fresh --root "$root" --out "$out/$part/trial" "$@"
  python3 scripts/four-camera-report.py "$out/$part/trial" --root "$root" "$@"
  python3 scripts/four-camera-acr.py "$out/$part" --baseline "$prev/$part/trial" --root "$root" "$@"
}
repeat_v17 original "$RAW_EDITOR_FOUR_CAMERA_DIR"
repeat_v17 extra "$extra" --extra
python3 scripts/four-camera-acr.py "$out/combined" --combine "$out/original" "$out/extra"
python3 scripts/dcp-colorchecker.py --source output/raw-v10-review-20261213/chart-repeat \
  --profiles "/Library/Application Support/Adobe/CameraRaw/CameraProfiles/Adobe Standard" \
  --binary src-tauri/target/debug/raw-editor --process-version 17 --out "$out/charts"
```

本机结果位于 `output/raw-v17-20261213/final/`。打开 `combined/report.html`，切到中心细节，选择「暗部纹理区 · 相对反差」和「差距增大」查看退步样片。`combined/shadow-summary.csv` 按 ISO 与机型汇总，`combined/detail.csv` 是逐张明细，`combined/summary.csv` 包括分机型与整图指标，`combined/provenance.csv` 保留原片和两版输出的哈希。`noisy.csv` 是模拟加噪逐片结果，`profiles/verification.csv` 和 `charts/comparison.csv` 记录 DCP 与色卡对照。样片、Adobe 配置文件和生成的对照图不随代码提交。
