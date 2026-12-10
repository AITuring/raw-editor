//! Transformed preview images and the full-resolution warp cache.
//!
//! The transformed full-resolution image is cached per transform hash and shares
//! the decoded original when no transform applies.

use crate::adjustment_utils::apply_all_transformations;
use crate::app_state::AppState;
use crate::app_state::LoadedImage;
use crate::cache_utils::calculate_geometry_hash;
use crate::cache_utils::calculate_transform_hash;
use crate::image_loader::composite_patches_on_image;
use crate::image_processing::GeometryParams;
use crate::image_processing::GeometryWarpSampler;
use crate::image_processing::downscale_preview_image;
use crate::image_processing::get_geometry_params_from_json;
use image::DynamicImage;
use image::GenericImageView;
use image::RgbImage;
use image::Rgba;
use std::borrow::Cow;
use std::sync::Arc;

use super::get_original_image;

/// Maximum long-side dimension for the warped RGB8 proxy consumed by AI mask models
/// (SAM 1024px, Depth 518px, U2Net / SkySeg 320px). Keeping the proxy <= 1024px (~2.1 MB)
/// replaces the legacy 60MP full-resolution warped frame cache (~963.5 MB) with a >99.7% reduction.
pub const AI_WARPED_PROXY_MAX_EDGE: u32 = 1024;

pub type TransformedPreview = (Arc<DynamicImage>, f32, (f32, f32));

pub fn generate_transformed_preview(
    state: &tauri::State<AppState>,
    loaded_image: &LoadedImage,
    adjustments: &serde_json::Value,
    preview_dim: u32,
) -> Result<TransformedPreview, String> {
    let transform_hash = calculate_transform_hash(adjustments);

    let (transformed_full_res, unscaled_crop_offset) = {
        let mut cache_lock = state.full_transformed_cache.lock().unwrap();
        if let Some((hash, img, offset)) = cache_lock.as_ref() {
            if *hash == transform_hash {
                (Arc::clone(img), *offset)
            } else {
                let (arc_img, offset) = compute_full_transformed_res(loaded_image, adjustments)?;
                *cache_lock = Some((transform_hash, Arc::clone(&arc_img), offset));
                (arc_img, offset)
            }
        } else {
            let (arc_img, offset) = compute_full_transformed_res(loaded_image, adjustments)?;
            *cache_lock = Some((transform_hash, Arc::clone(&arc_img), offset));
            (arc_img, offset)
        }
    };

    let (full_res_w, full_res_h) = transformed_full_res.dimensions();

    let final_preview_base = if full_res_w > preview_dim || full_res_h > preview_dim {
        Arc::new(downscale_preview_image(
            &transformed_full_res,
            preview_dim,
            preview_dim,
        ))
    } else {
        Arc::clone(&transformed_full_res)
    };

    let scale_for_gpu = if full_res_w > 0 {
        final_preview_base.width() as f32 / full_res_w as f32
    } else {
        1.0
    };

    Ok((final_preview_base, scale_for_gpu, unscaled_crop_offset))
}

pub(super) fn compute_full_transformed_res(
    loaded_image: &LoadedImage,
    adjustments: &serde_json::Value,
) -> Result<(Arc<DynamicImage>, (f32, f32)), String> {
    let has_patches = adjustments
        .get("aiPatches")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    let patched_original_image = if has_patches {
        Cow::Owned(
            composite_patches_on_image(&loaded_image.image, adjustments)
                .map_err(|e| format!("Failed to composite AI patches: {}", e))?,
        )
    } else {
        Cow::Borrowed(loaded_image.image.as_ref())
    };

    let (transformed_img, offset) = apply_all_transformations(patched_original_image, adjustments);
    Ok((
        transformed_image_into_arc(transformed_img, &loaded_image.image),
        offset,
    ))
}

pub(super) fn transformed_image_into_arc<'a>(
    image: Cow<'a, DynamicImage>,
    original: &'a Arc<DynamicImage>,
) -> Arc<DynamicImage> {
    match image {
        Cow::Borrowed(borrowed) if std::ptr::eq(borrowed, original.as_ref()) => {
            Arc::clone(original)
        }
        Cow::Borrowed(borrowed) => Arc::new(borrowed.clone()),
        Cow::Owned(owned) => Arc::new(owned),
    }
}

pub(crate) fn compute_ai_proxy_dimensions(width: u32, height: u32) -> (u32, u32) {
    let long_side = width.max(height).max(1);
    if long_side <= AI_WARPED_PROXY_MAX_EDGE {
        return (width.max(1), height.max(1));
    }
    let scale = AI_WARPED_PROXY_MAX_EDGE as f64 / long_side as f64;
    let proxy_w = ((width as f64 * scale).round() as u32).clamp(1, AI_WARPED_PROXY_MAX_EDGE);
    let proxy_h = ((height as f64 * scale).round() as u32).clamp(1, AI_WARPED_PROXY_MAX_EDGE);
    (proxy_w, proxy_h)
}

pub(crate) fn sample_ai_warped_proxy(
    image: &DynamicImage,
    is_raw: bool,
    params: GeometryParams,
) -> (DynamicImage, (u32, u32)) {
    let (orig_w, orig_h) = image.dimensions();
    let (proxy_w, proxy_h) = compute_ai_proxy_dimensions(orig_w, orig_h);
    let sampler = GeometryWarpSampler::new_with_raw_display(image, params, is_raw);

    let mut rgb = RgbImage::new(proxy_w, proxy_h);
    let mut points = Vec::with_capacity(proxy_w as usize);
    let mut sampled = vec![Rgba([0u8, 0, 0, 255]); proxy_w as usize];
    let scale_x = orig_w as f32 / proxy_w as f32;
    let scale_y = orig_h as f32 / proxy_h as f32;
    let max_x = orig_w.saturating_sub(1);
    let max_y = orig_h.saturating_sub(1);

    for py in 0..proxy_h {
        let src_y = (((py as f32 + 0.5) * scale_y).floor() as u32).min(max_y);
        points.clear();
        for px in 0..proxy_w {
            let src_x = (((px as f32 + 0.5) * scale_x).floor() as u32).min(max_x);
            points.push((src_x, src_y));
        }
        sampler.sample_rgba8_points(&points, &mut sampled);
        let row_start = (py as usize) * (proxy_w as usize) * 3;
        let dst_row = &mut rgb.as_mut()[row_start..row_start + (proxy_w as usize) * 3];
        for (dst_px, src_px) in dst_row.chunks_exact_mut(3).zip(&sampled) {
            dst_px.copy_from_slice(&src_px.0[..3]);
        }
    }

    (DynamicImage::ImageRgb8(rgb), (orig_w, orig_h))
}

/// Returns a bounded (`<= 1024px`) geometry-warped, display-matched RGB8 proxy image
/// together with the true full-resolution `(width, height)` canvas dimensions.
pub fn get_cached_ai_warped_preview(
    state: &tauri::State<AppState>,
    js_adjustments: &serde_json::Value,
) -> Result<(Arc<DynamicImage>, (u32, u32)), String> {
    let geo_hash = calculate_geometry_hash(js_adjustments);

    let cached_warped = {
        let cache_lock = state.ai_warped_preview_cache.lock().unwrap();
        if let Some((hash, img, full_dims)) = cache_lock.as_ref()
            && *hash == geo_hash
        {
            Some((Arc::clone(img), *full_dims))
        } else {
            None
        }
    };
    if let Some(cached) = cached_warped {
        return Ok(cached);
    }

    let (base_arc, is_raw) = get_original_image(state)?;
    let params = get_geometry_params_from_json(js_adjustments);
    let (proxy_image, full_dims) = sample_ai_warped_proxy(base_arc.as_ref(), is_raw, params);
    let proxy_arc = Arc::new(proxy_image);

    {
        let mut cache_lock = state.ai_warped_preview_cache.lock().unwrap();
        *cache_lock = Some((geo_hash, Arc::clone(&proxy_arc), full_dims));
    }

    Ok((proxy_arc, full_dims))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_processing::raw_default_display_channel;

    #[test]
    fn ai_warped_proxy_bounds_dimensions_and_fuses_raw_display() {
        assert_eq!(compute_ai_proxy_dimensions(9_504, 6_336), (1024, 683));
        assert_eq!(compute_ai_proxy_dimensions(6_336, 9_504), (683, 1024));
        assert_eq!(compute_ai_proxy_dimensions(640, 480), (640, 480));

        let raw_img = DynamicImage::ImageRgb32F(image::Rgb32FImage::from_fn(2048, 1024, |x, y| {
            image::Rgb([(x as f32 + 1.0) / 2049.0, (y as f32 + 1.0) / 1025.0, 0.25])
        }));
        let (proxy, full_dims) = sample_ai_warped_proxy(&raw_img, true, GeometryParams::default());
        assert_eq!(full_dims, (2048, 1024));
        assert_eq!(proxy.dimensions(), (1024, 512));
        let rgb = proxy.as_rgb8().expect("AI proxy must be compact RGB8");
        assert!(rgb.as_raw().len() <= 1024 * 1024 * 3);
        let center_px = rgb.get_pixel(512, 256).0;
        let expected_b = (raw_default_display_channel(0.25) * 255.0).round() as u8;
        assert!(
            center_px[2].abs_diff(expected_b) <= 1,
            "AI proxy must apply RAW display curve: got {}, expected {expected_b}",
            center_px[2]
        );
    }
}
