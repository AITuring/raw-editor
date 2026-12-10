//! Crop and geometry previews and the crop analysis commands.
//!
//! Uncropped, original-transformed and geometry-transform previews, straighten
//! and Upright analysis, and access to the loaded original image.

use crate::adjustment_utils::hydrate_adjustments;
use crate::app_settings::load_settings;
use crate::app_state::AppState;
use crate::app_state::SharedMaskBitmap;
use crate::cache_utils::GEOMETRY_KEYS;
use crate::cache_utils::calculate_full_job_hash;
use crate::cache_utils::calculate_visual_hash;
use crate::cache_utils::dynamic_image_weight;
use crate::color_management::srgb_preview_encoder;
use crate::crop_analysis::StraightenAnalysis;
use crate::crop_analysis::UprightAnalysis;
use crate::crop_analysis::UprightMode;
use crate::image_loader::composite_patches_on_image;
use crate::image_processing::GeometryParams;
use crate::image_processing::MaskLayerProvider;
use crate::image_processing::RenderRequest;
use crate::image_processing::apply_coarse_rotation;
use crate::image_processing::apply_cpu_default_raw_processing;
use crate::image_processing::apply_flip;
use crate::image_processing::apply_geometry_warp;
use crate::image_processing::downscale_f32_image;
use crate::image_processing::get_all_adjustments_from_json;
use crate::image_processing::get_or_init_gpu_context;
use crate::image_processing::process_and_get_dynamic_image;
use crate::image_processing::resolve_tonemapper_override_from_handle;
use crate::image_processing::warp_image_geometry;
use crate::mask_generation::MaskDefinition;
use crate::mask_generation::get_cached_or_generate_mask;
use image::DynamicImage;
use image::GenericImageView;
use image::Rgba;
use imageproc::drawing::draw_line_segment_mut;
use imageproc::edges::canny;
use imageproc::hough::LineDetectionOptions;
use imageproc::hough::detect_lines;
use imgref::ImgRef;
use mozjpeg_rs::Preset;
use mozjpeg_rs::Subsampling;
use rgb::{FromSlice, RGBA8};
use std::borrow::Cow;
use tauri::Manager;
use tauri::ipc::Response;

use super::{crop_analysis, lut_processing, preview_cache::compute_full_transformed_res};

#[tauri::command]
pub(super) async fn generate_uncropped_preview(
    js_adjustments: serde_json::Value,
    path: String,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
) -> Result<Response, String> {
    let context = get_or_init_gpu_context(&state, &app_handle)?;
    let mut adjustments_clone = js_adjustments.clone();
    hydrate_adjustments(&state, &mut adjustments_clone);

    let loaded_image = state
        .original_image
        .lock()
        .unwrap()
        .as_ref()
        .filter(|loaded| loaded.path == path)
        .cloned()
        .ok_or("The selected image is still loading")?;

    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let state = app_handle.state::<AppState>();
        let path = loaded_image.path.clone();
        let is_raw = loaded_image.is_raw;
        let unique_hash = calculate_full_job_hash(&path, &adjustments_clone);
        let settings = load_settings(app_handle.clone()).unwrap_or_default();
        let preview_dim = settings.editor_preview_resolution.unwrap_or(1920);
        let has_patches = adjustments_clone
            .get("aiPatches")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        let patched_image = if has_patches {
            Cow::Owned(
                composite_patches_on_image(&loaded_image.image, &adjustments_clone).unwrap_or_else(
                    |e| {
                        eprintln!("Failed to composite patches for uncropped preview: {}", e);
                        loaded_image.image.as_ref().clone()
                    },
                ),
            )
        } else {
            Cow::Borrowed(loaded_image.image.as_ref())
        };

        let (source_width, source_height) = patched_image.dimensions();
        let preview_source = if source_width > preview_dim || source_height > preview_dim {
            Cow::Owned(downscale_f32_image(
                patched_image.as_ref(),
                preview_dim,
                preview_dim,
            ))
        } else {
            patched_image
        };

        // Geometry is resolution invariant because its perspective and offset
        // terms are normalized by the image dimensions. Warping the static
        // preview instead of a 40-60 MP original keeps crop sliders responsive
        // while the full-resolution export continues through the same mapping.
        let warped_image = apply_geometry_warp(preview_source, &adjustments_clone);
        let blurred_image = crate::lens_blur::apply_lens_blur(warped_image, &adjustments_clone);
        let orientation_steps = adjustments_clone["orientationSteps"].as_u64().unwrap_or(0) as u8;
        let coarse_rotated_image = apply_coarse_rotation(blurred_image, orientation_steps);

        let flip_horizontal = adjustments_clone["flipHorizontal"]
            .as_bool()
            .unwrap_or(false);
        let flip_vertical = adjustments_clone["flipVertical"].as_bool().unwrap_or(false);

        let flipped_image =
            apply_flip(coarse_rotated_image, flip_horizontal, flip_vertical).into_owned();

        let full_oriented_width = if orientation_steps % 2 == 1 {
            source_height
        } else {
            source_width
        };
        let scale_for_gpu = if full_oriented_width > 0 {
            flipped_image.width() as f32 / full_oriented_width as f32
        } else {
            1.0
        };
        let processing_base = flipped_image;

        let (preview_width, preview_height) = processing_base.dimensions();

        let mask_definitions: Vec<MaskDefinition> = adjustments_clone
            .get("masks")
            .and_then(|m| serde_json::from_value(m.clone()).ok())
            .unwrap_or_default();

        let mask_bitmaps: Vec<SharedMaskBitmap> = mask_definitions
            .iter()
            .filter_map(|def| {
                get_cached_or_generate_mask(
                    &state,
                    def,
                    preview_width,
                    preview_height,
                    scale_for_gpu,
                    (0.0, 0.0),
                    &adjustments_clone,
                )
            })
            .collect();

        let tm_override = resolve_tonemapper_override_from_handle(&app_handle, is_raw);
        let uncropped_adjustments =
            get_all_adjustments_from_json(&adjustments_clone, is_raw, tm_override);
        let lut = lut_processing::resolve_lut_for_adjustments(&state, &adjustments_clone);

        let processed_image = process_and_get_dynamic_image(
            &context,
            &state,
            &processing_base,
            unique_hash,
            RenderRequest {
                adjustments: uncropped_adjustments,
                mask_layers: MaskLayerProvider::CachedFull(&mask_bitmaps),
                lut,
                roi: None,
            },
            "generate_uncropped_preview",
        )?;

        let (width, height) = processed_image.dimensions();
        let rgba_pixels = processed_image.to_rgba8();
        let mut rgb_pixels = Vec::with_capacity((width * height * 3) as usize);
        for (index, pixel) in rgba_pixels.pixels().enumerate() {
            let x = index as u32 % width;
            let y = index as u32 / width;
            let checker = if ((x / 12) + (y / 12)).is_multiple_of(2) {
                35u8
            } else {
                47u8
            };
            let alpha = pixel[3] as u16;
            let inverse_alpha = 255 - alpha;
            for channel in 0..3 {
                let composited =
                    (pixel[channel] as u16 * alpha + checker as u16 * inverse_alpha + 127) / 255;
                rgb_pixels.push(composited as u8);
            }
        }
        let encoded = srgb_preview_encoder(Preset::BaselineFastest)
            .quality(82)
            .encode_rgb(&rgb_pixels, width, height)
            .map_err(|error| {
                format!("Failed to encode uncropped preview with mozjpeg-rs: {error}")
            })?;
        Ok(encoded)
    })
    .await
    .map_err(|e| format!("Uncropped preview worker failed: {}", e))??;

    Ok(Response::new(bytes))
}

#[tauri::command]
pub(super) async fn analyze_crop_straighten(
    js_adjustments: serde_json::Value,
    state: tauri::State<'_, AppState>,
) -> Result<StraightenAnalysis, String> {
    let mut adjustments_clone = js_adjustments;
    hydrate_adjustments(&state, &mut adjustments_clone);

    let loaded_image = state
        .original_image
        .lock()
        .unwrap()
        .clone()
        .ok_or("No original image loaded")?;

    tokio::task::spawn_blocking(move || {
        let mut analysis_image = downscale_f32_image(loaded_image.image.as_ref(), 1200, 1200);
        if loaded_image.is_raw {
            apply_cpu_default_raw_processing(&mut analysis_image);
        }

        let warped_image = apply_geometry_warp(Cow::Owned(analysis_image), &adjustments_clone);
        let orientation_steps = adjustments_clone["orientationSteps"].as_u64().unwrap_or(0) as u8;
        let coarse_rotated_image = apply_coarse_rotation(warped_image, orientation_steps);
        let flip_horizontal = adjustments_clone["flipHorizontal"]
            .as_bool()
            .unwrap_or(false);
        let flip_vertical = adjustments_clone["flipVertical"].as_bool().unwrap_or(false);
        let analysis_image = apply_flip(coarse_rotated_image, flip_horizontal, flip_vertical);

        Ok(crop_analysis::analyze_straighten(analysis_image.as_ref()))
    })
    .await
    .map_err(|error| format!("Straighten analysis worker failed: {error}"))?
}

#[tauri::command]
pub(super) async fn analyze_crop_upright(
    mode: UprightMode,
    js_adjustments: serde_json::Value,
    state: tauri::State<'_, AppState>,
) -> Result<UprightAnalysis, String> {
    let mut analysis_adjustments = js_adjustments;
    hydrate_adjustments(&state, &mut analysis_adjustments);
    let orientation_steps = analysis_adjustments["orientationSteps"]
        .as_u64()
        .unwrap_or(0) as u8;

    if let Some(object) = analysis_adjustments.as_object_mut() {
        object.insert("crop".to_string(), serde_json::Value::Null);
        object.insert("rotation".to_string(), serde_json::json!(0.0));
        object.insert("transformProjection".to_string(), serde_json::json!(0.0));
        object.insert("transformVertical".to_string(), serde_json::json!(0.0));
        object.insert("transformHorizontal".to_string(), serde_json::json!(0.0));
        object.insert("transformRotate".to_string(), serde_json::json!(0.0));
        object.insert("transformAspect".to_string(), serde_json::json!(0.0));
        object.insert("transformScale".to_string(), serde_json::json!(100.0));
        object.insert("transformXOffset".to_string(), serde_json::json!(0.0));
        object.insert("transformYOffset".to_string(), serde_json::json!(0.0));
    }

    let loaded_image = state
        .original_image
        .lock()
        .unwrap()
        .clone()
        .ok_or("No original image loaded")?;

    tokio::task::spawn_blocking(move || {
        let mut analysis_image = downscale_f32_image(loaded_image.image.as_ref(), 1200, 1200);
        if loaded_image.is_raw {
            apply_cpu_default_raw_processing(&mut analysis_image);
        }
        let lens_corrected = apply_geometry_warp(Cow::Owned(analysis_image), &analysis_adjustments);
        Ok(crop_analysis::analyze_upright(
            lens_corrected.as_ref(),
            mode,
            orientation_steps,
        ))
    })
    .await
    .map_err(|error| format!("Upright analysis worker failed: {error}"))?
}

fn original_preview_geometry(edits: &serde_json::Value) -> serde_json::Value {
    let geometry = GEOMETRY_KEYS.iter().copied().chain([
        "crop",
        "rotation",
        "orientationSteps",
        "flipHorizontal",
        "flipVertical",
    ]);
    let values: serde_json::Map<String, serde_json::Value> = geometry
        .filter_map(|key| edits.get(key).map(|value| (key.to_owned(), value.clone())))
        .collect();
    serde_json::Value::Object(values)
}

#[cfg(test)]
#[test]
fn original_preview_keeps_framing_without_tone_or_local_edits() {
    let edits = serde_json::json!({
        "orientationSteps": 1, "rotation": 5.0, "crop": {"x": 2, "y": 3, "width": 40, "height": 60},
        "lensDistortionAmount": 72, "exposure": 1.25, "temperature": 20, "vignetteAmount": -50,
        "aiPatches": [{"id": "patch"}], "masks": [{"id": "mask"}], "lutPath": "test.cube",
    });
    let before = original_preview_geometry(&edits);
    assert_eq!(
        before,
        serde_json::json!({
            "orientationSteps": 1, "rotation": 5.0, "crop": {"x": 2, "y": 3, "width": 40, "height": 60},
            "lensDistortionAmount": 72
        }),
    );
    let rendered = get_all_adjustments_from_json(&before, true, None);
    assert_eq!(
        bytemuck::bytes_of(&rendered.global),
        bytemuck::bytes_of(
            &get_all_adjustments_from_json(&serde_json::json!({}), true, None).global
        ),
    );
}

#[tauri::command]
pub(super) async fn sample_white_balance(
    path: String,
    adjustments: serde_json::Value,
    normalized_x: f32,
    normalized_y: f32,
    state: tauri::State<'_, AppState>,
) -> Result<Option<[f64; 2]>, String> {
    let loaded = state
        .original_image
        .lock()
        .unwrap()
        .as_ref()
        .filter(|loaded| loaded.path == path)
        .cloned()
        .ok_or("The selected image is still loading")?;

    tokio::task::spawn_blocking(move || {
        let geometry = crate::image_processing::CompositeGeometryRows::new_borrowed(
            loaded.image.as_ref(),
            crate::image_processing::get_geometry_params_from_json(&adjustments),
            adjustments["orientationSteps"].as_u64().unwrap_or_default() as u8,
            adjustments["flipHorizontal"].as_bool().unwrap_or_default(),
            adjustments["flipVertical"].as_bool().unwrap_or_default(),
            adjustments["rotation"].as_f64().unwrap_or_default() as f32,
            &adjustments["crop"],
        );
        geometry
            .sample_white_balance_rgb(normalized_x, normalized_y, loaded.is_raw)
            .and_then(white_balance_for_sample)
    })
    .await
    .map_err(|error| error.to_string())
}

// Invert the shader's daylight chromaticity and Bradford white adaptation.
// The sampled chromaticity is the source white that the shader maps to D65.
fn white_balance_for_sample([r, g, b]: [f64; 3]) -> Option<[f64; 2]> {
    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let total = x + y + z;
    if y < 0.002 || total <= 0.0 || r <= 0.0 || g <= 0.0 || b <= 0.0 {
        return None;
    }
    if (r.max(g).max(b) - r.min(g).min(b)) / r.max(g).max(b) < 0.001 {
        return Some([0.0, 0.0]);
    }
    let daylight_x = |mired: f64| {
        let inv_t = mired / 1.0e6;
        if mired >= 1.0e6 / 7000.0 {
            -4.6070e9 * inv_t.powi(3) + 2.9678e6 * inv_t.powi(2) + 99.11 * inv_t + 0.244063
        } else {
            -2.0064e9 * inv_t.powi(3) + 1.9018e6 * inv_t.powi(2) + 247.48 * inv_t + 0.237040
        }
    };
    let (mut low, mut high) = (40.0, 373.75154);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if daylight_x(middle) < x / total {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mired = (low + high) / 2.0;
    let white_x = daylight_x(mired);
    let white_y = -3.0 * white_x * white_x + 2.870 * white_x - 0.275;
    Some([
        ((153.75154 - mired) / 55.0 * 25.0).clamp(-100.0, 100.0),
        ((y / total - white_y) / 0.11 * 100.0).clamp(-100.0, 100.0),
    ])
}

#[cfg(test)]
#[test]
fn workflow_white_balance_uses_the_cropped_rotated_source() {
    let image = DynamicImage::ImageRgb32F(image::Rgb32FImage::from_fn(20, 20, |x, _| {
        image::Rgb(if x >= 10 {
            [0.30, 0.22, 0.17]
        } else {
            [0.17, 0.22, 0.30]
        })
    }));
    let sample = |top| {
        let rows = crate::image_processing::CompositeGeometryRows::new_borrowed(
            &image,
            Default::default(),
            1,
            false,
            false,
            0.0,
            &serde_json::json!({"x": 2, "y": top, "width": 10, "height": 8}),
        );
        white_balance_for_sample(rows.sample_white_balance_rgb(0.5, 0.5, true).unwrap()).unwrap()
    };
    assert!(sample(0)[0] > 0.0);
    assert!(sample(12)[0] < 0.0);
    assert_eq!(
        white_balance_for_sample([0.18, 0.18, 0.18]),
        Some([0.0, 0.0])
    );
    assert_eq!(white_balance_for_sample([0.0, 0.0, 0.0]), None);
}

#[cfg(test)]
#[test]
#[ignore = "requires the local landscape RAW fixture"]
fn workflow_real_nef_white_balance_before_after_crop() {
    let path = std::env::var("RAW_EDITOR_WORKFLOW_LANDSCAPE").expect("landscape RAW fixture");
    let bytes = std::fs::read(&path).unwrap();
    let image = crate::image_loader::load_base_image_from_bytes_without_exif_persistence(
        &bytes,
        &path,
        false,
        &crate::app_settings::AppSettings::default(),
        None,
    )
    .unwrap();
    let (width, height) = image.dimensions();
    assert!(width > height);
    let left = (width - height) / 2;
    let source_x = (width as f32 * 0.4654) as u32;
    let source_y = (height as f32 * 0.894) as u32;
    let sample = |crop: &serde_json::Value, normalized_x: f32| {
        let rows = crate::image_processing::CompositeGeometryRows::new_borrowed(
            &image,
            Default::default(),
            0,
            false,
            false,
            0.0,
            crop,
        );
        white_balance_for_sample(
            rows.sample_white_balance_rgb(
                normalized_x,
                (source_y as f32 + 0.5) / height as f32,
                true,
            )
            .unwrap(),
        )
        .unwrap()
    };
    let full = sample(
        &serde_json::Value::Null,
        (source_x as f32 + 0.5) / width as f32,
    );
    let crop = serde_json::json!({ "x": left, "y": 0, "width": height, "height": height });
    let cropped = sample(&crop, (source_x as f32 + 0.5 - left as f32) / height as f32);
    assert_eq!(full, cropped);
    println!("Real RAW white balance before and after crop: {full:?}, {cropped:?}");
}

#[tauri::command]
pub(super) async fn generate_original_transformed_preview(
    js_adjustments: serde_json::Value,
    path: String,
    target_resolution: Option<u32>,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
) -> Result<Response, String> {
    let loaded_image = state
        .original_image
        .lock()
        .unwrap()
        .as_ref()
        .filter(|loaded| loaded.path == path)
        .cloned()
        .ok_or("The selected image is still loading")?;
    let context = get_or_init_gpu_context(&state, &app_handle)?;
    let geometry = original_preview_geometry(&js_adjustments);

    let bytes = tokio::task::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let settings = crate::app_settings::get_cached_settings(&app_handle);
        let preview_dim =
            target_resolution.unwrap_or(settings.editor_preview_resolution.unwrap_or(1920));
        let (source, _) = compute_full_transformed_res(&loaded_image, &geometry)?;
        let preview = if source.width() > preview_dim || source.height() > preview_dim {
            Cow::Owned(downscale_f32_image(&source, preview_dim, preview_dim))
        } else {
            Cow::Borrowed(source.as_ref())
        };
        let tm_override = resolve_tonemapper_override_from_handle(&app_handle, loaded_image.is_raw);
        let adjustments =
            get_all_adjustments_from_json(&geometry, loaded_image.is_raw, tm_override);
        let image = process_and_get_dynamic_image(
            &context,
            &state,
            preview.as_ref(),
            calculate_full_job_hash(&loaded_image.path, &geometry),
            RenderRequest {
                adjustments,
                mask_layers: MaskLayerProvider::CachedFull(&[]),
                lut: None,
                roi: None,
            },
            "generate_original_transformed_preview",
        )?;
        let rgba = image.as_rgba8().ok_or("Expected RGBA8 original preview")?;
        let pixels: &[RGBA8] = rgba.as_raw().as_rgba();
        srgb_preview_encoder(Preset::BaselineFastest)
            .quality(94)
            .subsampling(Subsampling::S420)
            .fast_color(true)
            .encode_imgref(ImgRef::new(
                pixels,
                rgba.width() as usize,
                rgba.height() as usize,
            ))
            .map_err(|error| format!("Failed to encode original preview: {error}"))
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub(super) async fn preview_geometry_transform(
    params: GeometryParams,
    js_adjustments: serde_json::Value,
    show_lines: bool,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
) -> Result<Response, String> {
    let (loaded_image_path, is_raw) = {
        let guard = state.original_image.lock().unwrap();
        let loaded = guard.as_ref().ok_or("No image loaded")?;
        (loaded.path.clone(), loaded.is_raw)
    };

    let visual_hash = calculate_visual_hash(&loaded_image_path, &js_adjustments);

    let base_image_to_warp = {
        let maybe_cached_image = state
            .geometry_cache
            .lock()
            .unwrap()
            .get(&visual_hash)
            .cloned();

        if let Some(cached_image) = maybe_cached_image {
            cached_image
        } else {
            let context = get_or_init_gpu_context(&state, &app_handle)?;

            let original_image = {
                let guard = state.original_image.lock().unwrap();
                let loaded = guard.as_ref().ok_or("No image loaded")?;
                loaded.image.clone()
            };

            let settings = load_settings(app_handle.clone()).unwrap_or_default();
            let interactive_divisor = 1.5;
            let final_preview_dim = settings.editor_preview_resolution.unwrap_or(1920);
            let target_dim = (final_preview_dim as f32 / interactive_divisor) as u32;

            let preview_base = tokio::task::spawn_blocking(move || -> DynamicImage {
                downscale_f32_image(&original_image, target_dim, target_dim)
            })
            .await
            .map_err(|e| e.to_string())?;

            let mut temp_adjustments = js_adjustments.clone();
            hydrate_adjustments(&state, &mut temp_adjustments);

            if let Some(obj) = temp_adjustments.as_object_mut() {
                obj.insert("crop".to_string(), serde_json::Value::Null);
                obj.insert("rotation".to_string(), serde_json::json!(0.0));
                obj.insert("orientationSteps".to_string(), serde_json::json!(0));
                obj.insert("flipHorizontal".to_string(), serde_json::json!(false));
                obj.insert("flipVertical".to_string(), serde_json::json!(false));
                obj.insert("lensBlurEnabled".to_string(), serde_json::json!(false));
                for key in GEOMETRY_KEYS {
                    match *key {
                        "transformScale"
                        | "lensDistortionAmount"
                        | "lensVignetteAmount"
                        | "lensTcaAmount" => {
                            obj.insert(key.to_string(), serde_json::json!(100.0));
                        }
                        "lensDistortionParams" | "lensMaker" | "lensModel" => {
                            obj.insert(key.to_string(), serde_json::Value::Null);
                        }
                        "lensDistortionEnabled" | "lensTcaEnabled" | "lensVignetteEnabled" => {
                            obj.insert(key.to_string(), serde_json::json!(true));
                        }
                        _ => {
                            obj.insert(key.to_string(), serde_json::json!(0.0));
                        }
                    }
                }
            }

            let tm_override = resolve_tonemapper_override_from_handle(&app_handle, is_raw);
            let all_adjustments =
                get_all_adjustments_from_json(&temp_adjustments, is_raw, tm_override);
            let lut = lut_processing::resolve_lut_for_adjustments(&state, &temp_adjustments);
            let processed_base = process_and_get_dynamic_image(
                &context,
                &state,
                &preview_base,
                visual_hash,
                RenderRequest {
                    adjustments: all_adjustments,
                    mask_layers: MaskLayerProvider::empty(),
                    lut,
                    roi: None,
                },
                "preview_geometry_transform_base_gen",
            )?;

            let mut cache = state.geometry_cache.lock().unwrap();
            cache.insert(
                visual_hash,
                processed_base.clone(),
                dynamic_image_weight(&processed_base),
            );

            processed_base
        }
    };

    let final_image = tokio::task::spawn_blocking(move || -> DynamicImage {
        let mut adjusted_params = params;

        if is_raw {
            // approximate linear vignetting correction on gamma-baked & tonemapped geometry preview
            adjusted_params.lens_vignette_amount *= 0.4;
        } else {
            adjusted_params.lens_vignette_amount *= 0.8;
        }

        let warped_image = warp_image_geometry(&base_image_to_warp, adjusted_params);
        let orientation_steps = js_adjustments["orientationSteps"].as_u64().unwrap_or(0) as u8;
        let flip_horizontal = js_adjustments["flipHorizontal"].as_bool().unwrap_or(false);
        let flip_vertical = js_adjustments["flipVertical"].as_bool().unwrap_or(false);

        let coarse_rotated_image =
            apply_coarse_rotation(Cow::Owned(warped_image), orientation_steps);
        let flipped_image =
            apply_flip(coarse_rotated_image, flip_horizontal, flip_vertical).into_owned();

        if show_lines {
            let gray_image = flipped_image.to_luma8();
            let mut visualization = flipped_image.to_rgba8();
            let edges = canny(&gray_image, 50.0, 100.0);

            let min_dim = gray_image.width().min(gray_image.height());

            let options = LineDetectionOptions {
                vote_threshold: (min_dim as f32 * 0.24) as u32,
                suppression_radius: 15,
            };

            let lines = detect_lines(&edges, options);

            for line in lines {
                let angle_deg = line.angle_in_degrees as f32;
                let angle_norm = angle_deg % 180.0;
                let alignment_threshold = 0.5;
                let is_vertical =
                    angle_norm < alignment_threshold || angle_norm > (180.0 - alignment_threshold);
                let is_horizontal = (angle_norm - 90.0).abs() < alignment_threshold;

                let color = if is_vertical || is_horizontal {
                    Rgba([0, 255, 0, 255])
                } else {
                    Rgba([255, 0, 0, 255])
                };

                let r = line.r;
                let theta_rad = angle_deg.to_radians();
                let a = theta_rad.cos();
                let b = theta_rad.sin();
                let x0 = a * r;
                let y0 = b * r;

                let dist = (visualization.width().max(visualization.height()) * 2) as f32;

                let x1 = x0 + dist * (-b);
                let y1 = y0 + dist * (a);
                let x2 = x0 - dist * (-b);
                let y2 = y0 - dist * (a);

                draw_line_segment_mut(&mut visualization, (x1, y1), (x2, y2), color);
                draw_line_segment_mut(
                    &mut visualization,
                    (x1 + a, y1 + b),
                    (x2 + a, y2 + b),
                    color,
                );
            }

            DynamicImage::ImageRgba8(visualization)
        } else {
            flipped_image
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    let (width, height) = final_image.dimensions();
    let rgb_pixels = final_image.to_rgb8().into_vec();

    let bytes = srgb_preview_encoder(Preset::BaselineFastest)
        .quality(75)
        .encode_rgb(&rgb_pixels, width, height)
        .map_err(|e| format!("Failed to encode with mozjpeg-rs: {}", e))?;

    Ok(Response::new(bytes))
}

pub fn get_original_image(
    state: &tauri::State<AppState>,
) -> Result<(std::sync::Arc<image::DynamicImage>, bool), String> {
    let original_image_lock = state.original_image.lock().unwrap();
    let loaded_image = original_image_lock
        .as_ref()
        .ok_or("No original image loaded")?;
    Ok((
        std::sync::Arc::clone(&loaded_image.image),
        loaded_image.is_raw,
    ))
}
