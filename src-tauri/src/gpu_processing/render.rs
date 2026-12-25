//! Render entry points over the shared GPU processor.
//!
//! Locks (and rebuilds when needed) the processor and the cached input
//! texture, renders one request to a CPU image, the native display or
//! streamed export rows, and reclaims export-sized resources afterwards.

use crate::AppState;
use crate::GpuImageCache;
use crate::color_management::srgb_to_linear_channel;
use crate::image_processing::GpuContext;
use crate::render_strategy::GPU_TILE_OVERLAP;
use crate::render_strategy::GPU_TILE_SIZE;
use crate::render_strategy::GpuProcessorTexturePlan;
use crate::render_strategy::StreamingExportBufferPlan;
use crate::render_strategy::should_reclaim_gpu_resources;
use half::f16;
use image::DynamicImage;
use image::ImageBuffer;
use image::Rgba;
use std::sync::Arc;
use std::sync::MutexGuard;
use std::time::Instant;

use super::{
    GpuInputSource, GpuProcessor, GpuRenderOutput, RenderRequest, Roi,
    upload_source_to_texture_bounded,
};

pub(super) type GpuProcessorGuard<'a> = MutexGuard<'a, Option<crate::GpuProcessorState>>;

pub(super) type GpuImageCacheGuard<'a> = MutexGuard<'a, Option<GpuImageCache>>;

pub(super) type LockedGpuResources<'a> = (GpuProcessorGuard<'a>, GpuImageCacheGuard<'a>);

pub(super) fn lock_gpu_resources<'a>(
    context: &GpuContext,
    state: &'a AppState,
    base_image: &dyn GpuInputSource,
    transform_hash: u64,
    output_to_display: bool,
    float_export: bool,
) -> Result<LockedGpuResources<'a>, String> {
    let (width, height) = base_image.dimensions();
    let device = &context.device;
    let queue = &context.queue;
    let input_format = if float_export {
        wgpu::TextureFormat::Rgba32Float
    } else {
        wgpu::TextureFormat::Rgba16Float
    };
    let requested_texture_plan = GpuProcessorTexturePlan::new(width, height, output_to_display);

    let mut processor_lock = state.gpu_processor.lock().unwrap();
    let needs_new_processor = match processor_lock.as_ref() {
        Some(processor) => {
            (processor.processor.tile_output_texture.format() == wgpu::TextureFormat::Rgba32Float)
                != float_export
                || processor
                    .texture_plan()
                    .should_rebuild_for(width, height, output_to_display)
        }
        None => true,
    };

    if needs_new_processor {
        crate::export_timing::annotate(|p| p.gpu_processor_built = true);
        let previous_bytes = processor_lock
            .as_ref()
            .map(|processor| {
                processor.texture_plan().logical_texture_bytes_for_output(
                    processor
                        .processor
                        .tile_output_texture
                        .format()
                        .block_copy_size(None)
                        .unwrap_or(4) as usize,
                )
            })
            .unwrap_or(0);
        log::info!(
            "Creating GPU processor for {}x{} (native display: {}, logical textures: {} -> {} bytes)",
            requested_texture_plan.processing_width,
            requested_texture_plan.processing_height,
            output_to_display,
            previous_bytes,
            requested_texture_plan.logical_texture_bytes_for_output(if float_export {
                16
            } else {
                4
            })
        );

        drop(processor_lock.take());
        if output_to_display {
            let _ = device.poll(wgpu::PollType::Poll);
        } else {
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_millis(500)),
            });
        }

        let new_processor = GpuProcessor::with_precision(
            context.clone(),
            width,
            height,
            output_to_display,
            float_export,
        )?;
        *processor_lock = Some(crate::GpuProcessorState {
            processor: new_processor,
            width: requested_texture_plan.processing_width,
            height: requested_texture_plan.processing_height,
            display_width: requested_texture_plan.display_width,
            display_height: requested_texture_plan.display_height,
        });
    }

    let mut cache_lock = state.gpu_image_cache.lock().unwrap();
    let needs_new_cache = match cache_lock.as_ref() {
        Some(cache) => {
            cache.texture.format() != input_format
                || cache.transform_hash != transform_hash
                || cache.width != width
                || cache.height != height
        }
        None => true,
    };

    if needs_new_cache {
        if let Some(processor_state) = processor_lock.as_ref()
            && let Ok(mut stage_cache) = processor_state.processor.stage_cache.lock()
        {
            stage_cache.invalidate();
        }
        drop(cache_lock.take());
        if output_to_display {
            let _ = device.poll(wgpu::PollType::Poll);
        } else {
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_millis(500)),
            });
        }

        let texture_size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Input Texture"),
            size: texture_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: input_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let upload_plan = upload_source_to_texture_bounded(
            (!output_to_display).then_some(device),
            queue,
            &texture,
            base_image,
        )?;
        log::debug!(
            "GPU input upload {}x{} uses {} row bands of at most {} B (saved {} B vs padded full-frame staging)",
            upload_plan.width,
            upload_plan.height,
            upload_plan.height.div_ceil(upload_plan.band_rows),
            upload_plan.max_staging_bytes,
            upload_plan.saved_staging_bytes(),
        );
        let texture_view = texture.create_view(&Default::default());

        *cache_lock = Some(GpuImageCache {
            texture,
            texture_view,
            width,
            height,
            transform_hash,
        });
    }

    Ok((processor_lock, cache_lock))
}

pub fn process_and_get_dynamic_image(
    context: &GpuContext,
    state: &tauri::State<AppState>,
    base_image: &dyn GpuInputSource,
    transform_hash: u64,
    request: RenderRequest,
    caller_id: &str,
) -> Result<DynamicImage, String> {
    let shared = process_and_get_dynamic_image_inner(
        context,
        state,
        base_image,
        transform_hash,
        request,
        caller_id,
        false,
        None,
    )?;
    Arc::try_unwrap(shared)
        .map_err(|_| "Unexpected shared GPU result in non-analytics render".to_string())
}

#[allow(clippy::too_many_arguments)]
pub fn process_and_get_dynamic_image_with_analytics(
    context: &GpuContext,
    state: &tauri::State<AppState>,
    base_image: &dyn GpuInputSource,
    transform_hash: u64,
    request: RenderRequest,
    caller_id: &str,
    output_to_display: bool,
    analytics_config: Option<crate::AnalyticsConfig>,
) -> Result<Arc<DynamicImage>, String> {
    process_and_get_dynamic_image_inner(
        context,
        state,
        base_image,
        transform_hash,
        request,
        caller_id,
        output_to_display,
        analytics_config,
    )
}

const DEFAULT_DEHAZE_AIRLIGHT: [f32; 3] = [0.95, 0.97, 1.0];

fn needs_dehaze_airlight(adjustments: &crate::image_processing::AllAdjustments) -> bool {
    if adjustments.global.dehaze_airlight_r > 0.001
        && adjustments.global.dehaze_airlight_g > 0.001
        && adjustments.global.dehaze_airlight_b > 0.001
    {
        return false;
    }
    if adjustments.global.dehaze.abs() > 1.0e-6 {
        return true;
    }
    let mask_count = (adjustments.mask_count as usize).min(adjustments.mask_adjustments.len());
    adjustments.mask_adjustments[..mask_count]
        .iter()
        .any(|mask| mask.dehaze.abs() > 1.0e-6)
}

fn estimate_dehaze_atmospheric_light(base_image: &dyn GpuInputSource, is_raw: bool) -> [f32; 3] {
    let (width, height) = base_image.dimensions();
    if width == 0 || height == 0 {
        return DEFAULT_DEHAZE_AIRLIGHT;
    }

    let sample_rows = height.min(48);
    let sample_cols = width.min(64);
    let mut row_buf = vec![f16::ZERO; (width as usize).saturating_mul(4)];
    let mut candidates: Vec<(f32, [f32; 3])> =
        Vec::with_capacity((sample_rows as usize) * (sample_cols as usize));

    for r in 0..sample_rows {
        let y = ((r as u64) * (height as u64) / (sample_rows as u64)) as u32;
        if base_image.write_rgba_f16_row(y, &mut row_buf).is_err() {
            return DEFAULT_DEHAZE_AIRLIGHT;
        }
        for c in 0..sample_cols {
            let x = ((c as u64) * (width as u64) / (sample_cols as u64)) as usize;
            let idx = x * 4;
            let raw_r = row_buf[idx].to_f32();
            let raw_g = row_buf[idx + 1].to_f32();
            let raw_b = row_buf[idx + 2].to_f32();
            if !(raw_r.is_finite() && raw_g.is_finite() && raw_b.is_finite()) {
                continue;
            }
            let (lr, lg, lb) = if is_raw {
                (raw_r.max(0.0), raw_g.max(0.0), raw_b.max(0.0))
            } else {
                (
                    srgb_to_linear_channel(raw_r.clamp(0.0, 1.0)),
                    srgb_to_linear_channel(raw_g.clamp(0.0, 1.0)),
                    srgb_to_linear_channel(raw_b.clamp(0.0, 1.0)),
                )
            };
            let max_c = lr.max(lg).max(lb);
            let min_c = lr.min(lg).min(lb);
            // Skip near-black pixels and clipped > 1.0 highlights to avoid biasing airlight.
            if !(0.05..=1.05).contains(&max_c) {
                continue;
            }
            candidates.push((min_c, [lr, lg, lb]));
        }
    }

    if candidates.is_empty() {
        return DEFAULT_DEHAZE_AIRLIGHT;
    }

    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top_k = ((candidates.len() as f32) * 0.02).ceil().max(1.0) as usize;
    let take_count = top_k.min(candidates.len());

    let mut sum = [0.0_f64; 3];
    for (_, rgb) in &candidates[..take_count] {
        sum[0] += rgb[0] as f64;
        sum[1] += rgb[1] as f64;
        sum[2] += rgb[2] as f64;
    }
    let inv_n = 1.0 / (take_count as f64);
    let mut est = [
        (sum[0] * inv_n) as f32,
        (sum[1] * inv_n) as f32,
        (sum[2] * inv_n) as f32,
    ];

    // Normalize peak brightness into [0.85, 1.0] while preserving scene hue,
    // then softly blend 30% toward neutral D65 airlight to prevent extreme tinting.
    let peak = est[0].max(est[1]).max(est[2]);
    if peak > 1.0e-4 {
        let target_peak = peak.clamp(0.85, 1.0);
        let scale = target_peak / peak;
        for ch in &mut est {
            *ch *= scale;
        }
    } else {
        return DEFAULT_DEHAZE_AIRLIGHT;
    }

    [
        (est[0] * 0.7 + DEFAULT_DEHAZE_AIRLIGHT[0] * 0.3).clamp(0.25, 1.0),
        (est[1] * 0.7 + DEFAULT_DEHAZE_AIRLIGHT[1] * 0.3).clamp(0.25, 1.0),
        (est[2] * 0.7 + DEFAULT_DEHAZE_AIRLIGHT[2] * 0.3).clamp(0.25, 1.0),
    ]
}

fn populate_dehaze_airlight(
    adjustments: &mut crate::image_processing::AllAdjustments,
    base_image: &dyn GpuInputSource,
) {
    if !needs_dehaze_airlight(adjustments) {
        return;
    }
    let is_raw = adjustments.global.is_raw_image != 0;
    let airlight = estimate_dehaze_atmospheric_light(base_image, is_raw);
    adjustments.global.dehaze_airlight_r = airlight[0];
    adjustments.global.dehaze_airlight_g = airlight[1];
    adjustments.global.dehaze_airlight_b = airlight[2];
}

// Both output paths upload the full source as a single texture. Returning
// that source on error would publish an image with every adjustment skipped.
fn validate_render_dimensions(width: u32, height: u32, max_dim: u32) -> Result<(), String> {
    if width > max_dim || height > max_dim {
        return Err(format!(
            "Cannot render adjusted image {width}x{height} because the GPU limit is {max_dim} pixels per axis"
        ));
    }
    Ok(())
}

/// Borrowed subregion adapter allowing inputs larger than `max_texture_dimension_2d`
/// to upload one halo-padded tile at a time without copying the full frame.
struct SubRegionGpuInput<'a> {
    source: &'a dyn GpuInputSource,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl GpuInputSource for SubRegionGpuInput<'_> {
    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn write_rgba_f32_row(&self, y: u32, output: &mut [f32]) -> Result<(), String> {
        let (full_w, _) = self.source.dimensions();
        let mut full_row = vec![0.0f32; (full_w as usize) * 4];
        self.source.write_rgba_f32_row(self.y + y, &mut full_row)?;
        let start = (self.x as usize) * 4;
        let len = (self.width as usize) * 4;
        output[..len].copy_from_slice(&full_row[start..start + len]);
        Ok(())
    }

    fn write_rgba_f16_row(&self, y: u32, output: &mut [f16]) -> Result<(), String> {
        let (full_w, _) = self.source.dimensions();
        let mut full_row = vec![f16::ZERO; (full_w as usize) * 4];
        self.source.write_rgba_f16_row(self.y + y, &mut full_row)?;
        let start = (self.x as usize) * 4;
        let len = (self.width as usize) * 4;
        output[..len].copy_from_slice(&full_row[start..start + len]);
        Ok(())
    }
}

/// Streams an input whose width or height exceeds `max_texture_dimension_2d` by
/// uploading halo-padded subregions into a tile-sized GPU texture and stitching
/// each output band row-by-row.
#[allow(clippy::too_many_arguments)]
pub(crate) fn process_oversized_to_streamed_rows(
    context: &GpuContext,
    state: &AppState,
    base_image: &dyn GpuInputSource,
    mut request: RenderRequest,
    float_export: bool,
    caller_id: &str,
    row_sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(u32, u32), String> {
    let start_time = Instant::now();
    let (width, height) = base_image.dimensions();
    if width == 0 || height == 0 {
        return Err("GPU render dimensions must be non-zero".to_string());
    }
    if request.mask_layers.len() > 0 && request.adjustments.mask_count > 0 {
        return Err(format!(
            "Local masks are not yet supported for oversized {}x{} inputs exceeding the {}px GPU limit",
            width, height, context.limits.max_texture_dimension_2d
        ));
    }

    let max_dim = context.limits.max_texture_dimension_2d;
    let overlap = GPU_TILE_OVERLAP.min(max_dim / 4);
    let max_tile_dim = max_dim
        .saturating_sub(overlap.saturating_mul(2))
        .clamp(1, GPU_TILE_SIZE);
    let pixel_bytes: usize = if float_export { 16 } else { 4 };
    let input_format = if float_export {
        wgpu::TextureFormat::Rgba32Float
    } else {
        wgpu::TextureFormat::Rgba16Float
    };
    let band_plan = StreamingExportBufferPlan::for_pixels(width, height, pixel_bytes);
    let band_tile_h = band_plan.band_rows.clamp(1, max_tile_dim);

    // Compute global dehaze airlight once over the entire input so adjacent tiles
    // share identical atmospheric light with zero seams.
    populate_dehaze_airlight(&mut request.adjustments, base_image);

    let max_padded_w = max_tile_dim
        .saturating_add(overlap.saturating_mul(2))
        .min(width)
        .min(max_dim);
    let max_padded_h = band_tile_h
        .saturating_add(overlap.saturating_mul(2))
        .min(height)
        .min(max_dim);

    let mut processor_lock = state.gpu_processor.lock().unwrap();
    let needs_new_processor = match processor_lock.as_ref() {
        Some(processor) => {
            (processor.processor.tile_output_texture.format() == wgpu::TextureFormat::Rgba32Float)
                != float_export
                || processor
                    .texture_plan()
                    .should_rebuild_for(max_padded_w, max_padded_h, false)
        }
        None => true,
    };
    if needs_new_processor {
        drop(processor_lock.take());
        let _ = context.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_millis(500)),
        });
        let requested_plan = GpuProcessorTexturePlan::new(max_padded_w, max_padded_h, false);
        let new_processor = GpuProcessor::with_precision(
            context.clone(),
            max_padded_w,
            max_padded_h,
            false,
            float_export,
        )?;
        *processor_lock = Some(crate::GpuProcessorState {
            processor: new_processor,
            width: requested_plan.processing_width,
            height: requested_plan.processing_height,
            display_width: requested_plan.display_width,
            display_height: requested_plan.display_height,
        });
    }
    let processor = &processor_lock.as_ref().unwrap().processor;

    let row_bytes = (width as usize)
        .checked_mul(pixel_bytes)
        .ok_or_else(|| "Oversized export row exceeds addressable memory".to_string())?;
    let mut band_buf = vec![
        0u8;
        row_bytes.checked_mul(band_tile_h as usize).ok_or_else(|| {
            "Oversized export band exceeds addressable memory".to_string()
        })?
    ];

    log::info!(
        "[{}] Tiled GPU upload for oversized {}x{} input (limit={}px, tile={}x{}, overlap={}px)",
        caller_id,
        width,
        height,
        max_dim,
        max_tile_dim,
        band_tile_h,
        overlap
    );

    let mut tile_y = 0u32;
    while tile_y < height {
        let tile_h = (height - tile_y).min(band_tile_h);
        let src_y = tile_y.saturating_sub(overlap);
        let src_bottom = tile_y
            .saturating_add(tile_h)
            .saturating_add(overlap)
            .min(height);
        let src_h = src_bottom - src_y;

        let mut tile_x = 0u32;
        while tile_x < width {
            let tile_w = (width - tile_x).min(max_tile_dim);
            let src_x = tile_x.saturating_sub(overlap);
            let src_right = tile_x
                .saturating_add(tile_w)
                .saturating_add(overlap)
                .min(width);
            let src_w = src_right - src_x;

            let sub = SubRegionGpuInput {
                source: base_image,
                x: src_x,
                y: src_y,
                width: src_w,
                height: src_h,
            };
            let tile_texture = context.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Oversized Tiled Input Texture"),
                size: wgpu::Extent3d {
                    width: src_w,
                    height: src_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: input_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            upload_source_to_texture_bounded(
                Some(&context.device),
                &context.queue,
                &tile_texture,
                &sub,
            )?;
            let tile_view = tile_texture.create_view(&wgpu::TextureViewDescriptor::default());

            let (tile_pixels, out_w, out_h, _, _) = processor.run(
                &tile_view,
                src_w,
                src_h,
                RenderRequest {
                    adjustments: request.adjustments,
                    mask_layers: crate::gpu_processing::MaskLayerProvider::empty(),
                    lut: request.lut.clone(),
                    roi: Some(Roi {
                        x: tile_x - src_x,
                        y: tile_y - src_y,
                        width: tile_w,
                        height: tile_h,
                    }),
                },
                GpuRenderOutput::CpuImage,
            )?;
            if (out_w, out_h) != (tile_w, tile_h) {
                return Err(format!(
                    "Oversized GPU tile returned {}x{}, expected {}x{}",
                    out_w, out_h, tile_w, tile_h
                ));
            }
            let tile_row_bytes = (tile_w as usize) * pixel_bytes;
            let dst_x_bytes = (tile_x as usize) * pixel_bytes;
            for r in 0..tile_h as usize {
                let src_off = r * tile_row_bytes;
                let dst_off = r * row_bytes + dst_x_bytes;
                band_buf[dst_off..dst_off + tile_row_bytes]
                    .copy_from_slice(&tile_pixels[src_off..src_off + tile_row_bytes]);
            }
            tile_x += tile_w;
        }

        for r in 0..tile_h as usize {
            let start = r * row_bytes;
            row_sink(&band_buf[start..start + row_bytes])?;
        }
        tile_y += tile_h;
    }

    log::info!(
        "[{}] Oversized {}x{} streamed via tiled GPU upload in {:?}",
        caller_id,
        width,
        height,
        start_time.elapsed()
    );
    Ok((width, height))
}

#[allow(clippy::too_many_arguments)]
pub fn process_and_stream_rgba_rows(
    context: &GpuContext,
    state: &tauri::State<AppState>,
    (base_image, transform_hash): (&dyn GpuInputSource, u64),
    mut request: RenderRequest,
    caller_id: &str,
    float_export: bool,
    release_input: bool,
    row_sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(u32, u32), String> {
    let (width, height) = base_image.dimensions();
    if width > context.limits.max_texture_dimension_2d
        || height > context.limits.max_texture_dimension_2d
    {
        return process_oversized_to_streamed_rows(
            context,
            state.inner(),
            base_image,
            request,
            float_export,
            caller_id,
            row_sink,
        );
    }
    let stream = prepare_stream(
        context,
        state.inner(),
        (base_image, transform_hash),
        &mut request.adjustments,
        float_export,
    )?;
    stream.run(request, caller_id, release_input, row_sink)
}

// The upload only borrows the CPU frame. Once complete, the locks and GPU
// texture have the lifetime of the application state, independent of the pixels.
pub(crate) struct PreparedStream<'a> {
    resources: LockedGpuResources<'a>,
    start_time: Instant,
}

pub(crate) fn prepare_stream<'a>(
    context: &GpuContext,
    state: &'a AppState,
    (base_image, transform_hash): (&dyn GpuInputSource, u64),
    adjustments: &mut crate::image_processing::AllAdjustments,
    float_export: bool,
) -> Result<PreparedStream<'a>, String> {
    let start_time = Instant::now();
    let (width, height) = base_image.dimensions();
    validate_render_dimensions(width, height, context.limits.max_texture_dimension_2d)?;
    populate_dehaze_airlight(adjustments, base_image);
    let _prepare = crate::export_timing::Stage::GpuPrepare.enter();
    let resources = lock_gpu_resources(
        context,
        state,
        base_image,
        transform_hash,
        false,
        float_export,
    )?;
    Ok(PreparedStream {
        resources,
        start_time,
    })
}

impl PreparedStream<'_> {
    pub(crate) fn run(
        self,
        request: RenderRequest,
        caller_id: &str,
        release_input: bool,
        row_sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(u32, u32), String> {
        let Self {
            resources: (processor_lock, mut cache_lock),
            start_time,
        } = self;
        let processor_state = processor_lock.as_ref().unwrap();
        let cache = cache_lock.as_ref().unwrap();
        let _render = crate::export_timing::Stage::GpuRender.enter();
        let mut timed_sink = |row: &[u8]| {
            let _write = crate::export_timing::Stage::Output.enter();
            row_sink(row)
        };
        let rendered = processor_state.processor.run(
            &cache.texture_view,
            cache.width,
            cache.height,
            request,
            GpuRenderOutput::StreamRows(&mut timed_sink),
        );
        // The next batch item usually has a different source. Keep the reusable
        // tile processor, but release this input before the next full RAW decode.
        // Drop it under the same lock so a newer preview cannot be evicted.
        if release_input {
            if let Ok(mut stage_cache) = processor_state.processor.stage_cache.lock() {
                stage_cache.invalidate();
            }
            drop(cache_lock.take());
        }
        let (_, out_width, out_height, _, _) = rendered?;

        log::info!(
            "[{}] {}x{} streamed from GPU tiles in {:?}",
            caller_id,
            out_width,
            out_height,
            start_time.elapsed()
        );
        Ok((out_width, out_height))
    }
}

/// Drop export-sized processor and input textures once all batch workers have
/// joined. The native display bind group owns its last presented output view,
/// so the visible frame remains valid until the next preview replaces it.
pub fn reclaim_gpu_resources_after_export(context: &GpuContext, state: &AppState) -> usize {
    reclaim_gpu_resources_internal(context, state, false)
}

/// Unconditionally drop cached GPU processor and input textures under critical
/// OS/driver memory pressure. Keeps the native display surface's last presented
/// view valid until the next preview frame replaces it.
pub fn reclaim_gpu_resources_under_pressure(context: &GpuContext, state: &AppState) -> usize {
    reclaim_gpu_resources_internal(context, state, true)
}

fn reclaim_gpu_resources_internal(context: &GpuContext, state: &AppState, force: bool) -> usize {
    let mut processor_lock = state.gpu_processor.lock().unwrap();
    let processor_bytes = processor_lock
        .as_ref()
        .map(|processor| {
            processor.texture_plan().logical_texture_bytes_for_output(
                processor
                    .processor
                    .tile_output_texture
                    .format()
                    .block_copy_size(None)
                    .unwrap_or(4) as usize,
            )
        })
        .unwrap_or(0);

    let mut cache_lock = state.gpu_image_cache.lock().unwrap();
    let input_bytes = cache_lock
        .as_ref()
        .map(|cache| {
            (cache.width as usize)
                .saturating_mul(cache.height as usize)
                .saturating_mul(cache.texture.format().block_copy_size(None).unwrap_or(8) as usize)
        })
        .unwrap_or(0);

    if !force && !should_reclaim_gpu_resources(processor_bytes, input_bytes) {
        return 0;
    }

    drop(processor_lock.take());
    drop(cache_lock.take());
    drop(cache_lock);
    drop(processor_lock);

    let released_bytes = processor_bytes.saturating_add(input_bytes);
    if released_bytes > 0 {
        let _ = context.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_millis(500)),
        });
        log::info!(
            "Released {} logical bytes of {} GPU resources",
            released_bytes,
            if force {
                "memory-pressure"
            } else {
                "export high-water"
            }
        );
    }
    released_bytes
}

fn encode_analytics_readback(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    bounds: Roi,
) -> (wgpu::Buffer, u32, u32) {
    let unpadded_bytes_per_row = 4 * bounds.width;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let output_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Async Analytics Readback Buffer"),
        size: u64::from(padded_bytes_per_row) * u64::from(bounds.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: bounds.x,
                y: bounds.y,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &output_buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(bounds.height),
            },
        },
        wgpu::Extent3d {
            width: bounds.width,
            height: bounds.height,
            depth_or_array_layers: 1,
        },
    );

    (output_buffer, padded_bytes_per_row, unpadded_bytes_per_row)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn process_and_get_dynamic_image_inner(
    context: &GpuContext,
    state: &tauri::State<AppState>,
    base_image: &dyn GpuInputSource,
    transform_hash: u64,
    mut request: RenderRequest,
    caller_id: &str,
    output_to_display: bool,
    analytics_config: Option<crate::AnalyticsConfig>,
) -> Result<Arc<DynamicImage>, String> {
    let start_time = Instant::now();
    let (width, height) = base_image.dimensions();
    let device = &context.device;
    let queue = &context.queue;

    let max_dim = context.limits.max_texture_dimension_2d;
    if !output_to_display && request.roi.is_none() && (width > max_dim || height > max_dim) {
        let total_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "Oversized output image exceeds addressable memory".to_string())?;
        let mut pixels = Vec::with_capacity(total_bytes);
        process_oversized_to_streamed_rows(
            context,
            state.inner(),
            base_image,
            request,
            false,
            caller_id,
            &mut |row| {
                pixels.extend_from_slice(row);
                Ok(())
            },
        )?;
        let rgba_buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, pixels)
            .ok_or_else(|| "Failed to assemble oversized RGBA8 output image".to_string())?;
        return Ok(Arc::new(DynamicImage::ImageRgba8(rgba_buffer)));
    }

    validate_render_dimensions(width, height, max_dim)?;

    populate_dehaze_airlight(&mut request.adjustments, base_image);
    let prepare = crate::export_timing::Stage::GpuPrepare.enter();
    let (processor_lock, cache_lock) = lock_gpu_resources(
        context,
        state.inner(),
        base_image,
        transform_hash,
        output_to_display,
        false,
    )?;
    let processor_state = processor_lock.as_ref().unwrap();
    drop(prepare);
    let _render = crate::export_timing::Stage::GpuRender.enter();
    let processor = &processor_state.processor;
    let cache = cache_lock.as_ref().unwrap();

    let render_output = || {
        if output_to_display {
            GpuRenderOutput::NativeDisplay
        } else {
            GpuRenderOutput::CpuImage
        }
    };
    let mut async_readback = None;
    let mut clean_pixels = None;

    let global = &request.adjustments.global;
    let has_display_overlay =
        global.show_clipping != 0 || (global.hdr_mode == 1 && global.hdr_visualize_ranges != 0);
    if analytics_config.is_some() && has_display_overlay {
        let mut adjustments = request.adjustments;
        adjustments.global.show_clipping = 0;
        adjustments.global.hdr_visualize_ranges = 0;
        let (pixels, width, height, x, y) = processor.run(
            &cache.texture_view,
            cache.width,
            cache.height,
            RenderRequest {
                adjustments,
                mask_layers: request.mask_layers,
                lut: request.lut.clone(),
                roi: request.roi,
            },
            render_output(),
        )?;

        if output_to_display {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Clean Analytics Readback Encoder"),
            });
            async_readback = Some(encode_analytics_readback(
                device,
                &mut encoder,
                &processor.working_texture,
                Roi {
                    x,
                    y,
                    width,
                    height,
                },
            ));
            // Copy the unmarked pixels before the display pass overwrites the working texture.
            queue.submit(Some(encoder.finish()));
        } else {
            clean_pixels = Some(pixels);
        }
    }

    let (processed_pixels, out_w, out_h, out_x, out_y) = processor.run(
        &cache.texture_view,
        cache.width,
        cache.height,
        request,
        render_output(),
    )?;

    if output_to_display {
        let mut final_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Final Passes Encoder"),
        });
        if analytics_config.is_some() && async_readback.is_none() {
            async_readback = Some(encode_analytics_readback(
                device,
                &mut final_encoder,
                &processor.working_texture,
                Roi {
                    x: out_x,
                    y: out_y,
                    width: out_w,
                    height: out_h,
                },
            ));
        }
        final_encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &processor.working_texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: out_x,
                    y: out_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &processor.output_texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: out_x,
                    y: out_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(final_encoder.finish()));
    }

    let mut immediate_analytics = None;
    if let Some(analytics) = analytics_config {
        if let Some((output_buffer, padded_bytes_per_row, unpadded_bytes_per_row)) = async_readback
        {
            let device_clone = context.device.clone();

            std::thread::spawn(move || {
                let buffer_slice = output_buffer.slice(..);
                let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();

                buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
                    let _ = tx.send(result);
                });

                if let Err(e) = device_clone.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(std::time::Duration::from_secs(60)),
                }) {
                    log::error!("Async analytics readback poll failed: {}", e);
                    return;
                }

                if let Ok(Ok(())) = rx.recv() {
                    let padded_data = match buffer_slice.get_mapped_range() {
                        Ok(range) => range.to_vec(),
                        Err(e) => {
                            log::error!("Failed to get mapped GPU buffer range: {}", e);
                            return;
                        }
                    };
                    output_buffer.unmap();

                    let mut unpadded_data =
                        Vec::with_capacity((unpadded_bytes_per_row * out_h) as usize);
                    if padded_bytes_per_row == unpadded_bytes_per_row {
                        unpadded_data = padded_data;
                    } else {
                        for chunk in padded_data.chunks(padded_bytes_per_row as usize) {
                            unpadded_data
                                .extend_from_slice(&chunk[..unpadded_bytes_per_row as usize]);
                        }
                    }

                    if let Some(img_buf) =
                        ImageBuffer::<Rgba<u8>, _>::from_raw(out_w, out_h, unpadded_data)
                    {
                        let dynamic_img = DynamicImage::ImageRgba8(img_buf);
                        let _ = analytics.sender.send(crate::AnalyticsJob {
                            path: analytics.path,
                            image: std::sync::Arc::new(dynamic_img),
                            compute_waveform: analytics.compute_waveform,
                            active_waveform_channel: analytics.active_waveform_channel,
                        });
                    }
                }
            });
        } else {
            immediate_analytics = Some(analytics);
        }
    }

    if output_to_display
        && let Ok(mut display_lock) = context.display.lock()
        && let Some(display) = display_lock.as_mut()
    {
        display.latest_transform.image_size = [width as f32, height as f32];
        display.latest_transform.texture_size = [
            processor_state.display_width as f32,
            processor_state.display_height as f32,
        ];

        queue.write_buffer(
            &display.transform_buffer,
            0,
            bytemuck::bytes_of(&display.latest_transform),
        );

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &display.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: display.transform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&processor.output_texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&display.sampler),
                },
            ],
            label: None,
        });
        display.current_bind_group = Some(bind_group);
        display.render(device, queue);
    }

    if output_to_display {
        let duration = start_time.elapsed();
        let fps = 1.0 / duration.as_secs_f64();
        log::info!(
            "[{}] {}x{} native WGPU display updated in {:?} ({:.2} FPS)",
            caller_id,
            width,
            height,
            duration,
            fps
        );
        return Ok(Arc::new(DynamicImage::new_rgba8(0, 0)));
    }

    let duration = start_time.elapsed();
    let fps = 1.0 / duration.as_secs_f64();
    log::info!(
        "[{}] {}x{} processed (ROI: {}x{}) on GPU in {:?} ({:.2} FPS)",
        caller_id,
        width,
        height,
        out_w,
        out_h,
        duration,
        fps
    );

    let img_buf = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(out_w, out_h, processed_pixels)
        .ok_or("Failed to create image buffer from GPU data")?;
    let shared_image = Arc::new(DynamicImage::ImageRgba8(img_buf));

    if let Some(analytics) = immediate_analytics {
        let image = if let Some(pixels) = clean_pixels {
            let img_buf = ImageBuffer::from_raw(out_w, out_h, pixels)
                .ok_or("Failed to create image buffer from clean GPU data")?;
            Arc::new(DynamicImage::ImageRgba8(img_buf))
        } else {
            Arc::clone(&shared_image)
        };
        let _ = analytics.sender.send(crate::AnalyticsJob {
            path: analytics.path,
            image,
            compute_waveform: analytics.compute_waveform,
            active_waveform_channel: analytics.active_waveform_channel,
        });
    }

    Ok(shared_image)
}

#[test]
fn render_dimensions_accept_device_limit_but_reject_either_oversized_axis() {
    assert!(validate_render_dimensions(4096, 4096, 4096).is_ok());
    for (w, h) in [(4097, 32), (32, 4097)] {
        let error = validate_render_dimensions(w, h, 4096).unwrap_err();
        assert!(error.contains(&format!("{w}x{h}")));
        assert!(error.contains("GPU limit is 4096"));
    }
}

#[cfg(test)]
mod dehaze_airlight_tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn warm_scene_produces_warm_adaptive_airlight() {
        let warm = DynamicImage::ImageRgb32F(ImageBuffer::from_pixel(
            32,
            32,
            Rgb([0.92_f32, 0.72_f32, 0.45_f32]),
        ));
        let airlight = estimate_dehaze_atmospheric_light(&warm, true);
        assert!(airlight[0] > airlight[1] && airlight[1] > airlight[2]);
        assert!((0.25..=1.0).contains(&airlight[2]));
    }

    #[test]
    fn dark_scene_falls_back_to_default_airlight() {
        let black = DynamicImage::ImageRgb32F(ImageBuffer::from_pixel(
            16,
            16,
            Rgb([0.0_f32, 0.0_f32, 0.0_f32]),
        ));
        assert_eq!(
            estimate_dehaze_atmospheric_light(&black, true),
            DEFAULT_DEHAZE_AIRLIGHT
        );
    }
}
