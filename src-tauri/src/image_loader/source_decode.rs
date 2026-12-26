//! Decoding source bytes into the base image.
//!
//! Only the dedicated preview commands may use an embedded JPEG. The
//! editor cache, full renders and batch exports require a successful decode.

use super::RawDecode;
use crate::Cursor;
use crate::app_settings::AppSettings;
use crate::color_management::{
    IccColorSpace, extract_png_cicp_chunk, inspect_icc_profile_header,
    normalize_encoded_gray_profile_to_srgb, normalize_encoded_rgb_cicp_to_srgb,
    normalize_encoded_rgb_profile_to_srgb,
};
use crate::formats::is_psd_file;
use crate::formats::is_raw_file;
use crate::image_processing::apply_orientation;
use crate::image_processing::remove_raw_artifacts_and_enhance;
use crate::psd_loader::load_psd_image;
use anyhow::Context;
use anyhow::Result;
use anyhow::anyhow;
use exif::Reader as ExifReader;
use exif::Tag;
use image::DynamicImage;
use image::ImageDecoder;
use image::ImageReader;
use image::codecs::tiff::TiffDecoder;
use rawler::Orientation;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::panic;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub(crate) fn raw_profile_choice(adjustments: &Value) -> Option<&str> {
    adjustments["dcpProfilePath"].as_str().filter(|path| {
        path.is_empty()
            || Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dcp"))
    })
}

pub(super) fn settings_with_raw_profile<'a>(
    settings: &'a AppSettings,
    choice: Option<&str>,
) -> Cow<'a, AppSettings> {
    let Some(path) = choice else {
        return Cow::Borrowed(settings);
    };
    let mut settings = settings.clone();
    settings.dcp_profile_path = (!path.is_empty()).then(|| path.to_owned());
    Cow::Owned(settings)
}

// Only the interactive preview may explicitly opt into a built-in fallback.
pub(super) fn selected_dcp(
    settings: &AppSettings,
) -> Result<Option<crate::dcp_profile::DcpProfile>> {
    let Some(path) = settings
        .dcp_profile_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return Ok(None);
    };
    crate::dcp_profile::load_dcp_file(Path::new(path))
        .map(Some)
        .map_err(|e| anyhow!("DCP '{path}': {e}"))
}

pub fn load_base_image_from_bytes(
    bytes: &[u8],
    path_for_ext_check: &str,
    use_fast_raw_dev: bool,
    settings: &AppSettings,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    load_base_image_from_bytes_with_exif_persistence(
        bytes,
        path_for_ext_check,
        use_fast_raw_dev,
        settings,
        cancel_token,
        true,
        &RawDecode::default(),
    )
}

/// Decodes a source image without writing or migrating its EXIF sidecar.
/// Transient tools can use this when they do not need adjustment-patch
/// compositing, avoiding an otherwise unnecessary full-frame clone.
pub fn load_base_image_from_bytes_without_exif_persistence(
    bytes: &[u8],
    path_for_ext_check: &str,
    use_fast_raw_dev: bool,
    settings: &AppSettings,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    load_base_image_from_bytes_with_exif_persistence(
        bytes,
        path_for_ext_check,
        use_fast_raw_dev,
        settings,
        cancel_token,
        false,
        &RawDecode::default(),
    )
}

pub(crate) fn load_base_image_from_bytes_with_exif_persistence(
    bytes: &[u8],
    path_for_ext_check: &str,
    use_fast_raw_dev: bool,
    settings: &AppSettings,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
    persist_exif: bool,
    decode: &RawDecode,
) -> Result<DynamicImage> {
    let highlight_compression = settings.raw_highlight_compression.unwrap_or(2.5);
    let linear_mode = settings.linear_raw_mode.clone();
    let color_nr_setting = settings.raw_preprocessing_color_nr.unwrap_or(0.5);
    let color_nr_amount = if color_nr_setting <= 0.0 {
        0.0
    } else {
        let x = color_nr_setting.clamp(0.01, 1.0);
        (12.0 / x - 10.0).max(0.1)
    };
    let sharpening_amount = settings.raw_preprocessing_sharpening.unwrap_or(0.35);
    let apply_to_non_raws = settings.apply_preprocessing_to_non_raws.unwrap_or(false);

    if persist_exif {
        crate::exif_processing::persist_exif_if_missing(
            Path::new(path_for_ext_check),
            path_for_ext_check,
            bytes,
        );
    }

    if is_raw_file(path_for_ext_check) {
        let sensor_version = decode.version;
        let settings = settings_with_raw_profile(settings, decode.profile.as_deref());
        let dcp_profile = selected_dcp(&settings)?;
        let wb_shift = decode.white_balance;
        match panic::catch_unwind(|| {
            crate::raw_processing::develop_for_render_with_wb(
                bytes,
                use_fast_raw_dev,
                highlight_compression,
                linear_mode,
                dcp_profile.as_ref().map(|p| (p, wb_shift)),
                cancel_token,
                sensor_version,
            )
        }) {
            Ok(Ok((mut image, sensor))) => {
                if let Some(sensor) = sensor {
                    let start = Instant::now();
                    crate::raw_processing::SensorEnhancement {
                        version: sensor.enhancement_version,
                        iso: sensor.iso,
                        fast: use_fast_raw_dev,
                        color_nr: color_nr_setting,
                        sharpening: sharpening_amount,
                        style: decode.style,
                        noise_prior: sensor.noise_prior,
                    }
                    .apply(&mut image, dcp_profile.as_ref());
                    log::info!(
                        "Raw enhancing for '{}' took {:?}",
                        path_for_ext_check,
                        start.elapsed()
                    );
                } else if !use_fast_raw_dev && (color_nr_amount > 0. || sharpening_amount > 0.) {
                    let _stage = crate::export_timing::Stage::RgbDenoise.enter();
                    remove_raw_artifacts_and_enhance(
                        &mut image,
                        color_nr_amount,
                        sharpening_amount,
                    );
                }
                Ok(image)
            }
            Ok(Err(e)) => {
                let classified = classify_raw_develop_error(path_for_ext_check, e);

                if classified.to_string().contains("Load cancelled") {
                    return Err(classified);
                }

                Err(anyhow!(
                    "RAW_DECODE_FAILED: {path_for_ext_check}: {classified}"
                ))
            }
            Err(_) => Err(anyhow!(
                "RAW_DECODE_FAILED: decoder panicked for '{path_for_ext_check}'"
            )),
        }
    } else {
        let mut image = if is_psd_file(path_for_ext_check) {
            load_psd_image(bytes, cancel_token)?
        } else {
            load_image_with_orientation(bytes, cancel_token)?
        };

        if apply_to_non_raws
            && !use_fast_raw_dev
            && (color_nr_amount > 0.0 || sharpening_amount > 0.0)
        {
            let start = Instant::now();
            let _stage = crate::export_timing::Stage::RgbDenoise.enter();
            remove_raw_artifacts_and_enhance(&mut image, color_nr_amount, sharpening_amount);
            let duration = start.elapsed();
            log::info!(
                "Enhancing non-RAW '{}' took {:?}",
                path_for_ext_check,
                duration
            );
        }

        Ok(image)
    }
}

pub(super) fn classify_raw_develop_error(path: &str, err: anyhow::Error) -> anyhow::Error {
    let error_text = err.to_string();
    let lowered = error_text.to_ascii_lowercase();
    let unsupported_compression =
        lowered.contains("nef compression") && lowered.contains("not supported");

    if unsupported_compression {
        return anyhow!(
            "Unsupported RAW compression format for '{}'. Original error: {}",
            path,
            error_text
        );
    }

    err
}

fn tiff_jpeg_preview_candidates(buf: &[u8]) -> Option<(Vec<(u64, u64)>, u16)> {
    let le = match buf.get(..4)? {
        [0x49, 0x49, 0x2A, 0x00] => true,
        [0x4D, 0x4D, 0x00, 0x2A] => false,
        _ => return None,
    };
    let rd16 = |o: usize| -> Option<u64> {
        let b: [u8; 2] = buf.get(o..o + 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        } as u64)
    };
    let rd32 = |o: usize| -> Option<u64> {
        let b: [u8; 4] = buf.get(o..o + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as u64)
    };

    let ifd0 = rd32(4)?;
    let mut orientation: u16 = 1;
    let mut candidates: Vec<(u64, u64)> = Vec::new();
    let mut queue: Vec<u64> = vec![ifd0];
    let mut seen = HashMap::new();

    while let Some(ifd) = queue.pop() {
        if seen.insert(ifd, ()).is_some() || seen.len() > 64 {
            continue;
        }
        let Some(n) = rd16(ifd as usize) else {
            continue;
        };

        let mut compression: u64 = 0;
        let mut strip: Option<(u64, u64)> = None;
        let mut old_jpeg: Option<(u64, u64)> = None;

        for i in 0..n {
            let e = ifd as usize + 2 + (i as usize) * 12;
            let (Some(tag), Some(count), Some(val)) = (rd16(e), rd32(e + 4), rd32(e + 8)) else {
                continue;
            };
            match tag {
                259 => compression = val,
                274 if ifd == ifd0 => {
                    if let Some(orient) = rd16(e + 8) {
                        orientation = orient as u16;
                    }
                }
                273 if count == 1 => strip = Some((val, strip.map_or(0, |s| s.1))),
                279 if count == 1 => strip = strip.map(|s| (s.0, val)).or(Some((0, val))),
                513 => old_jpeg = Some((val, old_jpeg.map_or(0, |s| s.1))),
                514 => old_jpeg = old_jpeg.map(|s| (s.0, val)).or(Some((0, val))),
                330 => {
                    if count == 1 {
                        queue.push(val);
                    } else {
                        for j in 0..count.min(8) {
                            if let Some(p) = rd32(val as usize + (j as usize) * 4) {
                                queue.push(p);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if matches!(compression, 6 | 7)
            && let Some(s) = strip
        {
            candidates.push(s);
        }
        if let Some(oj) = old_jpeg {
            candidates.push(oj);
        }
        if let Some(next) = rd32(ifd as usize + 2 + (n as usize) * 12)
            && next != 0
        {
            queue.push(next);
        }
    }

    candidates.sort_by_key(|&(_, len)| std::cmp::Reverse(len));
    Some((candidates, orientation))
}

fn select_tiff_jpeg_slice(buf: &[u8], prefer_screen_sized: bool) -> Option<(&[u8], u16)> {
    const MIN_PREVIEW_BYTES: u64 = 32 * 1024;
    const MAX_SCREEN_PREVIEW_BYTES: u64 = 1536 * 1024;
    let (candidates, orientation) = tiff_jpeg_preview_candidates(buf)?;
    let valid = |&(off, len): &(u64, u64)| -> Option<&[u8]> {
        if len < 4 {
            return None;
        }
        let bytes = buf.get(off as usize..(off + len) as usize)?;
        bytes.starts_with(&[0xFF, 0xD8]).then_some(bytes)
    };
    if prefer_screen_sized
        && let Some(slice) = candidates
            .iter()
            .filter(|&&(_, len)| (MIN_PREVIEW_BYTES..=MAX_SCREEN_PREVIEW_BYTES).contains(&len))
            .find_map(valid)
    {
        return Some((slice, orientation));
    }
    candidates.iter().find_map(valid).map(|s| (s, orientation))
}

pub(super) fn largest_tiff_jpeg_preview(buf: &[u8]) -> Option<DynamicImage> {
    let (bytes, _) = select_tiff_jpeg_slice(buf, false)?;
    image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).ok()
}

pub(super) fn embedded_preview_fallback(bytes: &[u8], path: &str) -> Option<DynamicImage> {
    let img = match largest_tiff_jpeg_preview(bytes) {
        Some(img) => img,
        None => rawler::analyze::extract_preview_pixels(
            path,
            &rawler::decoders::RawDecodeParams::default(),
        )
        .ok()?,
    };

    let orientation = ExifReader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()
        .and_then(|exif| {
            exif.get_field(Tag::Orientation, exif::In::PRIMARY)?
                .value
                .get_uint(0)
        });

    Some(match orientation {
        Some(o) if o > 1 => apply_orientation(img, Orientation::from_u16(o as u16)),
        _ => img,
    })
}

/// Zero-decode fast path for instant RAW switching (`UX.2`): when the RAW
/// embeds a TIFF JPEG preview that needs no orientation transform and fits
/// within a bounded transfer size, return its raw JPEG bytes directly without
/// decoding, resizing, or re-encoding on the CPU.
pub(super) fn extract_fast_embedded_preview_jpeg(
    bytes: &[u8],
    path_for_ext_check: &str,
) -> Option<Vec<u8>> {
    const MAX_PASSTHROUGH_BYTES: usize = 4 * 1024 * 1024;
    if !is_raw_file(path_for_ext_check) {
        return None;
    }
    let (slice, orientation) = select_tiff_jpeg_slice(bytes, true)?;
    if slice.len() > MAX_PASSTHROUGH_BYTES || orientation > 1 {
        return None;
    }
    Some(slice.to_vec())
}

pub(super) fn extract_fast_embedded_preview(
    bytes: &[u8],
    path_for_ext_check: &str,
) -> Option<DynamicImage> {
    if !is_raw_file(path_for_ext_check) {
        return None;
    }
    if let Some((slice, orientation)) = select_tiff_jpeg_slice(bytes, true)
        && let Ok(img) = image::load_from_memory_with_format(slice, image::ImageFormat::Jpeg)
    {
        return Some(if orientation > 1 {
            apply_orientation(img, Orientation::from_u16(orientation))
        } else {
            img
        });
    }
    safe_embedded_preview_fallback(bytes, path_for_ext_check)
}

pub(super) fn safe_embedded_preview_fallback(bytes: &[u8], path: &str) -> Option<DynamicImage> {
    match panic::catch_unwind(panic::AssertUnwindSafe(|| {
        embedded_preview_fallback(bytes, path)
    })) {
        Ok(preview) => preview,
        Err(_) => {
            log::warn!("Embedded RAW preview extraction panicked for '{}'", path);
            None
        }
    }
}

pub(super) fn read_embedded_icc<D: ImageDecoder>(
    bytes: &[u8],
    format: Option<image::ImageFormat>,
    decoder: &mut D,
) -> image::ImageResult<Option<Vec<u8>>> {
    // ImageReader applies limits while constructing its opaque decoder. In image
    // 0.25.10 that rebuilds the TIFF decoder and loses access to the current IFD's
    // ICC tag, so use a metadata-only direct decoder for TIFF until upstream fixes it.
    if format == Some(image::ImageFormat::Tiff) {
        let mut metadata_decoder = TiffDecoder::new(Cursor::new(bytes))?;
        metadata_decoder.icc_profile()
    } else {
        decoder.icc_profile()
    }
}

pub fn load_image_with_orientation(
    bytes: &[u8],
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    let check_cancel = || -> Result<()> {
        if let Some((tracker, generation)) = &cancel_token
            && tracker.load(Ordering::SeqCst) != *generation
        {
            return Err(anyhow!("Load cancelled"));
        }
        Ok(())
    };

    let cursor = Cursor::new(bytes);
    let mut reader = ImageReader::new(cursor.clone())
        .with_guessed_format()
        .context("Failed to guess image format")?;

    reader.no_limits();

    check_cancel()?;

    let format = reader.format();
    let mut decoder = reader
        .into_decoder()
        .context("Failed to initialize image decoder")?;
    let embedded_icc = match read_embedded_icc(bytes, format, &mut decoder) {
        Ok(profile) => profile,
        Err(error) => {
            log::warn!("Ignoring unreadable embedded ICC profile: {error}");
            None
        }
    };

    check_cancel()?;
    let image = DynamicImage::from_decoder(decoder).context("Failed to decode image")?;
    check_cancel()?;

    let oriented_image = {
        let exif_reader = ExifReader::new();
        if let Ok(exif) = exif_reader.read_from_container(&mut cursor.clone()) {
            if let Some(orientation) = exif
                .get_field(Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
            {
                check_cancel()?;
                apply_orientation(image, Orientation::from_u16(orientation as u16))
            } else {
                image
            }
        } else {
            image
        }
    };

    check_cancel()?;
    let is_grayscale_source = matches!(
        oriented_image.color(),
        image::ColorType::L8
            | image::ColorType::La8
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let embedded_cicp = if embedded_icc.is_none() && format == Some(image::ImageFormat::Png) {
        extract_png_cicp_chunk(bytes)
    } else {
        None
    };
    let has_alpha = oriented_image.color().has_alpha();
    if has_alpha && embedded_icc.is_none() && embedded_cicp.is_none() {
        return Ok(DynamicImage::ImageRgba32F(oriented_image.into_rgba32f()));
    }
    let mut encoded_srgb = oriented_image.to_rgb32f();
    if let Some(profile) = embedded_icc {
        match inspect_icc_profile_header(&profile) {
            Ok(IccColorSpace::Gray) if is_grayscale_source => {
                match normalize_encoded_gray_profile_to_srgb(encoded_srgb.as_mut(), &profile) {
                    Ok(true) => log::debug!("Converted embedded Gray ICC profile to sRGB"),
                    Ok(false) => {}
                    Err(error) => {
                        log::warn!("Ignoring unsupported embedded Gray ICC profile: {error}")
                    }
                }
            }
            Ok(IccColorSpace::Gray) => {
                log::warn!(
                    "Ignoring embedded Gray ICC profile on non-grayscale image; keeping sRGB fallback"
                );
            }
            Ok(IccColorSpace::Cmyk) => {
                log::warn!(
                    "Ignoring embedded CMYK ICC profile after RGB decode; keeping sRGB fallback"
                );
            }
            _ => match normalize_encoded_rgb_profile_to_srgb(encoded_srgb.as_mut(), &profile) {
                Ok(true) => log::debug!("Converted embedded RGB ICC profile to sRGB"),
                Ok(false) => {}
                Err(error) => log::warn!("Ignoring unsupported embedded ICC profile: {error}"),
            },
        }
    } else if let Some(cicp) = embedded_cicp {
        match normalize_encoded_rgb_cicp_to_srgb(encoded_srgb.as_mut(), cicp) {
            Ok(true) => log::debug!("Converted CICP-only PNG ({cicp:?}) to sRGB"),
            Ok(false) => {}
            Err(error) => log::warn!("Ignoring unsupported CICP metadata ({cicp:?}): {error}"),
        }
    }
    check_cancel()?;

    if has_alpha {
        let mut rgba = oriented_image.into_rgba32f();
        for (dst, rgb) in rgba.pixels_mut().zip(encoded_srgb.pixels()) {
            dst.0[..3].copy_from_slice(&rgb.0);
        }
        return Ok(DynamicImage::ImageRgba32F(rgba));
    }
    Ok(DynamicImage::ImageRgb32F(encoded_srgb))
}
