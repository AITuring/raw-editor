//! AI patch compositing on the base image.
//!
//! Visible AI patches are blended into the decoded image through their sub-mask
//! bitmaps; load_and_composite decodes and composites in one call.

use crate::app_settings::AppSettings;
use crate::color_management::srgb_to_linear_channel;
use crate::mask_generation::MaskDefinition;
use crate::mask_generation::SubMask;
use crate::mask_generation::generate_mask_bitmap;
use anyhow::Context;
use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose;
use image::DynamicImage;
use image::GenericImageView;
use image::imageops;
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;

use super::load_base_image_from_bytes_with_exif_persistence;
use super::source_decode::{raw_profile_choice, settings_with_raw_profile};
use crate::formats::is_raw_file;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PatchMaskInfo {
    pub(super) id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) invert: bool,
    #[serde(default)]
    pub(super) sub_masks: Vec<SubMask>,
}

pub(super) fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut lut = [0.0f32; 256];
        for (i, v) in lut.iter_mut().enumerate() {
            *v = srgb_to_linear_channel(i as f32 / 255.0);
        }
        lut
    })
}

pub fn load_and_composite(
    base_image: &[u8],
    path: &str,
    adjustments: &Value,
    use_fast_raw_dev: bool,
    settings: &AppSettings,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    load_and_composite_with_exif_persistence(
        base_image,
        path,
        adjustments,
        use_fast_raw_dev,
        settings,
        cancel_token,
        true,
    )
}

pub(super) fn load_and_composite_with_exif_persistence(
    base_image: &[u8],
    path: &str,
    adjustments: &Value,
    use_fast_raw_dev: bool,
    settings: &AppSettings,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
    persist_exif: bool,
) -> Result<DynamicImage> {
    let profile = is_raw_file(path)
        .then(|| raw_profile_choice(adjustments))
        .flatten();
    let settings = settings_with_raw_profile(settings, profile);
    let base_image = load_base_image_from_bytes_with_exif_persistence(
        base_image,
        path,
        use_fast_raw_dev,
        &settings,
        cancel_token,
        persist_exif,
        crate::image_processing::sensor_version(adjustments),
    )?;
    match composite_patches_on_image_cow(&base_image, adjustments)? {
        Cow::Borrowed(_) => Ok(base_image),
        Cow::Owned(image) => Ok(image),
    }
}

fn collect_visible_patches(current_adjustments: &Value) -> Vec<&Value> {
    let Some(patches_arr) = current_adjustments
        .get("aiPatches")
        .and_then(|val| val.as_array())
        .filter(|arr| !arr.is_empty())
    else {
        return Vec::new();
    };

    patches_arr
        .par_iter()
        .filter(|patch_obj| {
            let is_visible = patch_obj
                .get("visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if !is_visible {
                return false;
            }
            patch_obj
                .get("patchData")
                .and_then(|data| data.get("color"))
                .and_then(|color| color.as_str())
                .is_some_and(|s| !s.is_empty())
        })
        .collect()
}

fn has_visible_eye_patches(current_adjustments: &Value) -> bool {
    current_adjustments
        .get("aiPatches")
        .and_then(Value::as_array)
        .is_some_and(|patches| {
            patches.iter().any(|patch| {
                patch["visible"].as_bool().unwrap_or(true)
                    && patch
                        .get("subMasks")
                        .and_then(Value::as_array)
                        .is_some_and(|masks| {
                            masks.iter().any(|m| {
                                m["visible"].as_bool().unwrap_or(true)
                                    && matches!(m["type"].as_str(), Some("red-eye" | "pet-eye"))
                            })
                        })
            })
        })
}

pub fn composite_patches_on_image_cow<'a>(
    base_image: &'a DynamicImage,
    current_adjustments: &Value,
) -> Result<Cow<'a, DynamicImage>> {
    let visible_patches = collect_visible_patches(current_adjustments);
    let has_eye = has_visible_eye_patches(current_adjustments);
    if visible_patches.is_empty() && !has_eye {
        return Ok(Cow::Borrowed(base_image));
    }
    let mut out = if visible_patches.is_empty() {
        base_image.clone()
    } else {
        composite_visible_patches(base_image, current_adjustments, &visible_patches)?
    };
    if has_eye {
        apply_eye_correction_patches(&mut out, current_adjustments);
    }
    Ok(Cow::Owned(out))
}

pub fn composite_patches_on_image(
    base_image: &DynamicImage,
    current_adjustments: &Value,
) -> Result<DynamicImage> {
    let visible_patches = collect_visible_patches(current_adjustments);
    let has_eye = has_visible_eye_patches(current_adjustments);
    let mut out = if visible_patches.is_empty() {
        base_image.clone()
    } else {
        composite_visible_patches(base_image, current_adjustments, &visible_patches)?
    };
    if has_eye {
        apply_eye_correction_patches(&mut out, current_adjustments);
    }
    Ok(out)
}

fn composite_visible_patches(
    base_image: &DynamicImage,
    current_adjustments: &Value,
    visible_patches: &[&Value],
) -> Result<DynamicImage> {
    let (base_w, base_h) = base_image.dimensions();

    struct DecodedPatch {
        offset_x: Option<u32>,
        offset_y: Option<u32>,
        mask: image::GrayImage,
        color: image::RgbImage,
        is_srgb_encoded: bool,
    }

    let decoded_patches: Result<Vec<DecodedPatch>> = visible_patches
        .par_iter()
        .map(|patch_obj| {
            let patch_data = patch_obj.get("patchData").context("Missing patchData")?;
            let offset_x = patch_data
                .get("offsetX")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let offset_y = patch_data
                .get("offsetY")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let is_cropped = offset_x.is_some() && offset_y.is_some();

            let is_srgb_encoded = patch_data
                .get("isSrgbEncoded")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let mut mask_bitmap = if let Some(mask_b64) = patch_data
                .get("mask")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                let mask_bytes = general_purpose::STANDARD.decode(mask_b64)?;
                let mask_img = image::load_from_memory(&mask_bytes)?.to_luma8();
                if !is_cropped && (mask_img.width() != base_w || mask_img.height() != base_h) {
                    imageops::resize(&mask_img, base_w, base_h, imageops::FilterType::Lanczos3)
                } else {
                    mask_img
                }
            } else {
                let patch_info: PatchMaskInfo = serde_json::from_value((*patch_obj).clone())
                    .context("Failed to deserialize patch info for mask generation")?;

                let mask_def = MaskDefinition {
                    id: patch_info.id,
                    name: patch_info.name,
                    visible: true,
                    invert: patch_info.invert,
                    opacity: 100.0,
                    adjustments: Value::Null,
                    sub_masks: patch_info.sub_masks,
                };

                let orientation_steps = current_adjustments
                    .get("orientationSteps")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u8;
                let (trans_w, trans_h) = if orientation_steps % 2 == 1 {
                    (base_h, base_w)
                } else {
                    (base_w, base_h)
                };

                let mut gen_mask =
                    generate_mask_bitmap(&mask_def, trans_w, trans_h, 1.0, (0.0, 0.0), None)
                        .context("Failed to generate mask from sub_masks for compositing")?;

                gen_mask =
                    crate::image_processing::inverse_transform_mask(gen_mask, current_adjustments);

                if let (Some(ox), Some(oy)) = (offset_x, offset_y) {
                    let w = patch_data
                        .get("width")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32)
                        .unwrap_or(base_w);
                    let h = patch_data
                        .get("height")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32)
                        .unwrap_or(base_h);
                    let crop_w = w.min(base_w.saturating_sub(ox));
                    let crop_h = h.min(base_h.saturating_sub(oy));
                    gen_mask = imageops::crop_imm(&gen_mask, ox, oy, crop_w, crop_h).to_image();
                }
                gen_mask
            };

            let reflection_strength = patch_obj
                .get("subMasks")
                .and_then(Value::as_array)
                .and_then(|masks| {
                    masks
                        .iter()
                        .find(|mask| mask["type"] == "reduce-reflection")
                })
                .and_then(|mask| mask["parameters"]["reflectionStrength"].as_f64())
                .unwrap_or(100.0)
                .clamp(0.0, 100.0) as f32
                / 100.0;
            if reflection_strength < 1.0 {
                for alpha in mask_bitmap.as_mut() {
                    *alpha = (f32::from(*alpha) * reflection_strength).round() as u8;
                }
            }

            let color_b64 = patch_data
                .get("color")
                .and_then(|v| v.as_str())
                .context("Missing color data")?;
            let color_bytes = general_purpose::STANDARD.decode(color_b64)?;
            let color_image_u8 = image::load_from_memory(&color_bytes)?.to_rgb8();

            let (patch_w, patch_h) = color_image_u8.dimensions();
            let final_color = if !is_cropped && (base_w != patch_w || base_h != patch_h) {
                imageops::resize(
                    &color_image_u8,
                    base_w,
                    base_h,
                    imageops::FilterType::Lanczos3,
                )
            } else {
                color_image_u8
            };

            Ok(DecodedPatch {
                offset_x,
                offset_y,
                mask: mask_bitmap,
                color: final_color,
                is_srgb_encoded,
            })
        })
        .collect();

    let decoded_patches = decoded_patches?;

    let mut composited_image = base_image.clone();
    let lut = srgb_to_linear_lut();

    let get_color = |patch: &DecodedPatch, r: u8, g: u8, b: u8| -> (f32, f32, f32) {
        if patch.is_srgb_encoded {
            (lut[r as usize], lut[g as usize], lut[b as usize])
        } else {
            (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
        }
    };

    match &mut composited_image {
        DynamicImage::ImageRgb32F(img_buf) => {
            for patch in decoded_patches {
                if let (Some(ox), Some(oy)) = (patch.offset_x, patch.offset_y) {
                    let max_x = (ox + patch.mask.width()).min(base_w);
                    let max_y = (oy + patch.mask.height()).min(base_h);

                    for y in oy..max_y {
                        let py = y - oy;
                        for x in ox..max_x {
                            let px = x - ox;
                            let mask_value = patch.mask.get_pixel(px, py)[0];
                            if mask_value > 0 {
                                let patch_pixel = patch.color.get_pixel(px, py);
                                let (pr, pg, pb) = get_color(
                                    &patch,
                                    patch_pixel[0],
                                    patch_pixel[1],
                                    patch_pixel[2],
                                );

                                let alpha = mask_value as f32 / 255.0;
                                let one_minus_alpha = 1.0 - alpha;

                                let base_px = img_buf.get_pixel_mut(x, y);
                                base_px[0] = pr * alpha + base_px[0] * one_minus_alpha;
                                base_px[1] = pg * alpha + base_px[1] * one_minus_alpha;
                                base_px[2] = pb * alpha + base_px[2] * one_minus_alpha;
                            }
                        }
                    }
                } else {
                    img_buf
                        .par_chunks_mut((base_w * 3) as usize)
                        .enumerate()
                        .for_each(|(y, row)| {
                            for x in 0..base_w as usize {
                                let mask_value = patch.mask.get_pixel(x as u32, y as u32)[0];
                                if mask_value > 0 {
                                    let patch_pixel = patch.color.get_pixel(x as u32, y as u32);
                                    let (pr, pg, pb) = get_color(
                                        &patch,
                                        patch_pixel[0],
                                        patch_pixel[1],
                                        patch_pixel[2],
                                    );

                                    let alpha = mask_value as f32 / 255.0;
                                    let one_minus_alpha = 1.0 - alpha;

                                    row[x * 3] = pr * alpha + row[x * 3] * one_minus_alpha;
                                    row[x * 3 + 1] = pg * alpha + row[x * 3 + 1] * one_minus_alpha;
                                    row[x * 3 + 2] = pb * alpha + row[x * 3 + 2] * one_minus_alpha;
                                }
                            }
                        });
                }
            }
        }
        DynamicImage::ImageRgba32F(img_buf) => {
            for patch in decoded_patches {
                if let (Some(ox), Some(oy)) = (patch.offset_x, patch.offset_y) {
                    let max_x = (ox + patch.mask.width()).min(base_w);
                    let max_y = (oy + patch.mask.height()).min(base_h);

                    for y in oy..max_y {
                        let py = y - oy;
                        for x in ox..max_x {
                            let px = x - ox;
                            let mask_value = patch.mask.get_pixel(px, py)[0];
                            if mask_value > 0 {
                                let patch_pixel = patch.color.get_pixel(px, py);
                                let (pr, pg, pb) = get_color(
                                    &patch,
                                    patch_pixel[0],
                                    patch_pixel[1],
                                    patch_pixel[2],
                                );

                                let alpha = mask_value as f32 / 255.0;
                                let one_minus_alpha = 1.0 - alpha;

                                let base_px = img_buf.get_pixel_mut(x, y);
                                base_px[0] = pr * alpha + base_px[0] * one_minus_alpha;
                                base_px[1] = pg * alpha + base_px[1] * one_minus_alpha;
                                base_px[2] = pb * alpha + base_px[2] * one_minus_alpha;
                            }
                        }
                    }
                } else {
                    img_buf
                        .par_chunks_mut((base_w * 4) as usize)
                        .enumerate()
                        .for_each(|(y, row)| {
                            for x in 0..base_w as usize {
                                let mask_value = patch.mask.get_pixel(x as u32, y as u32)[0];
                                if mask_value > 0 {
                                    let patch_pixel = patch.color.get_pixel(x as u32, y as u32);
                                    let (pr, pg, pb) = get_color(
                                        &patch,
                                        patch_pixel[0],
                                        patch_pixel[1],
                                        patch_pixel[2],
                                    );

                                    let alpha = mask_value as f32 / 255.0;
                                    let one_minus_alpha = 1.0 - alpha;

                                    row[x * 4] = pr * alpha + row[x * 4] * one_minus_alpha;
                                    row[x * 4 + 1] = pg * alpha + row[x * 4 + 1] * one_minus_alpha;
                                    row[x * 4 + 2] = pb * alpha + row[x * 4 + 2] * one_minus_alpha;
                                }
                            }
                        });
                }
            }
        }
        _ => {
            let mut rgba32_img = composited_image.to_rgba32f();
            for patch in decoded_patches {
                if let (Some(ox), Some(oy)) = (patch.offset_x, patch.offset_y) {
                    let max_x = (ox + patch.mask.width()).min(base_w);
                    let max_y = (oy + patch.mask.height()).min(base_h);
                    for y in oy..max_y {
                        let py = y - oy;
                        for x in ox..max_x {
                            let px = x - ox;
                            let mask_val = patch.mask.get_pixel(px, py)[0];
                            if mask_val > 0 {
                                let patch_px = patch.color.get_pixel(px, py);
                                let (pr, pg, pb) =
                                    get_color(&patch, patch_px[0], patch_px[1], patch_px[2]);

                                let alpha = mask_val as f32 / 255.0;
                                let one_minus_alpha = 1.0 - alpha;
                                let base_px = rgba32_img.get_pixel_mut(x, y);
                                base_px[0] = pr * alpha + base_px[0] * one_minus_alpha;
                                base_px[1] = pg * alpha + base_px[1] * one_minus_alpha;
                                base_px[2] = pb * alpha + base_px[2] * one_minus_alpha;
                            }
                        }
                    }
                } else {
                    for y in 0..base_h {
                        for x in 0..base_w {
                            let mask_val = patch.mask.get_pixel(x, y)[0];
                            if mask_val > 0 {
                                let patch_px = patch.color.get_pixel(x, y);
                                let (pr, pg, pb) =
                                    get_color(&patch, patch_px[0], patch_px[1], patch_px[2]);

                                let alpha = mask_val as f32 / 255.0;
                                let one_minus_alpha = 1.0 - alpha;
                                let base_px = rgba32_img.get_pixel_mut(x, y);
                                base_px[0] = pr * alpha + base_px[0] * one_minus_alpha;
                                base_px[1] = pg * alpha + base_px[1] * one_minus_alpha;
                                base_px[2] = pb * alpha + base_px[2] * one_minus_alpha;
                            }
                        }
                    }
                }
            }
            composited_image = DynamicImage::ImageRgba32F(rgba32_img);
        }
    }

    Ok(composited_image)
}

fn apply_eye_correction_patches(image: &mut DynamicImage, current_adjustments: &Value) {
    let Some(ai_patches) = current_adjustments
        .get("aiPatches")
        .and_then(Value::as_array)
    else {
        return;
    };
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return;
    }

    struct EyeSpot {
        cx: f32,
        cy: f32,
        radius: f32,
        darken: f32,
        is_pet: bool,
    }

    let mut spots: Vec<EyeSpot> = Vec::new();
    let min_dim = w.min(h) as f32;

    for patch in ai_patches {
        if !patch["visible"].as_bool().unwrap_or(true) {
            continue;
        }
        let Some(sub_masks) = patch.get("subMasks").and_then(Value::as_array) else {
            continue;
        };
        for mask in sub_masks {
            if !mask["visible"].as_bool().unwrap_or(true) {
                continue;
            }
            let is_pet = match mask["type"].as_str() {
                Some("red-eye") => false,
                Some("pet-eye") => true,
                _ => continue,
            };
            let params = &mask["parameters"];
            let pupil_size =
                (params["pupilSize"].as_f64().unwrap_or(50.0) as f32).clamp(10.0, 100.0);
            let darken = (params["darken"].as_f64().unwrap_or(50.0) as f32 / 100.0).clamp(0.0, 1.0);
            let radius = (pupil_size / 100.0) * min_dim * 0.03 + 2.0;

            if let Some(lines) = params.get("lines").and_then(Value::as_array) {
                for line in lines {
                    let Some(pts) = line.get("points").and_then(Value::as_array) else {
                        continue;
                    };
                    if pts.len() >= 2 {
                        let mut sx = 0.0f32;
                        let mut sy = 0.0f32;
                        let mut cnt = 0usize;
                        for pair in pts.chunks_exact(2) {
                            if let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) {
                                sx += x as f32;
                                sy += y as f32;
                                cnt += 1;
                            }
                        }
                        if cnt > 0 {
                            let cx = sx / cnt as f32;
                            let cy = sy / cnt as f32;
                            let (px, py) = if cx <= 1.0 && cy <= 1.0 {
                                (cx * w as f32, cy * h as f32)
                            } else {
                                (cx, cy)
                            };
                            spots.push(EyeSpot {
                                cx: px,
                                cy: py,
                                radius,
                                darken,
                                is_pet,
                            });
                        }
                    }
                }
            }
        }
    }

    if spots.is_empty() {
        return;
    }

    let mut rgb = image.to_rgb32f();
    for spot in &spots {
        let x0 = ((spot.cx - spot.radius).floor().max(0.0) as u32).min(w - 1);
        let x1 = ((spot.cx + spot.radius).ceil().min((w - 1) as f32) as u32).min(w - 1);
        let y0 = ((spot.cy - spot.radius).floor().max(0.0) as u32).min(h - 1);
        let y1 = ((spot.cy + spot.radius).ceil().min((h - 1) as f32) as u32).min(h - 1);
        let inv_r = 1.0 / spot.radius.max(1.0);

        for y in y0..=y1 {
            for x in x0..=x1 {
                let dist = (x as f32 - spot.cx).hypot(y as f32 - spot.cy) * inv_r;
                if dist >= 1.0 {
                    continue;
                }
                let px = rgb.get_pixel_mut(x, y);
                let (r, g, b) = (px[0], px[1], px[2]);
                if r > 0.9 && g > 0.9 && b > 0.9 {
                    continue;
                }
                let radial = 1.0 - dist * dist;
                let weight = if spot.is_pet {
                    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    let glow = ((g.max(b) - r * 0.95) * 2.5).clamp(0.0, 1.0);
                    let bright = ((luma - 0.22) / 0.5).clamp(0.0, 1.0);
                    (glow * bright * radial).clamp(0.0, 1.0)
                } else {
                    let gb_avg = 0.5 * (g + b);
                    let redness = ((r - gb_avg * 1.35) * 3.0).clamp(0.0, 1.0);
                    (redness * radial).clamp(0.0, 1.0)
                };
                if weight > 1.0e-3 {
                    let neutral = if spot.is_pet {
                        (r * 0.5 + g * 0.25 + b * 0.25) * (1.0 - 0.72 * spot.darken)
                    } else {
                        0.5 * (g + b) * (1.0 - 0.65 * spot.darken)
                    };
                    px[0] = r + (neutral - r) * weight;
                    px[1] = g + (neutral - g) * weight;
                    px[2] = b + (neutral - b) * weight;
                }
            }
        }
    }
    *image = DynamicImage::ImageRgb32F(rgb);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_patches_on_image_cow_borrows_without_cloning_when_no_visible_patches() {
        let base = DynamicImage::ImageRgb32F(image::Rgb32FImage::new(8, 6));
        for adjustments in [
            serde_json::json!({}),
            serde_json::json!({ "aiPatches": [] }),
            serde_json::json!({
                "aiPatches": [
                    { "id": "hidden", "visible": false, "patchData": { "color": "abc" } },
                    { "id": "empty", "visible": true, "patchData": { "color": "" } }
                ]
            }),
        ] {
            let result = composite_patches_on_image_cow(&base, &adjustments)
                .expect("zero-patch compositing must succeed");
            assert!(
                matches!(result, Cow::Borrowed(_)),
                "expected zero-clone Cow::Borrowed for {adjustments}"
            );
            assert!(std::ptr::eq(result.as_ref(), &base));
        }
    }
}
