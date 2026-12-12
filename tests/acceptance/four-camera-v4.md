# 四机型 RAW 默认曝光与基础影调实测 · 2026-12-12

桌面 Metal 渲染，基于第二阶段 `f2c8a79c` 的工作区，显影程序 SHA-256 为 `f163292847a77319e6ffef3daae6631f14220cc2ca394ee10e943a6b2c2ec8fc`。使用[同一批 64 张原片](four-camera-raw.json)和[基线测量方法](four-camera-baseline.md)。同一个程序分别渲染 V2、空参数默认值、单独加曝光和前端完整默认参数。降噪、锐化及机型配置不做额外调整。[V4 公式与旧版兼容规则](../../docs/color-pipeline.md#raw-的默认曝光和影调)适用于 Basic SDR RAW。

## 中间调与高光

以机内 JPEG 编码亮度在 15%–85% 的位置为样本，逐图计算线性亮度之比的 log₂ 中位数。正值表示显影结果较亮。下表的绝对偏差先对每张照片的偏差取绝对值，再跨照片取中位数，单位为档。

| 机型         | 有效张数 | V2 偏差 | V4 偏差 | V2 绝对偏差 | V4 绝对偏差 |
| ------------ | -------: | ------: | ------: | ----------: | ----------: |
| Nikon Z 6    |       15 |  −1.286 |  −0.103 |       1.286 |       0.103 |
| Nikon Z 7 II |       16 |  −1.123 |  +0.105 |       1.123 |       0.106 |
| Sony α7 IV   |       15 |  −1.177 |  −0.051 |       1.177 |       0.114 |
| Sony α7R V   |       16 |  −1.171 |  −0.012 |       1.171 |       0.061 |
| 总体         |       62 |  −1.186 |  −0.032 |       1.186 |       0.093 |

- 62 张的中间调都更接近机内图。绝对偏差第 90 百分位从 1.335 降至 0.317 档。Z 6 DSC_4702、α7 IV DSC08283 的中间调覆盖不超过 1%，两张保留在整图和高光统计中。
- 全部 64 张的整图平均编码亮度与机内图之差的绝对值中位数从 22.83 降至 2.02，亮度第 99 百分位的对应误差从 46.97 降至 6.52，均按 0–255 计。超过 0.1% 像素有通道触顶的照片从 8 张降到 0 张。V4 完整 TIFF 的红通道有 16,504–63,430 个不同值。
- 两组各 64 张通过尺寸、方向、16 位 RGB 和 sRGB ICC 检查。V2 导出的 64 个 SHA-256 与第二阶段相同。另按四台机型各选一张，用前端 `normalizeLoadedAdjustments({})` 的完整结果导出，Z 6 DSC_3758、Z 7 II DSC_1626、α7 IV DSC09676、α7R V DSC00084 的文件哈希均与空参数相同。

补完星级和批量编辑的版本处理后，最终构建的 SHA-256 为 `ee303bafe28452148054d39bbee047dbb75f2381a2575dcbb55b69fa20fc9278`。将上述四张复制到临时目录，直接导出，不传任何参数文件，四张均与 V4 空参数结果逐字节相同。另测 Z 6 DSC_3758，只有星级 4 的记录与 V4 匹配，未标版本且曝光为 0 的旧编辑与 V2 匹配。

## 单独提亮一档的对照

从清单每四张取最后一张，共 16 张。V2 的曝光滑杆 +0.80 在当前实现中等效于在线性域增加一档。V4 使用曝光 0。只有 15 张的中间调和 13 张的暗部有足够样本，各按相应区域独立计数。

| 指标                              | V2 默认 | V2 单独 +1 档 | V4 默认 |
| --------------------------------- | ------: | ------------: | ------: |
| 中间调绝对偏差中位数，档          |   1.185 |         0.141 |   0.070 |
| 整图平均亮度绝对误差中位数，0–255 |   23.62 |          5.61 |    1.51 |
| 暗部编码亮度绝对误差中位数，0–255 |    7.20 |          6.57 |    3.36 |
| 触顶比例超过 0.1% 的照片数        |       2 |             4 |       0 |

暗部另用保存的配对 JPEG 预览，按 BOX 缩至 192 × 192。以机内图编码亮度 2%–15% 为区域，要求覆盖超过 1%。采用 sRGB 编码值按 0.2126、0.7152、0.0722 加权，逐像素取亮度差绝对值，先在单张内取中位数，再跨照片取中位数。该指标受机内降噪和画面错位影响。

## 局限

曲线调整时参考了本组照片的明暗分布。样本以展品为主，各机型拍摄的题材和光照不同。机内 JPEG 包含相机的风格、降噪和镜头校正。以下数据只反映这组样片的回归表现，无法证明绝对色准、其他场景泛化能力或与 Adobe Camera Raw 一致。

- 最大偏差来自 Z 6 DSC_9229 的文字，从 −2.030 改善至 −0.988 档。红色展柜 DSC_7576 仍偏暗 0.873 档。Z 7 II DSC_8273 从 −0.612 变为 +0.499 档。未按文件名或机型设补偿。
- Z 6 DSC_3758 的白色灯台在基线记录的同一位置，机内 JPEG、V2、V4 的预览 RGB 中位数分别为 (255,255,255)、(255,239,255)、(247,223,247)。V4 把峰值压下来了，局部偏粉反而更明显。后续需单独检查通道饱和和高光颜色重建。高 ISO 暗部彩噪也仍需处理。

## 复跑

沿用[基线依赖和目录设置](four-camera-baseline.md#复跑)，选择空输出目录并预留 36 GiB。清单每四张取最后一张作单独加曝光对照，每机型 4 张。

```bash
cargo build --manifest-path src-tauri/Cargo.toml --bin raw-editor
out=output/four-camera-v4
mkdir -p "$out/gain"
python3 scripts/four-camera-raw.py --out "$out"
# V5 成为默认值后，显式锁定历史 V4。
printf '%s\n' '{"processVersion":4}' > "$out/v4.json"
python3 scripts/four-camera-raw.py --out "$out/trial" --adjustments "$out/v4.json"
python3 scripts/four-camera-report.py "$out"
python3 scripts/four-camera-report.py "$out/trial"
node scripts/four-camera-compare.mjs "$out"
printf '%s\n' '{"exposure":0.8}' > "$out/gain/recipe.json"
set -- $(python3 -c 'import json; print(*(s["id"] for s in json.load(open("tests/acceptance/four-camera-raw.json"))["samples"][3::4]))')
python3 scripts/four-camera-raw.py --out "$out/gain" --adjustments "$out/gain/recipe.json" --only "$@"
python3 scripts/four-camera-report.py "$out/gain" --only "$@"
```

打开 `report.html` 查看机内图、旧版与新版默认显影，可按新版中间调偏差排序。单独加曝光组保存在 `gain/metrics.csv`。多组并发运行，耗时不用于性能比较。
