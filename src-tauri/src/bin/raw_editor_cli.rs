//! Headless CLI for inspecting RAW/DCP files and running batch RAW development
//! (`ARCH.2` / `QA.2` general RAW regression runner).

use image::GenericImageView;
use mozjpeg_rs::Preset;
use raw_editor_lib::{
    apply_cpu_default_raw_processing, dcp_profile, develop_raw_image_with_dcp,
    estimate_as_shot_temperature, is_raw_file, read_exif_data, srgb_preview_encoder,
};
use serde_json::json;
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

fn print_usage() {
    eprintln!(
        "Usage:
  raw-editor-cli inspect <image_path>
  raw-editor-cli dcp-info <dcp_path>
  raw-editor-cli develop <input_path> <output_jpg_path> [--dcp <dcp_path>] [--highlight-compression <f32>] [--quality <u8>] [--max-edge <u32>]"
    );
}

fn cmd_inspect(path_str: &str) -> Result<(), String> {
    let bytes = fs::read(path_str).map_err(|e| format!("Failed to read '{path_str}': {e}"))?;
    let is_raw = is_raw_file(path_str);
    let exif = read_exif_data(path_str, &bytes);
    let estimated_kelvin = if is_raw {
        estimate_as_shot_temperature(&bytes)
    } else {
        None
    };

    let payload = json!({
        "path": path_str,
        "bytes": bytes.len(),
        "isRaw": is_raw,
        "estimatedAsShotKelvin": estimated_kelvin,
        "exif": exif,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_dcp_info(path_str: &str) -> Result<(), String> {
    let profile = dcp_profile::load_dcp_file(Path::new(path_str))?;
    let summary = profile.summary();
    println!(
        "{}",
        serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_develop(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("develop requires <input_path> <output_jpg_path>".to_string());
    }
    let input_path = &args[0];
    let output_path = &args[1];
    let mut dcp_path: Option<String> = None;
    let mut highlight_compression: f32 = 2.5;
    let mut quality: u8 = 92;
    let mut max_edge: Option<u32> = None;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--dcp" => {
                i += 1;
                dcp_path = Some(args.get(i).ok_or("Missing value for --dcp")?.clone());
            }
            "--highlight-compression" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or("Missing value for --highlight-compression")?;
                highlight_compression = raw
                    .parse::<f32>()
                    .map_err(|_| format!("Invalid --highlight-compression: {raw}"))?;
            }
            "--quality" => {
                i += 1;
                let raw = args.get(i).ok_or("Missing value for --quality")?;
                quality = raw
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid --quality: {raw}"))?
                    .clamp(1, 100);
            }
            "--max-edge" => {
                i += 1;
                let raw = args.get(i).ok_or("Missing value for --max-edge")?;
                max_edge = Some(
                    raw.parse::<u32>()
                        .map_err(|_| format!("Invalid --max-edge: {raw}"))?
                        .max(64),
                );
            }
            other => return Err(format!("Unknown flag: {other}")),
        }
        i += 1;
    }

    let started = Instant::now();
    let bytes = fs::read(input_path).map_err(|e| format!("Failed to read '{input_path}': {e}"))?;
    let loaded_dcp = match &dcp_path {
        Some(path) => Some(dcp_profile::load_dcp_file(Path::new(path))?),
        None => None,
    };

    let mut image = if is_raw_file(input_path) {
        let mut linear = develop_raw_image_with_dcp(
            &bytes,
            false,
            highlight_compression,
            "auto".to_string(),
            loaded_dcp.as_ref(),
            None,
        )
        .map_err(|e| format!("RAW develop failed: {e}"))?;
        apply_cpu_default_raw_processing(&mut linear);
        linear
    } else {
        image::load_from_memory(&bytes).map_err(|e| format!("Image decode failed: {e}"))?
    };

    let (orig_w, orig_h) = image.dimensions();
    if let Some(limit) = max_edge
        && orig_w.max(orig_h) > limit
    {
        image = image.resize(limit, limit, image::imageops::FilterType::Lanczos3);
    }

    let rgb8 = image.to_rgb8();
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

    let jpeg_bytes = srgb_preview_encoder(Preset::BaselineFastest)
        .quality(quality)
        .encode_rgb(rgb8.as_raw(), out_w, out_h)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;

    if let Some(parent) = Path::new(output_path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create output dir: {e}"))?;
    }
    fs::write(output_path, &jpeg_bytes)
        .map_err(|e| format!("Failed to write '{output_path}': {e}"))?;

    let report = json!({
        "input": input_path,
        "output": output_path,
        "dcp": dcp_path,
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
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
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
            Some(path) => cmd_inspect(path),
            None => Err("inspect requires <image_path>".to_string()),
        },
        "dcp-info" => match args.get(1) {
            Some(path) => cmd_dcp_info(path),
            None => Err("dcp-info requires <dcp_path>".to_string()),
        },
        "develop" => cmd_develop(&args[1..]),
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
