# 四机型 RAW 显影实测 · 2026-12-12

本次使用 macOS Metal、桌面应用的无界面导出命令和本地第二阶段浮点改造版。基于 `e75a75d9` 的工作区，测试程序 SHA-256 为 `3a0f33f5f84c7f308e6b202f39d81089f924b86534937fdce9012742fb4cc9d0`。实拍以博物馆、书画、石刻为主，四机型没有拍摄同一受控场景。机内 JPEG 含相机风格、降噪、锐化和可能的镜头校正。本组用来观察显影行为，不能据此评价绝对色准或 Camera Raw 一致性。

## 结果

[64 张清单](four-camera-raw.json)按机型各 16 张，均为 14 位，12 张需要旋转显示。索尼 α7 IV 为无损压缩 RAW 2，α7R V 为有损压缩，尼康两机为无损压缩 NEF。原片和本地副本已逐张校验。两轮各 64 张及额外 4 张降噪试验全部通过实际解码、全尺寸导出、方向尺寸、sRGB ICC 和 RGB16 样本检查。默认输出红通道每张有 11,582 至 65,536 个不同值。不同值数量受画面和噪声影响，只用于排查 8 位扩写。

| 机型 | 正向横图尺寸 | ISO | 有效中间调样本 | 默认中间调偏差中位数 | 试验中间调偏差中位数 | 默认单张耗时中位数 |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Nikon Z 6 | 6048 × 4024 | 800–5000 | 15 | −1.29 档 | +0.03 档 | 1.50 秒 |
| Nikon Z 7 II | 8256 × 5504 | 64–4000 | 16 | −1.12 档 | +0.19 档 | 2.72 秒 |
| Sony α7 IV | 7008 × 4672 | 125–6400 | 15 | −1.18 档 | +0.14 档 | 1.88 秒 |
| Sony α7R V | 9504 × 6336 | 100–2500 | 16 | −1.17 档 | +0.14 档 | 3.47 秒 |

- 默认使用 Basic、标准风格、处理版本 2、曝光 0。试验使用处理版本 3 与曝光滑杆 +0.80。当前 [Rust 参数换算](../../src-tauri/src/image_processing/adjustment_parsing.rs) 将曝光除以 0.8，再交给着色器按 2 的幂应用增益。试验实际将线性值乘以 2，并压缩亮部。两项同时变化，不能分离各自贡献。未修改任何应用默认值。
- 64 张默认显影的整图平均编码亮度都低于机内 JPEG。按机内图选中间调，在缩小至 192 × 192 的配对网格上，选取编码亮度 15%–85% 的位置，计算线性亮度比的 log₂ 中位数。覆盖不超过 1% 的 Z 6 DSC_4702 和 α7 IV DSC08283 不参与此统计。62 张的偏差中位数从 −1.19 档变为 +0.11 档，**绝对偏差中位数从 1.19 档降至 0.16 档**。61 张更接近机内图，51 张已比机内图亮。Z 7 II DSC_8273 从 −0.61 档变成 +0.72 档，偏差反而扩大。建议分离版本和增益做单变量复测，并用未参与调参的灰卡和实景做验证。
- 默认有 8 张超过 0.1% 的像素至少一个通道触顶，试验为 0 张。Z 6 DSC_3758 从 9.168% 降到 0%，但白色灯台仍偏粉。画幅横向 75.5%–78.5%、纵向 88.5%–91.5% 区域的 8 位 RGB 中位数，机内为 (255,255,255)，默认 (255,239,255)，试验 (253,233,253)。压低峰值不能证明高光颜色或纹理已恢复。应优先排查白平衡与矩阵变换前的通道饱和信息，再定位高光重建。
- α7 IV DSC09380 的 ISO 6400 壁画、Z 6 DSC_4124 的 ISO 5000 拓片在提亮后可见彩噪。第三组只在试验参数上增加色彩降噪 35。对中心 640 × 640 裁片测水平相邻像素 R−G 之差的绝对值第 90 百分位，α7 IV 为 13→9，Z 6 为 6→4，Z 7 II DSC_7343 为 9→6，α7R V DSC06520 为 8→6。该指标也包含纹理变化，需配合裁片观察。四张样片不足以确定全局降噪默认值。

## 复跑

原片目录默认是仓库内 Git 忽略的 `src/assets/test/four-camera`，也可通过 `RAW_EDITOR_FOUR_CAMERA_DIR` 指定保留四个机型子目录的样片根目录。普通校验只需 Python 3.9 以上。显影需要可用的桌面 GPU。报告使用 ExifTool、NumPy、Pillow 及 Node.js。本次分析环境为 NumPy 1.26.4 和 Pillow 11.3.0。完整重跑请预留至少 32 GiB 空间，选择全新输出目录。已中断的同配置运行可加 `--resume`，脚本会核对输入和输出哈希。

```bash
python3 scripts/four-camera-raw.py
cargo build --manifest-path src-tauri/Cargo.toml --bin raw-editor
out=output/four-camera-replay
mkdir -p "$out/trial" "$out/nr"
printf '%s\n' '{"processVersion":3,"exposure":0.8}' > "$out/trial/recipe.json"
printf '%s\n' '{"processVersion":3,"exposure":0.8,"colorNoiseReduction":35}' > "$out/nr/recipe.json"
python3 scripts/four-camera-raw.py --out "$out"
python3 scripts/four-camera-raw.py --out "$out/trial" --adjustments "$out/trial/recipe.json"
python3 scripts/four-camera-report.py "$out"
python3 scripts/four-camera-report.py "$out/trial"
python3 scripts/four-camera-raw.py --out "$out/nr" --adjustments "$out/nr/recipe.json" --only Nikon_Z6-DSC_4124 Sony_A7IV-DSC09380 Nikon_Z7II-DSC_7343 Sony_A7RV-DSC06520
python3 scripts/four-camera-report.py "$out/nr" --only Nikon_Z6-DSC_4124 Sony_A7IV-DSC09380 Nikon_Z7II-DSC_7343 Sony_A7RV-DSC06520
node scripts/four-camera-compare.mjs "$out"
```

打开输出目录的 `report.html`，可筛选相机、按暗部或高光排序、查看中心裁片和降噪对照。报告使用相对路径，分享时需保留三组 `pairs` 子目录及 CSV。时间含每张重新启动应用的开销，受缓存与并发负载影响。报告中的亮度和中间调来自缩图，位深、色阶和触顶比例来自完整 16 位 TIFF。没有启用自定义 DCP。

通用场景另登记 4 项，包括户外树荫人物、高 ISO 暗场、高饱和红色展柜、金属高反差边缘。指标只能覆盖实际场景，金属样片不代表树枝逆光。指定过曝量的天空、明确钨丝灯或混合照明、24 色卡以及 60MP 无损或未压缩样片继续待补。以下命令运行独立 CPU 近似显影检查。

```bash
RAW_EDITOR_GENERAL_DATASET_DIR="$PWD/src/assets/test/four-camera" npm run general-raw:regression -- --out output/general-raw
```

若需要复用已构建的独立 CLI，可另设 `RAW_EDITOR_GENERAL_CLI_BIN` 指向 `raw_editor_cli` 的绝对路径。
