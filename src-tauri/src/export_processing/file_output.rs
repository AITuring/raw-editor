//! Writing encoded exports to disk.
//!
//! Metadata, timestamps, temporary files beside the destination and the
//! preserved permissions of an existing output.

use crate::color_management::{OutputColorSpace, convert_rgba8_srgb_to_output_space};
use crate::exif_processing;
use image::{DynamicImage, GrayImage};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tempfile::NamedTempFile;

use super::encode_bytes::encode_image_to_bytes_with_options;
#[cfg(target_os = "android")]
use super::mime_type_for_extension;
use super::webp_output::save_webp_with_bounded_output_with_icc;
use super::{ExportSettings, ensure_export_not_cancelled};

pub(super) fn set_timestamps_from_exif(src: &Path, dst: &Path) {
    let capture_dt = exif_processing::get_creation_date_from_path(src);
    let ft = filetime::FileTime::from_unix_time(
        capture_dt.timestamp(),
        capture_dt.timestamp_subsec_nanos(),
    );
    if let Err(e) = filetime::set_file_times(dst, ft, ft) {
        log::warn!("Could not set timestamps on '{}': {}", dst.display(), e);
    }
}

pub(super) fn save_image_with_metadata(
    image: &DynamicImage,
    gain_map: Option<&GrayImage>,
    output_path: &std::path::Path,
    source_path_str: &str,
    export_settings: &ExportSettings,
    #[cfg_attr(target_os = "android", allow(unused_variables))] ticket: Option<
        &super::recovery::Ticket,
    >,
    cancellation_token: &AtomicBool,
) -> Result<(), String> {
    ensure_export_not_cancelled(cancellation_token)?;
    let extension = output_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let target_space = export_settings.output_color_space(&extension);
    let icc_profile =
        if export_settings.embed_color_profile || target_space != OutputColorSpace::Srgb {
            Some(target_space.icc_profile()?)
        } else {
            None
        };
    let converted;
    let image = if target_space != OutputColorSpace::Srgb {
        let mut pixels = image.to_rgba8();
        convert_rgba8_srgb_to_output_space(pixels.as_mut(), target_space)?;
        converted = DynamicImage::ImageRgba8(pixels);
        &converted
    } else {
        image
    };

    if extension == "webp" {
        return save_webp_with_bounded_output_with_icc(
            image,
            output_path,
            export_settings.jpeg_quality,
            icc_profile,
            cancellation_token,
        );
    }

    let mut image_bytes = if extension == "dng" {
        super::dng_writer::encode_linear_dng(image)?
    } else if let Some(gain_map) = gain_map {
        let exif = exif_processing::export_metadata_tiff_payload(
            source_path_str,
            &extension,
            export_settings.keep_metadata,
            export_settings.strip_gps,
            export_settings.metadata_overrides.as_ref(),
            target_space == OutputColorSpace::Srgb,
        )?;
        super::dng_writer::encode_hdr_gain_map_jpeg(
            image,
            gain_map,
            export_settings.jpeg_quality,
            export_settings.embed_color_profile,
            exif.as_deref(),
        )?
    } else {
        let in_encoder_exif = if matches!(extension.as_str(), "jxl" | "avif") {
            exif_processing::export_metadata_tiff_payload(
                source_path_str,
                &extension,
                export_settings.keep_metadata,
                export_settings.strip_gps,
                export_settings.metadata_overrides.as_ref(),
                target_space == OutputColorSpace::Srgb,
            )?
        } else {
            None
        };
        encode_image_to_bytes_with_options(
            image,
            &extension,
            export_settings.jpeg_quality,
            icc_profile,
            in_encoder_exif.as_deref(),
            export_settings.bit_depth,
            cancellation_token,
        )?
    };
    ensure_export_not_cancelled(cancellation_token)?;

    if !matches!(extension.as_str(), "dng" | "jxl" | "avif") && gain_map.is_none() {
        exif_processing::write_image_with_metadata(
            &mut image_bytes,
            source_path_str,
            &extension,
            export_settings.keep_metadata,
            export_settings.strip_gps,
            export_settings.metadata_overrides.as_ref(),
            target_space == OutputColorSpace::Srgb,
        )?;
    }
    ensure_export_not_cancelled(cancellation_token)?;

    #[cfg(target_os = "android")]
    {
        let file_name = output_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "Missing Android export file name".to_string())?;
        crate::android_integration::save_image_bytes_to_android_gallery(
            file_name,
            mime_type_for_extension(&extension),
            &image_bytes,
        )?;
    }

    #[cfg(not(target_os = "android"))]
    if gain_map.is_some() || ticket.is_some() {
        use std::io::Write;

        let mut temporary = match ticket {
            Some(ticket) => ticket.temporary(output_path)?,
            None => create_temporary_export(output_path)?,
        };
        temporary
            .write_all(&image_bytes)
            .and_then(|_| temporary.as_file().sync_all())
            .map_err(|error| error.to_string())?;
        ensure_export_not_cancelled(cancellation_token)?;
        preserve_existing_export_permissions(&temporary, output_path)?;
        if let Some(ticket) = ticket {
            return ticket.publish(temporary, output_path);
        }
        temporary
            .persist(output_path)
            .map_err(|error| error.error.to_string())?;
    } else {
        fs::write(output_path, image_bytes).map_err(|e| e.to_string())?;
    }

    Ok(())
}

pub(super) fn supports_streaming_export(
    output_format: &str,
    export_settings: &ExportSettings,
) -> bool {
    if export_settings.hdr_output {
        return false;
    }
    matches!(
        output_format.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "dng"
    )
}

pub(super) fn create_temporary_export(output_path: &Path) -> Result<NamedTempFile, String> {
    #[cfg(target_os = "android")]
    {
        let _ = output_path;
        let cache_dir = crate::android_integration::get_android_export_temp_dir()?;
        NamedTempFile::new_in(&cache_dir).map_err(|error| {
            format!(
                "Failed to create temporary Android export in '{}': {error}",
                cache_dir.display()
            )
        })
    }

    #[cfg(not(target_os = "android"))]
    {
        let output_parent = output_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        NamedTempFile::new_in(output_parent).map_err(|error| {
            format!(
                "Failed to create temporary export beside '{}': {error}",
                output_path.display()
            )
        })
    }
}

#[cfg(not(target_os = "android"))]
pub(super) fn preserve_existing_export_permissions(
    temporary: &NamedTempFile,
    output_path: &Path,
) -> Result<(), String> {
    if let Ok(metadata) = fs::metadata(output_path) {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())
            .map_err(|error| {
                format!(
                    "Failed to preserve permissions for '{}': {error}",
                    output_path.display()
                )
            })?;
    }
    Ok(())
}
