use image::DynamicImage;
use std::borrow::Cow;

use crate::app_state::AppState;
use crate::cache_utils::{BudgetedCache, estimate_json_value_bytes};
use crate::image_processing::{
    CompositeGeometryRows, Crop, IntoCowImage, apply_coarse_rotation, apply_crop, apply_flip,
    apply_geometry_warp, apply_rotation, get_geometry_params_from_json,
};

pub fn hydrate_sub_masks(
    sub_masks: &mut Vec<serde_json::Value>,
    cache: &mut BudgetedCache<String, serde_json::Value>,
) {
    for sub_mask in sub_masks {
        let id = sub_mask
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        if id.is_empty() {
            continue;
        }

        if let Some(params) = sub_mask
            .get_mut("parameters")
            .and_then(|p| p.as_object_mut())
        {
            let keys_to_check = ["mask_data_base64", "maskDataBase64"];
            for key in keys_to_check {
                if params.contains_key(key) {
                    let val = params.get(key).unwrap();
                    if !val.is_null() {
                        cache.insert(id.clone(), val.clone(), estimate_json_value_bytes(val));
                    } else if let Some(cached_data) = cache.get(&id) {
                        params.insert(key.to_string(), cached_data.clone());
                    }
                }
            }
        }
    }
}

pub fn hydrate_adjustments(state: &tauri::State<AppState>, adjustments: &mut serde_json::Value) {
    let mut cache = state.patch_cache.lock().unwrap();

    if let Some(patches) = adjustments
        .get_mut("aiPatches")
        .and_then(|v| v.as_array_mut())
    {
        for patch in patches {
            let id = patch
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();

            let is_stroke_cleanup = patch
                .get("subMasks")
                .and_then(|masks| masks.as_array())
                .is_some_and(|masks| {
                    masks.iter().any(|mask| {
                        matches!(
                            mask.get("type").and_then(|kind| kind.as_str()),
                            Some("remove-line" | "reduce-reflection" | "red-eye" | "pet-eye")
                        )
                    })
                });
            if !id.is_empty() && !is_stroke_cleanup {
                let has_data = patch.get("patchData").is_some_and(|v| !v.is_null());

                if has_data {
                    if let Some(data) = patch.get("patchData") {
                        cache.insert(id.clone(), data.clone(), estimate_json_value_bytes(data));
                    }
                } else if let Some(cached_data) = cache.get(&id) {
                    patch["patchData"] = cached_data.clone();
                }
            }

            if let Some(sub_masks) = patch.get_mut("subMasks").and_then(|v| v.as_array_mut()) {
                hydrate_sub_masks(sub_masks, &mut cache);
            }
        }
    }

    if let Some(masks) = adjustments.get_mut("masks").and_then(|v| v.as_array_mut()) {
        for mask_container in masks {
            if let Some(sub_masks) = mask_container
                .get_mut("subMasks")
                .and_then(|v| v.as_array_mut())
            {
                hydrate_sub_masks(sub_masks, &mut cache);
            }
        }
    }
}

pub fn apply_all_transformations<'a, I: IntoCowImage<'a>>(
    image: I,
    adjustments: &serde_json::Value,
) -> (Cow<'a, DynamicImage>, (f32, f32)) {
    let start_time = std::time::Instant::now();
    let image = image.into_cow();

    let orientation_steps = adjustments["orientationSteps"].as_u64().unwrap_or(0) as u8;
    let rotation_degrees = adjustments["rotation"].as_f64().unwrap_or(0.0) as f32;
    let flip_horizontal = adjustments["flipHorizontal"].as_bool().unwrap_or(false);
    let flip_vertical = adjustments["flipVertical"].as_bool().unwrap_or(false);
    let lens_blur_enabled = adjustments["lensBlurEnabled"].as_bool().unwrap_or(false);
    let crop_data: Option<Crop> = serde_json::from_value(adjustments["crop"].clone()).ok();
    let crop_json = serde_json::to_value(crop_data).unwrap_or(serde_json::Value::Null);
    let unscaled_crop_offset = crop_data.map_or((0.0, 0.0), |c| (c.x as f32, c.y as f32));

    // When fine rotation is active and lens blur is disabled, collapse geometry warp,
    // coarse rotation, flip, fine rotation, and crop into one single-pass composite
    // resampling kernel shared with full-resolution export.
    if !lens_blur_enabled && rotation_degrees % 360.0 != 0.0 {
        let geometry_params = get_geometry_params_from_json(adjustments);
        let composite = CompositeGeometryRows::new_borrowed(
            image.as_ref(),
            geometry_params,
            orientation_steps,
            flip_horizontal,
            flip_vertical,
            rotation_degrees,
            &crop_json,
        );
        let output = composite.materialize();
        let total_duration = start_time.elapsed();
        log::info!(
            "apply_all_transformations (single-pass composite) took {:.2?}",
            total_duration
        );
        return (Cow::Owned(output), unscaled_crop_offset);
    }

    let warped_image = apply_geometry_warp(image, adjustments);
    let blurred_image = crate::lens_blur::apply_lens_blur(warped_image, adjustments);

    let coarse_rotated_image = apply_coarse_rotation(blurred_image, orientation_steps);
    let flipped_image = apply_flip(coarse_rotated_image, flip_horizontal, flip_vertical);
    let rotated_image = apply_rotation(flipped_image, rotation_degrees);
    let cropped_image = apply_crop(rotated_image, &crop_json);

    let total_duration = start_time.elapsed();
    log::info!("apply_all_transformations took {:.2?}", total_duration);

    (cropped_image, unscaled_crop_offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, Rgb, RgbImage};

    fn coordinate_image(width: u32, height: u32) -> DynamicImage {
        let mut image = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                image.put_pixel(x, y, Rgb([x as u8 * 20, y as u8 * 30, 11]));
            }
        }
        DynamicImage::ImageRgb8(image)
    }

    #[test]
    fn transformation_pipeline_applies_source_pixel_crop_and_reports_offset() {
        let source = coordinate_image(6, 4);
        let adjustments = serde_json::json!({
            "crop": { "unit": "px", "x": 1.0, "y": 1.0, "width": 3.0, "height": 2.0 }
        });

        let (output, offset) = apply_all_transformations(&source, &adjustments);

        assert_eq!(output.dimensions(), (3, 2));
        assert_eq!(offset, (1.0, 1.0));
        assert_eq!(output.get_pixel(0, 0), source.get_pixel(1, 1));
        assert_eq!(output.get_pixel(2, 1), source.get_pixel(3, 2));
    }

    #[test]
    fn crop_coordinates_follow_coarse_rotation_and_flip() {
        let source = coordinate_image(4, 3);
        let adjustments = serde_json::json!({
            "orientationSteps": 1,
            "flipHorizontal": true,
            "crop": { "unit": "px", "x": 1.0, "y": 1.0, "width": 2.0, "height": 2.0 }
        });

        let (output, offset) = apply_all_transformations(&source, &adjustments);

        assert_eq!(output.dimensions(), (2, 2));
        assert_eq!(offset, (1.0, 1.0));
        let expected = source.rotate90().fliph().crop_imm(1, 1, 2, 2);
        assert_eq!(output.to_rgba8(), expected.to_rgba8());
    }

    #[test]
    fn transformation_pipeline_applies_projection_and_perspective_before_export_crop() {
        let source = coordinate_image(10, 8);
        let adjustments = serde_json::json!({
            "transformProjection": 65.0,
            "transformVertical": 35.0,
            "transformHorizontal": -20.0,
            "sectionVisibility": { "geometry": true, "optics": true },
            "crop": { "unit": "px", "x": 2.0, "y": 2.0, "width": 5.0, "height": 4.0 }
        });

        let (output, offset) = apply_all_transformations(&source, &adjustments);
        let identity_crop = source.crop_imm(2, 2, 5, 4);

        assert_eq!(output.dimensions(), (5, 4));
        assert_eq!(offset, (2.0, 2.0));
        assert_ne!(output.to_rgba8(), identity_crop.to_rgba8());
    }

    #[test]
    fn bounded_patch_cache_hydrates_and_enforces_byte_budget() {
        let mut cache = BudgetedCache::new(16, 256);
        let payload_a = "a".repeat(120);
        let payload_b = "b".repeat(120);
        let mut sub_masks = vec![
            serde_json::json!({
                "id": "sm-a",
                "parameters": { "maskDataBase64": payload_a }
            }),
            serde_json::json!({
                "id": "sm-b",
                "parameters": { "maskDataBase64": payload_b }
            }),
        ];
        hydrate_sub_masks(&mut sub_masks, &mut cache);
        // Budget is 256 B; two ~144 B strings cannot coexist, so oldest ("sm-a") evicts.
        assert!(cache.get("sm-b").is_some());
        assert!(cache.get("sm-a").is_none());

        let mut null_sub_masks = vec![serde_json::json!({
            "id": "sm-b",
            "parameters": { "maskDataBase64": null }
        })];
        hydrate_sub_masks(&mut null_sub_masks, &mut cache);
        assert_eq!(
            null_sub_masks[0]["parameters"]["maskDataBase64"].as_str(),
            Some(payload_b.as_str())
        );
    }
}
