# 无界面检查、超限保护与 Linear DNG 导出验证

2026-12-13，在 macOS 的本地调试构建上复核[前次评审](raw-open-source-review-2026-12-13.md)中的检查和导出问题，补测普通 SDR 主图的 DNG 精度。导出通过桌面程序的 `export` 命令执行。以下修复不需要更换照片的显影版本。

## CLI 和 MCP 读取源文件

带有相机型号的最小 TIFF 曾使 `raw_editor_cli inspect` 访问未初始化的侧车存储，进程以 101 退出。[CLI 和 MCP 的共同入口](../src-tauri/src/bin/raw_editor_cli.rs)改用只读的 [EXIF 字节解析](../src-tauri/src/exif_processing/exif_sidecar.rs)，复用其中估计的拍摄色温。两个入口忽略旧的 `.rrexif` 缓存，不创建、迁移或更新侧车。桌面应用自身的缓存行为保持不变。

将 [Nikon Z 6 的 DSC_4124.NEF](../tests/acceptance/four-camera-raw.json)、带错机型的旧缓存和无 EXIF 的 PNG 放入只读临时目录，保留中文文件名。CLI 和 MCP 各自读出 68 个 RAW 元数据字段，机型为 NIKON Z 6，拍摄色温估计为 3025 K。PNG 返回空 EXIF 和空色温。向同一 MCP 进程先请求不存在的文件，再请求有效文件，第一次报告错误，第二次检查成功。检查前后原片、副本与旧缓存内容均未改变，目录内没有新增文件。

## 超出 GPU 纹理尺寸

输出虽可分块，输入仍需完整上传为一张纹理。[流式和整图渲染](../src-tauri/src/gpu_processing/render.rs)现在都在任一边超过设备上限时返回错误，其中带有请求尺寸和上限。调用方在保存之前收到错误。此修复没有增加对超限图片的支持。

用 16 位 RGB PNG 的重复 4096 级灰阶，在同一设备分别以 `exposure` 0 和 1 导出。修复前的 V19 在 33000 × 32 输入上生成两份 DNG 并返回成功，但像素 SHA-256 相同，曝光没有生效。本机每边上限为 32768 像素。修复后 DNG 和 TIFF 两档均退出 1 并报告上限。无目标时不创建文件，有目标时保留原文件。

[桌面集成测试](../src-tauri/tests/develop_output.rs)另用 65537 × 8 的窄条验证流式输出的 TIFF、DNG 和仍需整图渲染的 JPEG XL 都能报告超限并保护旧目标。

## Linear DNG 精度

原路径先将主图量化到 8 位，再转换成 16 位线性 RGB。现在[浮点条带](../src-tauri/src/export_processing/float_output.rs)在缩放、输出锐化和水印合成后直接量化一次，由 [DNG 写入器](../src-tauri/src/export_processing/dng_writer.rs)按行保存小端 RGB16。输出仍为线性 sRGB/D65，保留显影后的影调，通道限制在 0 至 1，不存储透明度或原始 Bayer 数据。经典 TIFF 头及条带偏移超过 32 位范围时返回错误。没有新增 HDR DNG 支持。

对 4096 × 32 的灰阶图读取未压缩条带，统计每个通道不同的灰度值。两档 TIFF 的像素 SHA-256 均与修复前对应曝光相同。

| 输出格式   | `exposure` | 修复前 | 修复后 |
| ---------- | ---------: | -----: | -----: |
| Linear DNG |          0 |    256 |   4096 |
| Linear DNG |          1 |    256 |   2787 |
| TIFF 16 位 |          0 |   4096 |   4096 |
| TIFF 16 位 |          1 |   2787 |   2787 |

另取上述 Z6 样片副本，设 `processVersion=19`、`exposure=-0.25`，从 (2000, 1392) 裁剪 2048 × 1024，分别导出 Linear DNG 和 sRGB 16 位 TIFF。独立反解 TIFF 的 sRGB 传递函数，按 16 位线性值与 DNG 比较。6,291,456 个通道样本的最大绝对误差为 1，平均绝对误差为 0.0701，满量程为 65535。DNG 共有 22494 个不同的通道值。ExifTool 读出 DNG 1.4、Linear Raw、每通道 16 位和 D65。项目 CLI 成功重新打开并导出 JPEG。尚未验证 Camera Raw 对此文件的读取效果。

桌面调试程序 SHA-256 供复核。

- 修复前 V19 为 `c5939f22c368ef4639990278a40f2b06aaeb359e40164fe9d494f19ad4afc675`。
- 含 DNG 精度修复的构建为 `fac20da44a4743372f9d051b129ebf16f8e767add0aa3ef63685edcec142636e`。

## 复测命令

本次 CLI 测试 4 项、相关库测试 14 项、桌面导出测试 8 项全部通过。桌面测试另用 4096 × 515 的彩色渐变检查第 511、512 行之间的条带边界，并在选择 Display P3 的情况下验证 DNG 仍按既定的 sRGB 原色写入。以下命令从项目根目录执行，最后一条需要桌面 GPU 和 Tauri 事件循环。

```bash
node tests/render-strategy-boundary.mjs
node tests/color-contract-boundary.mjs
cargo test --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli
cargo test --manifest-path src-tauri/Cargo.toml --lib -- render_dimensions_accept_device_limit export_processing::dng_writer:: export_processing::float_output:: export_processing::tests::streaming_output::
cargo test --manifest-path src-tauri/Cargo.toml --test develop_output -- --include-ignored --test-threads=1
```
