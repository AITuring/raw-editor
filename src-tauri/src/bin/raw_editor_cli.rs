//! Headless CLI & MCP (Model Context Protocol) JSON-RPC 2.0 stdio server
//! for inspecting RAW/DCP files, developing single or batch RAW folders, and
//! collaborating with AI agents (`ARCH.2` / `QA.2`).

use image::GenericImageView;
use mozjpeg_rs::{Encoder, Preset};
use raw_editor_lib::{
    OutputColorSpace, apply_cpu_default_raw_processing, convert_rgb8_srgb_to_output_space,
    dcp_profile, develop_profiled_raw, is_raw_file, load_image_with_orientation,
    read_exif_data_from_bytes,
};
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;
use walkdir::WalkDir;

fn print_usage() {
    eprintln!(
        "Usage:
  raw-editor-cli inspect <image_path>
  raw-editor-cli dcp-info <dcp_path>
  raw-editor-cli develop <input_path> <output_jpg_path> [--dcp <dcp_path>] [--dcp-style calibration|look|full] [--highlight-compression <f32>] [--quality <u8>] [--max-edge <u32>] [--color-space srgb|display-p3|rec2020]
  raw-editor-cli batch <input_dir> <output_dir> [--dcp <dcp_path>] [--dcp-style calibration|look|full] [--highlight-compression <f32>] [--quality <u8>] [--max-edge <u32>] [--color-space srgb|display-p3|rec2020] [--recursive]
  raw-editor-cli mcp"
    );
}

fn inspect_image_json(path_str: &str) -> Result<Value, String> {
    let bytes = fs::read(path_str).map_err(|e| format!("Failed to read '{path_str}': {e}"))?;
    let is_raw = is_raw_file(path_str);
    // CLI and MCP inspect the source without an application sidecar store.
    // The byte reader already derives AsShotTemperature for RAW files.
    let exif = read_exif_data_from_bytes(path_str, &bytes);
    let estimated_kelvin = exif
        .get("AsShotTemperature")
        .and_then(|value| value.parse::<u32>().ok());

    Ok(json!({
        "path": path_str,
        "bytes": bytes.len(),
        "isRaw": is_raw,
        "estimatedAsShotKelvin": estimated_kelvin,
        "exif": exif,
    }))
}

fn dcp_info_json(path_str: &str) -> Result<Value, String> {
    let profile = dcp_profile::load_dcp_file(Path::new(path_str))?;
    serde_json::to_value(profile.summary()).map_err(|e| e.to_string())
}

struct DevelopOptions {
    dcp_path: Option<String>,
    dcp_style: dcp_profile::DcpStyle,
    highlight_compression: f32,
    quality: u8,
    max_edge: Option<u32>,
    color_space: OutputColorSpace,
}

fn develop_one_json(
    input_path: &str,
    output_path: &str,
    options: &DevelopOptions,
) -> Result<Value, String> {
    let started = Instant::now();
    let bytes = fs::read(input_path).map_err(|e| format!("Failed to read '{input_path}': {e}"))?;
    let loaded_dcp = match &options.dcp_path {
        Some(path) => Some(dcp_profile::load_dcp_file(Path::new(path))?),
        None => None,
    };

    let mut image = if is_raw_file(input_path) {
        let mut linear = std::panic::catch_unwind(|| {
            develop_profiled_raw(
                &bytes,
                false,
                options.highlight_compression,
                "auto".to_string(),
                loaded_dcp.as_ref(),
                options.dcp_style,
                None,
            )
        })
        .map_err(|_| format!("RAW decoder panicked for '{input_path}'"))?
        .map_err(|e| format!("RAW develop failed: {e}"))?;
        apply_cpu_default_raw_processing(&mut linear);
        linear
    } else {
        load_image_with_orientation(&bytes, None)
            .map_err(|e| format!("Image decode failed: {e}"))?
    };

    let (orig_w, orig_h) = image.dimensions();
    if let Some(limit) = options.max_edge
        && orig_w.max(orig_h) > limit
    {
        image = image.resize(limit, limit, image::imageops::FilterType::Lanczos3);
    }

    let mut rgb8 = image.to_rgb8();
    convert_rgb8_srgb_to_output_space(rgb8.as_mut(), options.color_space)?;
    let (out_w, out_h) = rgb8.dimensions();

    let mut sum = [0.0_f64; 3];
    let mut clipped_high = 0_u64;
    let total_pixels = (out_w as u64).saturating_mul(out_h as u64).max(1);
    for px in rgb8.pixels() {
        sum[0] += px[0] as f64 / 255.0;
        sum[1] += px[1] as f64 / 255.0;
        sum[2] += px[2] as f64 / 255.0;
        if px[0] == 255 || px[1] == 255 || px[2] == 255 {
            clipped_high += 1;
        }
    }

    let jpeg_bytes = Encoder::new(Preset::BaselineFastest)
        .icc_profile(options.color_space.icc_profile()?.to_vec())
        .quality(options.quality)
        .encode_rgb(rgb8.as_raw(), out_w, out_h)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;

    if let Some(parent) = Path::new(output_path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create output dir: {e}"))?;
    }
    fs::write(output_path, &jpeg_bytes)
        .map_err(|e| format!("Failed to write '{output_path}': {e}"))?;

    Ok(json!({
        "input": input_path,
        "output": output_path,
        "dcp": options.dcp_path,
        "dcpStyle": options.dcp_style,
        "colorSpace": options.color_space.as_str(),
        "sourceDimensions": [orig_w, orig_h],
        "outputDimensions": [out_w, out_h],
        "outputBytes": jpeg_bytes.len(),
        "elapsedMs": started.elapsed().as_millis(),
        "channelMeans": [
            sum[0] / (total_pixels as f64),
            sum[1] / (total_pixels as f64),
            sum[2] / (total_pixels as f64),
        ],
        "clippedHighRatio": (clipped_high as f64) / (total_pixels as f64),
    }))
}

fn parse_develop_flags(args: &[String]) -> Result<(DevelopOptions, bool), String> {
    let mut options = DevelopOptions {
        dcp_path: None,
        dcp_style: dcp_profile::DcpStyle::Calibration,
        highlight_compression: 2.5,
        quality: 92,
        max_edge: None,
        color_space: OutputColorSpace::Srgb,
    };
    let mut recursive = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dcp" => {
                i += 1;
                options.dcp_path = Some(args.get(i).ok_or("Missing value for --dcp")?.clone());
            }
            "--dcp-style" => {
                i += 1;
                options.dcp_style = serde_json::from_value(json!(
                    args.get(i).ok_or("Missing value for --dcp-style")?
                ))
                .map_err(|e| format!("Invalid --dcp-style: {e}"))?;
            }
            "--highlight-compression" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or("Missing value for --highlight-compression")?;
                options.highlight_compression = raw
                    .parse::<f32>()
                    .map_err(|_| format!("Invalid --highlight-compression: {raw}"))?;
            }
            "--quality" => {
                i += 1;
                let raw = args.get(i).ok_or("Missing value for --quality")?;
                options.quality = raw
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid --quality: {raw}"))?
                    .clamp(1, 100);
            }
            "--max-edge" => {
                i += 1;
                let raw = args.get(i).ok_or("Missing value for --max-edge")?;
                options.max_edge = Some(
                    raw.parse::<u32>()
                        .map_err(|_| format!("Invalid --max-edge: {raw}"))?
                        .max(64),
                );
            }
            "--color-space" => {
                i += 1;
                let raw = args.get(i).ok_or("Missing value for --color-space")?;
                options.color_space = OutputColorSpace::from_str_lossy(raw);
            }
            "--recursive" => {
                recursive = true;
            }
            other => return Err(format!("Unknown flag: {other}")),
        }
        i += 1;
    }

    Ok((options, recursive))
}

fn is_supported_batch_input(path: &Path) -> bool {
    if is_raw_file(path) {
        return true;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp")
    )
}

fn cmd_batch(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("batch requires <input_dir> <output_dir>".to_string());
    }
    let input_dir = Path::new(&args[0]);
    let output_dir = Path::new(&args[1]);
    let (options, recursive) = parse_develop_flags(&args[2..])?;

    if !input_dir.is_dir() {
        return Err(format!(
            "Input directory does not exist: {}",
            input_dir.display()
        ));
    }
    fs::create_dir_all(output_dir).map_err(|e| {
        format!(
            "Failed to create output dir '{}': {e}",
            output_dir.display()
        )
    })?;

    let walker = if recursive {
        WalkDir::new(input_dir)
    } else {
        WalkDir::new(input_dir).max_depth(1)
    };

    let mut inputs: Vec<PathBuf> = walker
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && is_supported_batch_input(e.path()))
        .map(|e| e.into_path())
        .collect();
    inputs.sort();

    let batch_started = Instant::now();
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();

    for path in &inputs {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        let out_file = output_dir.join(format!("{stem}.jpg"));
        match develop_one_json(
            &path.to_string_lossy(),
            &out_file.to_string_lossy(),
            &options,
        ) {
            Ok(report) => succeeded.push(report),
            Err(error) => failed.push(json!({
                "input": path.to_string_lossy(),
                "error": error,
            })),
        }
    }

    let summary = json!({
        "inputDir": input_dir.to_string_lossy(),
        "outputDir": output_dir.to_string_lossy(),
        "totalFiles": inputs.len(),
        "succeededCount": succeeded.len(),
        "failedCount": failed.len(),
        "elapsedMs": batch_started.elapsed().as_millis(),
        "succeeded": succeeded,
        "failed": failed,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?
    );
    if !failed.is_empty() {
        return Err(format!(
            "{} of {} exports failed",
            failed.len(),
            inputs.len()
        ));
    }
    Ok(())
}

fn handle_mcp_request(req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();

    // JSON-RPC notifications (no `id`) do not receive a response.
    if method.starts_with("notifications/") || id.is_none() {
        return None;
    }
    let id_val = id.unwrap();

    let result: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "raw-editor-cli",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "tools/list" => Ok(json!({
            "tools": [
                {
                    "name": "inspect_image",
                    "description": "Inspect a RAW or raster photo's EXIF metadata and estimated as-shot Kelvin temperature.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string", "description": "Absolute path to the image file." }
                        },
                        "required": ["path"]
                    }
                },
                {
                    "name": "inspect_dcp",
                    "description": "Inspect an Adobe .dcp camera profile's illuminants, matrices, HueSatMap, LookTable and tone curve.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string", "description": "Absolute path to the .dcp file." }
                        },
                        "required": ["path"]
                    }
                },
                {
                    "name": "develop_raw",
                    "description": "Develop a RAW or raster image headlessly into a JPEG with a matching output ICC profile and optional .dcp input profile.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "inputPath": { "type": "string" },
                            "outputPath": { "type": "string" },
                            "dcpPath": { "type": "string" },
                            "dcpStyle": { "type": "string", "enum": ["calibration", "look", "full"] },
                            "highlightCompression": { "type": "number" },
                            "quality": { "type": "integer" },
                            "maxEdge": { "type": "integer" },
                            "colorSpace": { "type": "string", "enum": ["srgb", "display-p3", "rec2020"] }
                        },
                        "required": ["inputPath", "outputPath"]
                    }
                }
            ]
        })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            let tool_res = match name {
                "inspect_image" => args
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Missing required argument 'path'".to_string())
                    .and_then(inspect_image_json),
                "inspect_dcp" => args
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Missing required argument 'path'".to_string())
                    .and_then(dcp_info_json),
                "develop_raw" => {
                    let input = args
                        .get("inputPath")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Missing required argument 'inputPath'".to_string());
                    let output = args
                        .get("outputPath")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Missing required argument 'outputPath'".to_string());
                    let style = args
                        .get("dcpStyle")
                        .cloned()
                        .map(serde_json::from_value)
                        .transpose()
                        .map_err(|e| format!("Invalid dcpStyle: {e}"));
                    match (input, output, style) {
                        (Ok(inp), Ok(outp), Ok(style)) => {
                            let options = DevelopOptions {
                                dcp_style: style.unwrap_or_default(),
                                dcp_path: args
                                    .get("dcpPath")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                highlight_compression: args
                                    .get("highlightCompression")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(2.5)
                                    as f32,
                                quality: args
                                    .get("quality")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(92)
                                    .clamp(1, 100) as u8,
                                max_edge: args
                                    .get("maxEdge")
                                    .and_then(Value::as_u64)
                                    .map(|v| (v as u32).max(64)),
                                color_space: args
                                    .get("colorSpace")
                                    .and_then(Value::as_str)
                                    .map(OutputColorSpace::from_str_lossy)
                                    .unwrap_or_default(),
                            };
                            develop_one_json(inp, outp, &options)
                        }
                        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
                    }
                }
                other => Err(format!("Unknown MCP tool: {other}")),
            };
            match tool_res {
                Ok(payload) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }],
                    "isError": false
                })),
                Err(msg) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": msg
                    }],
                    "isError": true
                })),
            }
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": res
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": code, "message": message }
        }),
    })
}

fn cmd_mcp() -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line_res in stdin.lock().lines() {
        let line = line_res.map_err(|e| format!("MCP stdin read error: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                writeln!(stdout, "{err_resp}").map_err(|e| e.to_string())?;
                stdout.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        if let Some(response) = handle_mcp_request(&parsed) {
            writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
            stdout.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return ExitCode::from(2);
    };

    let result = match cmd {
        "inspect" => match args.get(1) {
            Some(path) => inspect_image_json(path).and_then(|v| {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
                );
                Ok(())
            }),
            None => Err("inspect requires <image_path>".to_string()),
        },
        "dcp-info" => match args.get(1) {
            Some(path) => dcp_info_json(path).and_then(|v| {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
                );
                Ok(())
            }),
            None => Err("dcp-info requires <dcp_path>".to_string()),
        },
        "develop" => {
            if args.len() < 3 {
                Err("develop requires <input_path> <output_jpg_path>".to_string())
            } else {
                parse_develop_flags(&args[3..]).and_then(|(opts, _)| {
                    develop_one_json(&args[1], &args[2], &opts).and_then(|v| {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
                        );
                        Ok(())
                    })
                })
            }
        }
        "batch" => cmd_batch(&args[1..]),
        "mcp" => cmd_mcp(),
        "-h" | "--help" | "help" => {
            print_usage();
            return ExitCode::SUCCESS;
        }
        other => Err(format!("Unknown subcommand: {other}")),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("raw-editor-cli error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod mcp_tests {
    use super::*;

    #[test]
    fn cli_and_mcp_inspect_embedded_exif_without_application_storage() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("相机.tif");
        // Minimal little-endian TIFF directory with Model (ASCII, four bytes).
        let tiff = b"II\x2a\0\x08\0\0\0\x01\0\x10\x01\x02\0\x04\0\0\0Z 6\0\0\0\0\0";
        fs::write(&input, tiff).unwrap();
        let inspected = inspect_image_json(input.to_str().unwrap()).unwrap();
        assert_eq!(inspected["exif"]["Model"], "Z 6");
        assert_eq!(inspected["isRaw"], false);
        assert!(inspected["estimatedAsShotKelvin"].is_null());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        let legacy = dir.path().join("相机.tif.rrexif");
        let stale = br#"{"Model":"stale"}"#;
        fs::write(&legacy, stale).unwrap();
        let response = handle_mcp_request(&json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {"name": "inspect_image", "arguments": {"path": input}}
        }))
        .unwrap();
        assert_eq!(response["result"]["isError"], false);
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), inspected);
        assert_eq!(fs::read(input).unwrap(), tiff);
        assert_eq!(fs::read(legacy).unwrap(), stale);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn mcp_initialize_and_tools_list_return_valid_jsonrpc() {
        let init = handle_mcp_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .expect("initialize response");
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

        let list = handle_mcp_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .expect("tools/list response");
        let tools = list["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 3);
    }

    #[test]
    fn cli_and_mcp_validate_dcp_style() {
        use dcp_profile::DcpStyle;
        assert_eq!(
            parse_develop_flags(&[]).unwrap().0.dcp_style,
            DcpStyle::Calibration
        );
        let flags = |arg: &str| parse_develop_flags(&["--dcp-style".to_owned(), arg.to_owned()]);
        assert_eq!(flags("look").unwrap().0.dcp_style, DcpStyle::Look);
        assert_eq!(flags("full").unwrap().0.dcp_style, DcpStyle::Full);
        assert!(flags("invalid").is_err());
        let response = handle_mcp_request(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"develop_raw", "arguments":{"inputPath":"no.raw","outputPath":"no.jpg","dcpStyle":"unknown"}}})).unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Invalid dcpStyle")
        );
    }

    #[test]
    fn mcp_notifications_produce_no_response() {
        let notif = handle_mcp_request(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
        assert!(notif.is_none());
    }
}
