# `raw_editor_cli` 与 MCP 协作接口参考（ARCH.2）

> 返回总进度：`docs/project-progress.md` · 通用 RAW 任务：`docs/tasks/general-raw-ux.md`

`raw_editor_cli` 是复用 `raw_editor_lib` 核心解码与色彩管理引擎的独立无头命令行工具，支持单图检查、DCP 相机配置文件解析、单图/批量 RAW 显影导出以及标准 **MCP（Model Context Protocol）JSON-RPC 2.0 stdio 服务**。

---

## 桌面 GPU 无界面导出

桌面程序的 `export` 子命令使用与界面相同的 GPU 显影管线。PNG 和 TIFF 默认 16 位。可用 `--color-space` 选择 `srgb`、`display-p3` 或 `rec2020`，默认 sRGB。以下示例需要本机有可用 GPU。

```bash
./src-tauri/target/release/raw-editor export input.nef --output result.tiff --format tiff --color-space display-p3
```

## 1. 构建与运行

```bash
# Debug 模式运行
cargo run --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli -- --help

# Release 构建（推荐批量处理）
cargo build --release --manifest-path src-tauri/Cargo.toml --bin raw_editor_cli
./src-tauri/target/release/raw_editor_cli --help
```

---

## 2. 子命令说明

### `inspect <input_path>`

读取图像基础信息、RAW 格式识别与 EXIF 字段，输出结构化 JSON：

```bash
raw_editor_cli inspect /path/to/DSC00001.ARW
```

### `dcp-info <dcp_path>`

解析 Adobe `.dcp` 相机配置文件（`ColorMatrix1/2`、`ForwardMatrix1/2`、`HueSatMap`、`LookTable`、`ProfileToneCurve`、`BaselineExposureOffset`）并输出 JSON 摘要：

```bash
raw_editor_cli dcp-info /path/to/Sony_A7RV_Neutral.dcp
```

### `develop <input_path> <output_path> [--dcp <path>] [--dcp-style calibration|look|full] [--color-space srgb|display-p3|rec2020] [--quality 1-100]`

对单张 RAW 或常规图像执行线性显影、可选双光源 `.dcp` 色彩配置应用与宽色域 `moxcms` 色彩空间转换，输出带对应 ICC 的 JPEG。普通图像先按输入 ICC 和 EXIF 方向解码。

V15 的 `develop`、`batch` 和 MCP 均支持[三种 DCP 显影方式](color-pipeline.md#v15-统一-raw-显影和色彩管理)。`calibration` 默认仅校色，`look` 加入 LookTable，`full` 同时启用配置中的曝光补偿与影调曲线。需提供匹配机型的配置文件。独立 CLI 使用 CPU 显示映射，最终 JPEG 可能与桌面导出不同。

```bash
raw_editor_cli develop /path/to/DSC00001.ARW /tmp/out_p3.jpg --color-space display-p3 --quality 95
raw_editor_cli develop /path/to/image.NEF /tmp/look.jpg --dcp /path/to/camera.dcp --dcp-style look
```

### `batch <input_dir> <output_dir> [--dcp <path>] [--dcp-style calibration|look|full] [--color-space srgb|display-p3|rec2020] [--quality 1-100]`

默认扫描当前目录，指定 `--recursive` 时扫描子目录。单个文件失败后继续处理其余文件，并打印 JSON 汇总。只要有一项失败，进程退出码为 1，成功的 JPEG 保留。

```bash
raw_editor_cli batch /path/to/shoot_raws /tmp/developed --color-space srgb --quality 92
```

---

## 3. MCP JSON-RPC 2.0 Stdio 服务模式

启动持久化 MCP stdio Worker：

```bash
raw_editor_cli mcp
```

### 支持的方法与工具

- `initialize`：返回协议版本与 `raw-editor-mcp` 服务端信息
- `tools/list`：暴露以下 3 个标准工具：
  1. `inspect_image`（参数：`path`）— 读取图像元数据与 EXIF
  2. `inspect_dcp`（参数：`path`）— 解析 `.dcp` 相机配置文件结构
  3. `develop_raw`（参数：`inputPath`, `outputPath`, 可选 `dcpPath`, `dcpStyle`, `colorSpace`, `quality`）— 无头显影导出
- `tools/call`：执行上述工具并返回标准 MCP `content` JSON 结果

### AI 客户端配置示例（Claude Desktop / Cursor / Windsurf）

```json
{
  "mcpServers": {
    "raw-editor": {
      "command": "/path/to/raw-editor/src-tauri/target/release/raw_editor_cli",
      "args": ["mcp"]
    }
  }
}
```
