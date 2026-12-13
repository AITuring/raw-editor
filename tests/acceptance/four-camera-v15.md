# V15 统一显影与 DCP 校色验证

2026-12-13，macOS Metal，桌面完整显影，Basic SDR、16 位 sRGB。使用[原始 64 张](four-camera-raw.json)和[补充 40 张](four-camera-extra-40.json)两批 RAW，以及此前从 Photoshop 界面输出的同源 Camera Raw 18.5 参考图。本轮没有重导 Adobe 文件。两批都参与过早期调试，属于回归样本。

[显影顺序及适用范围](../../docs/color-pipeline.md#v15-统一-raw-显影和色彩管理)包括三个 DCP 选项。默认使用内置机型配置。如果用户指定 DCP，默认只校色，保留编辑器自身的显示映射。

## 分别验证兼容性、成片差异和色准

| 问题                                | 检查方法                                                                                  | 结果                                                                       |
| ----------------------------------- | ----------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| 内置显影有没有变化                  | 对照从空调整重新导出的 V15 和归档 V14 完整 TIFF 的 SHA-256                                | 104 / 104 一致，每机型 26 张                                               |
| 保存的旧 DCP 配方是否改变           | 旧程序和新程序指定 V14，四台相机各一张、每张两个 DCP                                      | 8 / 8 一致                                                                 |
| 使用 DCP 是否仍有新版降噪           | Z 6 的 DSC_4124，ISO 5000，合成双光源 DCP，核对传感器输出、增强后像素和三种风格的处理顺序 | 通过，见[真实 RAW 集成测试](../../src-tauri/src/image_loader/dcp_tests.rs) |
| 同一 DCP 与 Camera Raw 成片相差多大 | 8 张、7 种设置，按参考图的平滑中间调取样                                                  | Adobe Standard 从 V14 的 22.21 降至 V15 仅校色的 1.66，7 张有效            |
| 能否据此判定四台相机的绝对色准      | 检查带实物色卡的 RAW 对应机身                                                             | 现有三张色卡来自另外两款机身，仍需目标机身的色卡                           |

104 张内置输出全部匹配后，复用哈希相同的 V14 预览、中心裁片和统计值，按本轮方法重新计算两版对照。99 张达到取样要求，ΔE00 中位数均为 1.744343。旧版 DCP 兼容性与 V15 的校色改善分别统计。

回归分批运行。修复全局配置的缓存复用后，用最终桌面构建再导出 14 份结果，含 Z 6 的全部七种设置、其余三台机型的 Adobe Standard 仅校色和四机型的内置默认。14 份完整 TIFF 均与对应回执一致。其余样本沿用该次缓存修复前的输出。

## 同源照片与 Camera Raw 的差异

使用 Adobe Color、拍摄白平衡、曝光 0、锐化 40、色彩降噪 25、亮度降噪 0。相机风格列使用 Nikon Camera Standard 或 Sony Camera ST。V15 的「加入色彩风格」只在校色后加 LookTable，「完整风格与曲线」还会应用配置提供的曝光补偿及曲线。所有编辑器结果都保留 Basic 显示映射。

| 照片             |  ISO | V15 内置 | Adobe V14 | Adobe 仅校色 | Adobe 完整 |  相机 V14 | 相机仅校色 | 相机加风格 | 相机完整 |
| ---------------- | ---: | -------: | --------: | -----------: | ---------: | --------: | ---------: | ---------: | -------: |
| Z 6 · DSC_1050   | 2500 |     1.14 |     22.21 |         0.89 |       1.15 |     21.73 |       2.97 |       2.36 |     4.89 |
| Z 6 · DSC_4235   | 2500 |     1.64 |     14.70 |         1.85 |       2.14 |     14.08 |       3.35 |       2.32 |     4.50 |
| Z 7II · DSC_0374 | 2000 |     2.52 |     12.80 |         2.87 |       3.81 |     11.25 |       4.13 |       3.46 |     4.36 |
| Z 7II · DSC_0734 |   64 |     3.00 |     19.65 |         1.66 |       2.37 |     31.24 |       7.32 |       2.37 |    12.08 |
| α7 IV · DSC07543 | 3200 |        — |         — |            — |          — |         — |          — |          — |        — |
| α7 IV · DSC09380 | 6400 |     2.00 |     24.56 |         2.25 |       3.39 |     28.50 |       4.62 |       3.09 |     6.86 |
| α7R V · DSC06520 | 2500 |     1.20 |     24.71 |         1.52 |       2.47 |     27.97 |       3.66 |       2.48 |     4.89 |
| α7R V · DSC02557 |  160 |     1.96 |     24.91 |         1.55 |       2.32 |     28.52 |       4.35 |       2.00 |     6.03 |
| **逐张中位数**   |      | **1.96** | **22.21** |     **1.66** |   **2.37** | **27.97** |   **4.13** |   **2.37** | **4.89** |

- 每行是该照片的有效格 ΔE00 中位数，最后一行对 7 张的中位数等权汇总，计算使用未四舍五入的值。Adobe Standard 仅校色在 7 张上均优于同 DCP 的旧版处理。与 V15 内置相比，有 3 张更接近参考、4 张更远。
- 用 1200 像素长边 JPEG 在 96 × 96 网格浮点缩图。在参考图上限制亮度范围为 0.15 至 0.85、梯度幅值小于 0.04。少于 96 格不计分，DSC07543 只有 53 格。以同一选区在 D50 Lab 下计算包含明度的 ΔE00 和 P90。原有 D65 的 a*、b* 距离单独保留。部分参考使用镜头校正，未几何配准。JPEG 压缩、影调、白平衡和画面位移都会影响数字。
- 中心裁片为全尺寸显影后截取的 640 × 640 PNG。用它评估颗粒、纹理和边缘。色差下降本身不能证明降噪改善。预览与 16 位复核使用不同输入精度，统计时分别报告。

## 实拍色卡

[三张 ISO 100 RAW](colorchecker-samples.json)使用对应机型的 Adobe Standard，按拍摄白平衡显影。每组只调曝光，使 C4、D4、E4 三个灰块的有符号 ΔL\* 中位数绝对值低于 0.12。不同灰块仍有明度差。以下是 16 位 TIFF 的 24 色块 ΔE00 中位数，参考为 2014 年 11 月以后的 After.txt。色卡实际批次未知，另保留 Before.txt 的结果。

| 机型和光源                        |  内置 | 仅校色 | 加入色彩风格 | 完整风格与曲线 |
| --------------------------------- | ----: | -----: | -----------: | -------------: |
| Sony α7 II · D65 · 967.ARW        | 3.066 |  3.135 |        3.257 |          3.257 |
| Sony α7 II · 标准 A · 968.ARW     | 4.002 |  4.230 |        4.458 |          4.458 |
| Nikon COOLPIX A · 户外 · 2238.NEF | 5.299 |  5.112 |        5.141 |          5.281 |

Sony 两张的前两排曾参与内置配置拟合。Nikon 是另一机型的独立样本。COOLPIX A 仅校色时需 −0.560 EV，完整风格需 −1.822 EV 才匹配灰阶，差约 1.26 EV。固定 −0.80 EV 时完整风格的灰阶误差达到 +18.38 L\*，需留意配置曲线与 Basic 映射叠加。不能将此结果套用到 Z 6。

三张照片、四种显影设置共导出 25 次，保留 12 份最佳灰阶匹配 TIFF。两版参考共 24 组结果、576 条色块记录。每组有 1 至 3 个色块触发剪切警告，超过 1% 的采样像素至少有一通道触顶或触底。没有排除这些色块。两种对照共用[色差计算](../../scripts/color-difference.py)，并用 [Sharma、Wu 和 Dalal 的测试向量](https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/)检查边界情况。

## 复跑

使用支持 Metal 的 macOS 桌面构建，Python 需要 NumPy 和 Pillow。原始 RAW、Adobe DCP、Camera Raw 对照及完整输出只保留在本机。以下命令在仓库根目录执行，输出选择新目录。所有显影都使用独立临时设置。

```bash
cargo build --manifest-path src-tauri/Cargo.toml --bin raw-editor
profiles="/Library/Application Support/Adobe/CameraRaw/CameraProfiles"
original="$HOME/Downloads/RAW测试样片_四机型_2026-12-12"
extra="$HOME/Downloads/RAW测试样片_再补40张_2026-12-13"
python3 scripts/four-camera-dcp.py output/repeat-v15-dcp \
  --reference output/raw-v14-20261213/combined --profiles "$profiles" \
  --original "$original" --extra "$extra"
python3 scripts/dcp-colorchecker.py --source output/raw-v10-review-20261213/chart-repeat \
  --profiles "$profiles/Adobe Standard" --out output/repeat-v15-charts \
  --binary src-tauri/target/debug/raw-editor
python3 -W error tests/four-camera-detail-test.py
python3 -W error tests/raw-colorchecker-test.py
RAW_EDITOR_FOUR_CAMERA_DIR="$original" cargo test --manifest-path src-tauri/Cargo.toml \
  --lib v15_dcp_shares -- --ignored
```

可对保留完整导出的目录使用 `four-camera-dcp.py --measure-only` 或 `dcp-colorchecker.py --verify-only`。本机本轮结果在 `output/raw-v15-20261213/`。其中 `v15-receipts.csv` 逐张记录 V14 和 V15 默认输出哈希，`combined/report.html` 展示 104 张回归，`study/report.html` 及 `study/comparison.csv` 展示 DCP 对比，`color/matched/` 保留色卡数据及选中的 TIFF。56 份 DCP 对比与默认回归的临时全尺寸 TIFF 在核对后已清理。复跑这些项目需重新导出。
