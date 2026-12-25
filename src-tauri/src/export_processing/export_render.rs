//! Rendering one export source.
//!
//! Prepares the developed source, renders it as a full image or streams
//! geometry-warped GPU rows into the row encoders and publishes the result.

use crate::AppState;
use crate::apply_all_transformations;
use crate::cache_utils::calculate_full_job_hash;
use crate::color_management::OutputColorSpace;
use crate::exif_processing;
use crate::gpu_processing::process_and_stream_rgba_rows;
use crate::image_processing::AllAdjustments;
use crate::image_processing::CompositeGeometryRows;
use crate::image_processing::GeometryWarpRows;
use crate::image_processing::GeometryWarpSampler;
use crate::image_processing::GpuContext;
use crate::image_processing::MaskLayerProvider;
use crate::image_processing::RenderRequest;
use crate::image_processing::get_all_adjustments_from_json;
use crate::image_processing::get_geometry_params_from_json;
use crate::image_processing::is_geometry_identity;
use crate::image_processing::process_and_get_dynamic_image;
use crate::image_processing::resolve_tonemapper_override_from_handle;
use crate::lut_processing::Lut;
use crate::lut_processing::resolve_lut_for_adjustments;
use crate::mask_generation::MaskDefinition;
use crate::mask_generation::PreparedMaskLayer;
use crate::mask_generation::RangeMaskSource;
use crate::mask_generation::prepare_range_mask_sampler;
use crate::render_strategy::RenderTier;
use image::GenericImageView;
use image::{DynamicImage, GrayImage};
use little_exif::metadata::Metadata as ExifMetadata;
use serde_json::Value;
use std::borrow::Cow;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::float_output::FloatRowFormat;
#[cfg(not(target_os = "android"))]
use super::preserve_existing_export_permissions;
use super::streaming_encoders::encode_streaming_jpeg_with_icc;
use super::{
    ExportSettings, apply_export_resize_and_watermark, calculate_resize_target,
    create_temporary_export, encode_streaming_png, encode_streaming_tiff, encode_streaming_webp,
    ensure_export_not_cancelled, transform_streaming_rgba_rows,
};

pub(super) enum PreparedExportSource<'a> {
    Materialized(Cow<'a, DynamicImage>),
    StreamedGeometry(Box<GeometryWarpRows<'a>>),
    StreamedCompositeGeometry(Box<CompositeGeometryRows<'a>>),
    StreamedLensBlur(Box<crate::lens_blur::LensBlurRows<'a>>),
}

impl PreparedExportSource<'_> {
    pub(super) fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Materialized(image) => image.dimensions(),
            Self::StreamedGeometry(rows) => rows.dimensions(),
            Self::StreamedCompositeGeometry(rows) => rows.dimensions(),
            Self::StreamedLensBlur(rows) => rows.dimensions(),
        }
    }

    pub(super) fn gpu_input(&self) -> &dyn crate::gpu_processing::GpuInputSource {
        match self {
            Self::Materialized(image) => image.as_ref(),
            Self::StreamedGeometry(rows) => rows.as_ref(),
            Self::StreamedCompositeGeometry(rows) => rows.as_ref(),
            Self::StreamedLensBlur(rows) => rows.as_ref(),
        }
    }
}

pub(super) struct PreparedExportRender<'a> {
    pub(super) source: PreparedExportSource<'a>,
    pub(super) range_source: Option<GeometryWarpSampler<'a>>,
    pub(super) mask_definitions: Vec<MaskDefinition>,
    pub(super) unscaled_crop_offset: (f32, f32),
    pub(super) adjustments: AllAdjustments,
    pub(super) lut: Option<Arc<Lut>>,
    pub(super) unique_hash: u64,
    pub(super) output_may_have_alpha: bool,
}

impl PreparedExportRender<'_> {
    pub(super) fn prepare_on_demand_mask_layers(&self) -> Vec<PreparedMaskLayer<'_>> {
        let range_ref = self
            .range_source
            .as_ref()
            .map(|source| source as &dyn RangeMaskSource);
        self.prepare_layers(range_ref)
    }

    // A shape/brush layer owns its rasterizer. Only the range sampler
    // borrows pixels from the original CPU image.
    fn prepare_layers<'a>(
        &self,
        range_ref: Option<&'a dyn RangeMaskSource>,
    ) -> Vec<PreparedMaskLayer<'a>> {
        let (img_w, img_h) = self.source.dimensions();
        self.mask_definitions
            .iter()
            .filter_map(|def| {
                PreparedMaskLayer::prepare(
                    def,
                    img_w,
                    img_h,
                    1.0,
                    self.unscaled_crop_offset,
                    range_ref,
                )
            })
            .collect()
    }
}

pub(super) fn can_stream_geometry_output(
    adjustments: &Value,
    geometry_params: &crate::image_processing::GeometryParams,
) -> bool {
    let lens_blur_enabled = adjustments["lensBlurEnabled"].as_bool().unwrap_or(false);
    if lens_blur_enabled {
        return false;
    }
    let has_fine_rotation = adjustments["rotation"]
        .as_f64()
        .unwrap_or(0.0)
        .rem_euclid(360.0)
        != 0.0;
    let orientation_steps = adjustments["orientationSteps"].as_u64().unwrap_or(0) as u8;
    let flip_horizontal = adjustments["flipHorizontal"].as_bool().unwrap_or(false);
    let flip_vertical = adjustments["flipVertical"].as_bool().unwrap_or(false);
    let has_crop = adjustments.get("crop").is_some_and(|v| !v.is_null());
    !is_geometry_identity(geometry_params)
        || has_fine_rotation
        || matches!(orientation_steps, 1..=3)
        || flip_horizontal
        || flip_vertical
        || has_crop
}

pub(super) fn can_stream_lens_blur_output(
    adjustments: &Value,
    geometry_params: &crate::image_processing::GeometryParams,
) -> bool {
    let lens_blur_enabled = adjustments["lensBlurEnabled"].as_bool().unwrap_or(false);
    if !lens_blur_enabled {
        return false;
    }
    let has_fine_rotation = adjustments["rotation"]
        .as_f64()
        .unwrap_or(0.0)
        .rem_euclid(360.0)
        != 0.0;
    let orientation_steps = adjustments["orientationSteps"].as_u64().unwrap_or(0) as u8;
    let flip_horizontal = adjustments["flipHorizontal"].as_bool().unwrap_or(false);
    let flip_vertical = adjustments["flipVertical"].as_bool().unwrap_or(false);
    let has_crop = adjustments.get("crop").is_some_and(|v| !v.is_null());
    is_geometry_identity(geometry_params)
        && !has_fine_rotation
        && !matches!(orientation_steps, 1..=3)
        && !flip_horizontal
        && !flip_vertical
        && !has_crop
}

#[allow(clippy::too_many_arguments)]
fn prepare_export_render<'a>(
    path: &str,
    base_image: &'a DynamicImage,
    js_adjustments: &Value,
    decode: &crate::image_loader::RawDecode,
    state: &tauri::State<AppState>,
    is_raw: bool,
    debug_tag: &str,
    app_handle: &tauri::AppHandle,
) -> PreparedExportRender<'a> {
    let mask_definitions: Vec<MaskDefinition> = js_adjustments
        .get("masks")
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .unwrap_or_default();
    let geometry_params = get_geometry_params_from_json(js_adjustments);
    let can_stream_geometry = can_stream_geometry_output(js_adjustments, &geometry_params);

    let orientation_steps = js_adjustments["orientationSteps"].as_u64().unwrap_or(0) as u8;
    let flip_horizontal = js_adjustments["flipHorizontal"].as_bool().unwrap_or(false);
    let flip_vertical = js_adjustments["flipVertical"].as_bool().unwrap_or(false);
    let rotation_degrees = js_adjustments["rotation"].as_f64().unwrap_or(0.0);
    let has_fine_rotation = rotation_degrees.rem_euclid(360.0) != 0.0;
    let (source, unscaled_crop_offset) = if can_stream_geometry && has_fine_rotation {
        let rows = CompositeGeometryRows::new_borrowed(
            base_image,
            geometry_params,
            orientation_steps,
            flip_horizontal,
            flip_vertical,
            rotation_degrees as f32,
            &js_adjustments["crop"],
        );
        let saved_bytes = rows.materialized_output_bytes();
        let crop_offset = rows.crop_offset();
        log::info!(
            "[{}] streaming single-pass composite geometry+fine-rotation bands directly to GPU input (avoiding {} B RGBA32F output; checkpoints={} B, scratch={} B)",
            debug_tag,
            saved_bytes,
            rows.checkpoint_bytes(),
            rows.max_band_scratch_bytes(crate::render_strategy::GPU_INPUT_UPLOAD_BAND_ROWS),
        );
        (
            PreparedExportSource::StreamedCompositeGeometry(Box::new(rows)),
            crop_offset,
        )
    } else if let Some(rows) = can_stream_geometry
        .then(|| {
            GeometryWarpRows::try_new_transformed_borrowed(
                base_image,
                geometry_params,
                orientation_steps,
                flip_horizontal,
                flip_vertical,
                &js_adjustments["crop"],
            )
        })
        .flatten()
    {
        let saved_bytes = rows.materialized_output_bytes();
        let checkpoint_bytes = rows.checkpoint_bytes();
        let band_scratch_bytes =
            rows.max_band_scratch_bytes(crate::render_strategy::GPU_INPUT_UPLOAD_BAND_ROWS);
        let crop_offset = rows.crop_offset();
        log::info!(
            "[{}] streaming transformed geometry bands directly to GPU input (avoiding {} B RGBA32F output; checkpoints={} B, transpose_scratch<={} B)",
            debug_tag,
            saved_bytes,
            checkpoint_bytes,
            band_scratch_bytes,
        );
        (
            PreparedExportSource::StreamedGeometry(Box::new(rows)),
            crop_offset,
        )
    } else if can_stream_lens_blur_output(js_adjustments, &geometry_params) {
        if let Some(rows) = crate::lens_blur::LensBlurRows::try_new(base_image, js_adjustments) {
            log::info!(
                "[{}] streaming lens blur bands directly to GPU input (avoiding {} B full-frame CPU planes; working={} B)",
                debug_tag,
                rows.avoided_full_frame_bytes(),
                rows.retained_working_bytes(),
            );
            (
                PreparedExportSource::StreamedLensBlur(Box::new(rows)),
                (0.0, 0.0),
            )
        } else {
            (
                PreparedExportSource::Materialized(Cow::Borrowed(base_image)),
                (0.0, 0.0),
            )
        }
    } else {
        let (image, crop_offset) =
            apply_all_transformations(Cow::Borrowed(base_image), js_adjustments);
        (PreparedExportSource::Materialized(image), crop_offset)
    };
    let (img_w, img_h) = source.dimensions();
    log::info!(
        "[{}] tier={} source={}x{}",
        debug_tag,
        RenderTier::FullResolutionExport.as_str(),
        img_w,
        img_h
    );

    let range_source = prepare_range_mask_sampler(
        base_image,
        is_raw,
        &mask_definitions,
        get_geometry_params_from_json(js_adjustments),
    );
    if let Some(source) = range_source.as_ref() {
        log::info!(
            "[{}] range masks will sample geometry on demand per GPU tile (checkpoints={} B, maximum={} B)",
            debug_tag,
            source.checkpoint_bytes(),
            source.max_checkpoint_bytes(),
        );
    }

    let tm_override = resolve_tonemapper_override_from_handle(app_handle, is_raw);
    let mut all_adjustments = get_all_adjustments_from_json(js_adjustments, is_raw, tm_override);
    decode.adjust_shader_white_balance(&mut all_adjustments.global);
    all_adjustments.global.show_clipping = 0;
    all_adjustments.global.point_color_preview_index = -1;
    all_adjustments.global.hdr_visualize_ranges = 0;
    all_adjustments.global.hdr_sdr_preview = all_adjustments.global.hdr_mode;

    let lut = resolve_lut_for_adjustments(state, js_adjustments);

    let unique_hash = calculate_full_job_hash(path, js_adjustments);

    let output_may_have_alpha = base_image.color().has_alpha()
        || !is_geometry_identity(&geometry_params)
        || has_fine_rotation;

    PreparedExportRender {
        source,
        range_source,
        mask_definitions,
        unscaled_crop_offset,
        adjustments: all_adjustments,
        lut,
        unique_hash,
        output_may_have_alpha,
    }
}

fn render_gain_map(
    prepared: &PreparedExportRender<'_>,
    context: &GpuContext,
    state: &tauri::State<AppState>,
    cancellation_token: &AtomicBool,
) -> Result<GrayImage, String> {
    let on_demand_masks = prepared.prepare_on_demand_mask_layers();
    let mut adjustments = prepared.adjustments;
    adjustments.global.hdr_mode = 2;
    let (width, height) = prepared.source.dimensions();
    let mut gain = GrayImage::new(width.div_ceil(2), height.div_ceil(2));
    let gain_width = gain.width() as usize;
    let mut row_index = 0u32;

    process_and_stream_rgba_rows(
        context,
        state,
        (prepared.source.gpu_input(), prepared.unique_hash),
        RenderRequest {
            adjustments,
            mask_layers: MaskLayerProvider::OnDemandTiled(&on_demand_masks),
            lut: prepared.lut.clone(),
            roi: None,
        },
        "render_gain_map",
        false,
        false,
        &mut |row| {
            ensure_export_not_cancelled(cancellation_token)?;
            super::validate_streamed_rgba_row(row, width, height, row_index)?;
            let start = (row_index / 2) as usize * gain_width;
            let output = &mut gain.as_mut()[start..start + gain_width];
            for (pixel_pair, sample) in row.chunks(8).zip(output) {
                let average = pixel_pair
                    .get(4)
                    .map_or(pixel_pair[0], |second| u8::midpoint(pixel_pair[0], *second));
                *sample = if row_index.is_multiple_of(2) {
                    average
                } else {
                    u8::midpoint(*sample, average)
                };
            }
            row_index += 1;
            Ok(())
        },
    )?;
    if row_index != height {
        return Err("Unexpected number of rows in HDR gain map".to_owned());
    }
    Ok(gain)
}

#[derive(Clone, Copy)]
pub(super) enum StreamingExportMetadata<'a> {
    None,
    ExifTiffPayload(&'a [u8]),
    TiffDirectories(&'a ExifMetadata),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn encode_streaming_rgba_rows<F>(
    output: &mut fs::File,
    width: u32,
    height: u32,
    output_format: &str,
    jpeg_quality: u8,
    bit_depth: u8,
    alpha: bool,
    icc_profile: Option<&[u8]>,
    export_metadata: StreamingExportMetadata<'_>,
    render_rows: F,
) -> Result<(), String>
where
    F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>,
{
    match output_format.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => {
            let exif = match export_metadata {
                StreamingExportMetadata::ExifTiffPayload(payload) => Some(payload),
                _ => None,
            };
            encode_streaming_jpeg_with_icc(
                output,
                width,
                height,
                jpeg_quality,
                icc_profile,
                exif,
                render_rows,
            )
        }
        "png" => {
            let exif = match export_metadata {
                StreamingExportMetadata::ExifTiffPayload(payload) => Some(payload),
                _ => None,
            };
            encode_streaming_png(
                output,
                width,
                height,
                bit_depth,
                icc_profile,
                exif,
                render_rows,
            )
        }
        "tif" | "tiff" => {
            let metadata = match export_metadata {
                StreamingExportMetadata::TiffDirectories(metadata) => Some(metadata),
                _ => None,
            };
            encode_streaming_tiff(
                output,
                (width, height),
                bit_depth,
                alpha,
                icc_profile,
                metadata,
                render_rows,
            )
        }
        _ => Err(format!(
            "Unsupported streaming export format: {output_format}"
        )),
    }
}

// A worker can cycle through several hundred MiB of freed RAW and RGB
// allocations before mimalloc's delayed purge. Return unused pages at the
// handoff to the renderer, without changing the editor's allocator options.
#[cfg(target_os = "macos")]
fn reclaim_large_frame(bytes: u64) {
    if bytes < 128 * 1024 * 1024 {
        return;
    }
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: macOS uses the mimalloc global allocator in lib.rs. This is
    // its public C collection function, called on the allocating worker.
    // No pointers are passed and live allocations remain valid.
    unsafe { mi_collect(true) };
}

fn release_export_input(image: &mut Cow<'_, DynamicImage>, export_masks: bool) {
    // Separate mask output still needs the source after the main file.
    // Never replace an image borrowed from the open editor.
    if !export_masks && let Cow::Owned(frame) = image {
        let bytes = frame.as_bytes().len() as u64;
        *frame = DynamicImage::default();
        #[cfg(target_os = "macos")]
        reclaim_large_frame(bytes);
        crate::export_timing::annotate(|p| p.released_input_bytes = bytes);
    }
}

#[test]
fn release_only_export_owned_frames_after_the_final_consumer() {
    let frame = DynamicImage::new_rgb32f(16, 12);
    let mut borrowed = Cow::Borrowed(&frame);
    release_export_input(&mut borrowed, false);
    assert!(matches!(borrowed, Cow::Borrowed(im) if std::ptr::eq(im, &frame)));
    let mut owned = Cow::Owned(frame);
    release_export_input(&mut owned, true);
    assert_eq!(owned.dimensions(), (16, 12));
    let session = crate::export_timing::Session::start(std::time::Instant::now());
    release_export_input(&mut owned, false);
    assert!(owned.as_bytes().is_empty());
    assert_eq!(
        session
            .finish(std::time::Instant::now())
            .released_input_bytes,
        16 * 12 * 12
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn process_and_save_streaming_export(
    path: &str,
    base_image: &mut Cow<'_, DynamicImage>,
    js_adjustments: &Value,
    decode: &crate::image_loader::RawDecode,
    output_path: &Path,
    output_format: &str,
    export_settings: &ExportSettings,
    context: &GpuContext,
    state: &tauri::State<AppState>,
    is_raw: bool,
    app_handle: &tauri::AppHandle,
    #[cfg_attr(target_os = "android", allow(unused_variables))] ticket: Option<
        &super::recovery::Ticket,
    >,
    cancellation_token: &AtomicBool,
) -> Result<(), String> {
    let prepared = prepare_export_render(
        path,
        base_image,
        js_adjustments,
        decode,
        state,
        is_raw,
        "process_and_save_streaming_export",
        app_handle,
    );
    let (source_width, source_height) = prepared.source.dimensions();
    let (target_width, target_height) = export_settings
        .resize
        .as_ref()
        .map(|resize| calculate_resize_target(source_width, source_height, resize))
        .unwrap_or((source_width, source_height));
    let is_tiff_output = matches!(output_format.to_ascii_lowercase().as_str(), "tif" | "tiff");
    let is_webp_output = output_format.eq_ignore_ascii_case("webp");
    let is_dng_output = output_format.eq_ignore_ascii_case("dng");
    let target_space = export_settings.output_color_space(output_format);
    // Linear DNG carries its own D65 matrix and metadata in the primary IFD.
    let export_exif = if is_tiff_output || is_webp_output || is_dng_output {
        None
    } else {
        exif_processing::export_metadata_tiff_payload(
            path,
            output_format,
            export_settings.keep_metadata,
            export_settings.strip_gps,
            export_settings.metadata_overrides.as_ref(),
            target_space == OutputColorSpace::Srgb,
        )?
    };
    let export_tiff_metadata = if is_tiff_output {
        exif_processing::export_metadata_for_streaming_tiff(
            path,
            export_settings.keep_metadata,
            export_settings.strip_gps,
            export_settings.metadata_overrides.as_ref(),
            target_space == OutputColorSpace::Srgb,
        )?
    } else {
        None
    };
    let streaming_metadata = if let Some(metadata) = export_tiff_metadata.as_ref() {
        StreamingExportMetadata::TiffDirectories(metadata)
    } else if let Some(payload) = export_exif.as_deref() {
        StreamingExportMetadata::ExifTiffPayload(payload)
    } else {
        StreamingExportMetadata::None
    };
    let mut temporary = match ticket {
        Some(ticket) => ticket.temporary(output_path)?,
        None => create_temporary_export(output_path)?,
    };
    let mut adjustments = prepared.adjustments;
    let lut = prepared.lut.clone();
    let output_may_have_alpha = prepared.output_may_have_alpha;
    let icc_profile = if !is_dng_output
        && (export_settings.embed_color_profile || target_space != OutputColorSpace::Srgb)
    {
        Some(target_space.icc_profile()?)
    } else {
        None
    };
    let depth = super::effective_export_bit_depth(output_format, export_settings.bit_depth);
    let sigma = super::watermark::sharpen_sigma(export_settings);
    let float_export =
        is_dng_output || depth == 16 || target_space != OutputColorSpace::Srgb || sigma > 0.0;
    ensure_export_not_cancelled(cancellation_token)?;
    let max_dim = context.limits.max_texture_dimension_2d;
    let is_oversized = source_width > max_dim || source_height > max_dim;
    type RowStreamRenderer<'r> = Box<
        dyn FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(u32, u32), String> + 'r,
    >;
    let encode_with_renderer = |render_rows: RowStreamRenderer<'_>,
                                temporary: &mut tempfile::NamedTempFile|
     -> Result<(), String> {
        let stream_gpu_rows = |encoder_sink: &mut dyn FnMut(&[u8]) -> Result<(), String>| {
            let render = |transform_sink: &mut dyn FnMut(&[u8]) -> Result<(), String>| {
                let mut checked_sink = |row: &[u8]| -> Result<(), String> {
                    ensure_export_not_cancelled(cancellation_token)?;
                    transform_sink(row)
                };
                let rendered_dimensions = render_rows(&mut checked_sink)?;
                if rendered_dimensions != (source_width, source_height) {
                    return Err(format!(
                        "Streamed GPU dimensions {:?} do not match source dimensions {}x{}",
                        rendered_dimensions, source_width, source_height
                    ));
                }
                Ok(())
            };
            let mut checked_sink = |row: &[u8]| {
                ensure_export_not_cancelled(cancellation_token)?;
                encoder_sink(row)
            };
            if float_export {
                super::float_output::transform_float_rows(
                    (source_width, source_height),
                    (target_width, target_height),
                    export_settings.watermark.as_ref(),
                    sigma,
                    if is_dng_output {
                        FloatRowFormat::LinearDng
                    } else {
                        FloatRowFormat::EncodedRgba(target_space, depth)
                    },
                    &mut checked_sink,
                    render,
                )
            } else {
                transform_streaming_rgba_rows(
                    source_width,
                    source_height,
                    target_width,
                    target_height,
                    export_settings.watermark.as_ref(),
                    &mut checked_sink,
                    render,
                )
            }
        };
        if is_dng_output {
            super::dng_writer::encode_streaming_linear_dng(
                temporary.as_file_mut(),
                target_width,
                target_height,
                stream_gpu_rows,
            )
        } else if is_webp_output {
            encode_streaming_webp(
                temporary.as_file_mut(),
                output_path,
                target_width,
                target_height,
                export_settings.jpeg_quality,
                icc_profile,
                output_may_have_alpha,
                cancellation_token,
                stream_gpu_rows,
            )
        } else {
            encode_streaming_rgba_rows(
                temporary.as_file_mut(),
                target_width,
                target_height,
                output_format,
                export_settings.jpeg_quality,
                export_settings.bit_depth,
                output_may_have_alpha,
                icc_profile,
                streaming_metadata,
                stream_gpu_rows,
            )
        }
    };

    // Oversized uploads and range masks read CPU pixels throughout tiling.
    let release_after_render = is_oversized || prepared.range_source.is_some();
    if is_oversized {
        let on_demand_masks = prepared.prepare_on_demand_mask_layers();
        let source = prepared.source.gpu_input();
        encode_with_renderer(
            Box::new(move |checked_sink| {
                crate::gpu_processing::process_oversized_to_streamed_rows(
                    context,
                    state.inner(),
                    source,
                    RenderRequest {
                        adjustments,
                        mask_layers: MaskLayerProvider::OnDemandTiled(&on_demand_masks),
                        lut,
                        roi: None,
                    },
                    float_export,
                    "process_and_save_streaming_export",
                    checked_sink,
                )
            }),
            &mut temporary,
        )?;
    } else {
        let stream = crate::gpu_processing::prepare_stream(
            context,
            state.inner(),
            (prepared.source.gpu_input(), prepared.unique_hash),
            &mut adjustments,
            float_export,
        )?;
        let on_demand_masks = if release_after_render {
            prepared.prepare_on_demand_mask_layers()
        } else {
            let layers = prepared.prepare_layers(None);
            drop(prepared);
            release_export_input(base_image, export_settings.export_masks);
            layers
        };
        encode_with_renderer(
            Box::new(move |checked_sink| {
                stream.run(
                    RenderRequest {
                        adjustments,
                        mask_layers: MaskLayerProvider::OnDemandTiled(&on_demand_masks),
                        lut,
                        roi: None,
                    },
                    "process_and_save_streaming_export",
                    ticket.is_some(),
                    checked_sink,
                )
            }),
            &mut temporary,
        )?;
    }
    if release_after_render {
        release_export_input(base_image, export_settings.export_masks);
    }
    temporary
        .as_file_mut()
        .flush()
        .map_err(|error| format!("Failed to flush temporary export: {error}"))?;
    ensure_export_not_cancelled(cancellation_token)?;

    #[cfg(target_os = "android")]
    {
        let file_name = output_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "Missing Android export file name".to_string())?;
        crate::android_integration::save_file_to_android_gallery(
            file_name,
            super::mime_type_for_extension(output_format),
            temporary.path(),
        )?;
        drop(temporary);
    }

    #[cfg(not(target_os = "android"))]
    {
        preserve_existing_export_permissions(&temporary, output_path)?;
        if let Some(ticket) = ticket {
            return ticket.publish(temporary, output_path);
        }

        temporary.persist(output_path).map_err(|error| {
            format!(
                "Failed to atomically publish streamed export '{}': {}",
                output_path.display(),
                error.error
            )
        })?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn process_image_for_export(
    path: &str,
    base_image: &DynamicImage,
    js_adjustments: &Value,
    decode: &crate::image_loader::RawDecode,
    export_settings: &ExportSettings,
    context: &GpuContext,
    state: &tauri::State<AppState>,
    is_raw: bool,
    app_handle: &tauri::AppHandle,
    cancellation_token: &AtomicBool,
) -> Result<(DynamicImage, Option<GrayImage>), String> {
    const CALLER: &str = "process_image_for_export";
    let mut prepared = prepare_export_render(
        path,
        base_image,
        js_adjustments,
        decode,
        state,
        is_raw,
        CALLER,
        app_handle,
    );
    if export_settings.hdr_output {
        prepared.adjustments.global.hdr_mode = 1;
        prepared.adjustments.global.hdr_sdr_preview = 1;
    }
    let on_demand_masks = prepared.prepare_on_demand_mask_layers();
    let processed_image = process_and_get_dynamic_image(
        context,
        state,
        prepared.source.gpu_input(),
        prepared.unique_hash,
        RenderRequest {
            adjustments: prepared.adjustments,
            mask_layers: MaskLayerProvider::OnDemandTiled(&on_demand_masks),
            lut: prepared.lut.clone(),
            roi: None,
        },
        CALLER,
    )?;
    drop(on_demand_masks);
    ensure_export_not_cancelled(cancellation_token)?;
    let image = apply_export_resize_and_watermark(processed_image, export_settings)?;
    let gain = if export_settings.hdr_output {
        let original_gain = render_gain_map(&prepared, context, state, cancellation_token)?;
        let gain_width = image.width().div_ceil(2);
        let gain_height = image.height().div_ceil(2);
        let mut gain = if original_gain.dimensions() == (gain_width, gain_height) {
            original_gain
        } else {
            image::imageops::resize(
                &original_gain,
                gain_width,
                gain_height,
                image::imageops::FilterType::Triangle,
            )
        };
        if let Some(watermark) = &export_settings.watermark {
            super::watermark::attenuate_gain_under_watermark(&mut gain, &image, watermark)?;
        }
        Some(gain)
    } else {
        None
    };

    Ok((image, gain))
}
