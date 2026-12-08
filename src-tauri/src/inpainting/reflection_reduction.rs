//! Reduce a brushed glass reflection relative to a clean sample in the same image.

use image::{DynamicImage, GenericImageView, GrayImage, RgbImage};
use rayon::prelude::*;
use serde_json::Value;

use super::local_patch::{Color, Patch, Source, encode_patch, nonzero_bounds};
use crate::image_processing::{inverse_transform_mask, inverse_transform_point};
use crate::mask_generation::{AiPatchDefinition, MaskDefinition, generate_mask_bitmap};

fn luma([r, g, b]: Color) -> f32 {
    0.213 * r + 0.715 * g + 0.072 * b
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn chroma([r, g, b]: Color) -> [f32; 2] {
    let scale = 96.0 + (r + g + b) / 3.0;
    [(b - r) / scale, (g - (r + b) / 2.0) / scale]
}

fn confidence(color: Color, reference: Color) -> f32 {
    let a = chroma(color);
    let b = chroma(reference);
    let distance = (a[0] - b[0]).abs() + 0.7 * (a[1] - b[1]).abs();
    let matched = 1.0 - smoothstep((distance - 0.035) / 0.105);
    let blue = color[2] - color[0];
    let reference_blue = reference[2] - reference[0];
    let neutral_highlight = smoothstep((luma(color) - luma(reference) - 24.0) / 48.0)
        * smoothstep((blue + 5.0) / 13.0)
        * (1.0 - smoothstep((a[1].abs() - 0.036) / 0.042));
    let cool_reference = smoothstep((reference_blue - 8.0) / 18.0);
    // Blue glass can lose its tint in a strong glare. Warm, opaque
    // foreground pixels still stay outside that near-neutral allowance.
    let cool_match = matched * smoothstep((blue + 3.0) / (reference_blue.max(12.0) * 0.65));
    let cool_match = cool_match.max(neutral_highlight * 0.84);
    matched + (cool_match - matched) * cool_reference
}

fn median_sample(source: &Source<'_>, x: u32, y: u32, step: u32) -> Color {
    let mut samples = [[0.0f32; 25]; 3];
    for (index, (dx, dy)) in (-2i64..=2)
        .flat_map(|dy| (-2i64..=2).map(move |dx| (dx, dy)))
        .enumerate()
    {
        let pixel = source.pixel(
            (i64::from(x) + dx * i64::from(step)).clamp(0, i64::from(source.image.width() - 1))
                as u32,
            (i64::from(y) + dy * i64::from(step)).clamp(0, i64::from(source.image.height() - 1))
                as u32,
        );
        for (channel, values) in samples.iter_mut().enumerate() {
            values[index] = pixel[channel];
        }
    }
    samples.map(|mut values| {
        values.sort_unstable_by(f32::total_cmp);
        values[12]
    })
}

#[derive(Clone, Copy, Default)]
struct Sample {
    weighted: Color,
    weight: f32,
}

struct Field {
    step: u32,
    columns: usize,
    rows: usize,
    correction: Vec<Color>,
    target_rows: Vec<f32>,
}

impl Field {
    fn build(
        source: &Source<'_>,
        mask: &GrayImage,
        bounds: (u32, u32, u32, u32),
        reference_at: (u32, u32),
        reference: Color,
    ) -> Self {
        let (left, top, right, bottom) = bounds;
        let (width, height) = (right - left, bottom - top);
        let step = width.max(height).div_ceil(512).max(1);
        let columns = (width - 1).div_ceil(step) as usize + 1;
        let rows = (height - 1).div_ceil(step) as usize + 1;
        let (sample_x, _) = reference_at;
        let ref_luma = luma(reference);
        let reference_step = (source.image.width().min(source.image.height()) / 360).max(1);
        let reference_band = (source.image.width().min(source.image.height()) / 45).max(2);
        let target_rows: Vec<_> = (0..rows)
            .map(|row| {
                let y = (top + row as u32 * step).min(bottom - 1);
                let mut candidates = [0.0; 5];
                let mut count = 0;
                // Use a band of the same material, so a second reflection in
                // the reference column cannot pull the whole correction up.
                for offset in -2i64..=2 {
                    let x = (i64::from(sample_x) + offset * i64::from(reference_band))
                        .clamp(0, i64::from(source.image.width() - 1))
                        as u32;
                    if mask.get_pixel(x, y)[0] > 24 {
                        continue;
                    }
                    let nearby = median_sample(source, x, y, reference_step);
                    if confidence(nearby, reference) >= 0.65 {
                        candidates[count] = luma(nearby);
                        count += 1;
                    }
                }
                let values = &mut candidates[..count];
                values.sort_unstable_by(f32::total_cmp);
                let lower_quartile = values.get(count / 4).copied().unwrap_or(ref_luma);
                let shift = (lower_quartile - ref_luma).clamp(-32.0, 22.0);
                ref_luma + 0.78 * shift.min(0.0) + 0.38 * shift.max(0.0)
            })
            .collect();
        let profile_radius = (rows / 36).max(1);
        let target_rows: Vec<_> = (0..rows)
            .map(|row| {
                let samples = &target_rows
                    [row.saturating_sub(profile_radius)..(row + profile_radius + 1).min(rows)];
                samples.iter().sum::<f32>() / samples.len() as f32
            })
            .collect();
        let samples: Vec<_> = (0..rows * columns)
            .into_par_iter()
            .map(|index| {
                let x = (left + (index % columns) as u32 * step).min(right - 1);
                let y = (top + (index / columns) as u32 * step).min(bottom - 1);
                let span = i64::from(step.div_ceil(2));
                let mut sample = Sample::default();
                for dy in [-span, 0, span] {
                    for dx in [-span, 0, span] {
                        let color = source.pixel(
                            (i64::from(x) + dx).clamp(0, i64::from(source.image.width() - 1))
                                as u32,
                            (i64::from(y) + dy).clamp(0, i64::from(source.image.height() - 1))
                                as u32,
                        );
                        let weight = confidence(color, reference);
                        for (channel, val) in color.into_iter().enumerate() {
                            sample.weighted[channel] += val * weight;
                        }
                        sample.weight += weight;
                    }
                }
                sample
            })
            .collect();
        let correction = (0..rows * columns)
            .into_par_iter()
            .map(|index| {
                let (x, y) = (index % columns, index / columns);
                let mut sum = Sample::default();
                let mut local_target = 0.0;
                let kernel = [1.0, 2.0, 1.0];
                for (j, wy) in kernel.into_iter().enumerate() {
                    let row = (y + j).saturating_sub(1).min(rows - 1);
                    local_target += wy * target_rows[row] / 4.0;
                    for (i, wx) in kernel.into_iter().enumerate() {
                        let col = (x + i).saturating_sub(1).min(columns - 1);
                        let sample = samples[row * columns + col];
                        sum.weight += sample.weight * wx * wy;
                        for channel in 0..3 {
                            sum.weighted[channel] += sample.weighted[channel] * wx * wy;
                        }
                    }
                }
                if sum.weight < 1.0 {
                    return [0.0; 3];
                }
                let observed = sum.weighted.map(|v| v / sum.weight);
                let brightness = luma(observed);
                let excess = (brightness - local_target - 0.5).clamp(0.0, 104.0);
                let chroma_strength = 0.84 * smoothstep(excess / 10.0);
                let support = smoothstep((sum.weight - 2.0) / 45.0);
                std::array::from_fn(|channel| {
                    let cast = (observed[channel] - brightness - reference[channel] + ref_luma)
                        .clamp(-24.0, 24.0);
                    (excess + cast * chroma_strength) * support
                })
            })
            .collect();
        Self {
            step,
            columns,
            rows,
            correction,
            target_rows,
        }
    }

    fn at(&self, x: usize, y: usize) -> Color {
        let step = self.step as usize;
        let x0 = x / step;
        let y0 = y / step;
        let x1 = (x0 + 1).min(self.columns - 1);
        let y1 = (y0 + 1).min(self.rows - 1);
        let dx = (x % step) as f32 / step as f32;
        let dy = (y % step) as f32 / step as f32;
        let [a, b, c, d] = [
            self.correction[y0 * self.columns + x0],
            self.correction[y0 * self.columns + x1],
            self.correction[y1 * self.columns + x0],
            self.correction[y1 * self.columns + x1],
        ];
        std::array::from_fn(|i| {
            (a[i] * (1.0 - dx) + b[i] * dx) * (1.0 - dy) + (c[i] * (1.0 - dx) + d[i] * dx) * dy
        })
    }
}

pub(super) fn build_patch(
    image: &DynamicImage,
    is_raw: bool,
    patch_definition: &AiPatchDefinition,
    adjustments: &Value,
) -> Result<Option<Value>, String> {
    let Some(sub_mask) = patch_definition
        .sub_masks
        .iter()
        .find(|mask| mask.mask_type == "reduce-reflection")
    else {
        return Ok(None);
    };
    let (Some(x), Some(y)) = (
        sub_mask.parameters.get("sourceX").and_then(Value::as_f64),
        sub_mask.parameters.get("sourceY").and_then(Value::as_f64),
    ) else {
        return Ok(None);
    };
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let turns = adjustments
        .get("orientationSteps")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let (edit_w, edit_h) = if turns.is_multiple_of(2) {
        (width, height)
    } else {
        (height, width)
    };
    let (sample_x, sample_y) =
        inverse_transform_point(x, y, f64::from(edit_w), f64::from(edit_h), adjustments);
    let reference_at = (
        sample_x.round().clamp(0.0, f64::from(width - 1)) as u32,
        sample_y.round().clamp(0.0, f64::from(height - 1)) as u32,
    );
    let definition = MaskDefinition {
        id: patch_definition.id.clone(),
        name: patch_definition.name.clone(),
        visible: true,
        invert: false,
        opacity: 100.0,
        adjustments: Value::Null,
        sub_masks: vec![sub_mask.clone()],
    };
    let Some(mask) = generate_mask_bitmap(&definition, edit_w, edit_h, 1.0, (0.0, 0.0), None)
    else {
        return Ok(None);
    };
    let mask = inverse_transform_mask(mask, adjustments);
    let Some(bounds @ (left, top, right, bottom)) = nonzero_bounds(&mask) else {
        return Ok(None);
    };
    let source = Source { image, is_raw };
    let reference = median_sample(
        &source,
        reference_at.0,
        reference_at.1,
        (width.min(height) / 360).max(1),
    );
    let field = Field::build(&source, &mask, bounds, reference_at, reference);
    let (patch_w, patch_h) = (right - left, bottom - top);
    let mut patch = Patch {
        origin: (left, top),
        color: RgbImage::new(patch_w, patch_h),
        mask: GrayImage::new(patch_w, patch_h),
    };
    patch
        .color
        .par_chunks_mut(patch_w as usize * 3)
        .zip(patch.mask.par_chunks_mut(patch_w as usize))
        .enumerate()
        .for_each(|(y, (rgb, opacity))| {
            for (x, (target, alpha)) in rgb.chunks_exact_mut(3).zip(opacity).enumerate() {
                let (abs_x, abs_y) = (left + x as u32, top + y as u32);
                let brushed = mask.get_pixel(abs_x, abs_y)[0];
                if brushed == 0 {
                    continue;
                }
                let color = source.pixel(abs_x, abs_y);
                let correction = field.at(x, y);
                let target_light = field.target_rows[y / field.step as usize];
                if luma(correction) <= 0.4 || luma(color) <= target_light - 12.0 {
                    continue;
                }
                let brush = f32::from(brushed) / 255.0;
                let coverage = brush + 0.24 * brush * (1.0 - brush);
                let strength = confidence(color, reference);
                // Fade the correction at natural dark parts of the image.
                let shade = smoothstep((luma(color) - target_light + 12.0) / 21.0);
                *alpha = (255.0 * coverage * strength * shade).round() as u8;
                if *alpha > 0 {
                    for channel in 0..3 {
                        target[channel] = (color[channel] - correction[channel])
                            .clamp(0.0, 255.0)
                            .round() as u8;
                    }
                }
            }
        });
    if patch.mask.as_raw().iter().all(|&alpha| alpha == 0) {
        return Ok(None);
    }
    encode_patch(patch, is_raw).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_loader::composite_patches_on_image;
    use image::Rgb;
    use serde_json::json;

    fn stroke(points: &[(f64, f64)], brush_size: f64, feather: f64, tool: &str) -> Value {
        json!({
            "tool": tool, "brushSize": brush_size, "feather": feather,
            "points": points.iter().map(|&(x, y)| json!({"x":x,"y":y})).collect::<Vec<_>>(),
        })
    }

    fn patch_definition(reference: (f64, f64), lines: Vec<Value>) -> AiPatchDefinition {
        serde_json::from_value(json!({
            "id":"glass","name":"Reduce Reflection","visible":true,"invert":false,"prompt":"",
            "subMasks":[{"id":"brush","type":"reduce-reflection","visible":true,"invert":false,
                         "opacity":100.0,"mode":"additive",
                         "parameters":{"sourceX":reference.0,"sourceY":reference.1,"lines":lines}}],
        }))
        .unwrap()
    }

    fn render(image: &DynamicImage, definition: &AiPatchDefinition) -> DynamicImage {
        let patch = build_patch(image, false, definition, &json!({}))
            .unwrap()
            .unwrap();
        composite_patches_on_image(
            image,
            &json!({"aiPatches":[{"visible":true,"patchData":patch}]}),
        )
        .unwrap()
    }

    #[test]
    fn reduces_glare_in_the_brush_while_preserving_texture_and_warm_foreground() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(180, 120, |x, y| {
            if x >= 108 {
                return Rgb([188, 141, 108]);
            }
            let distance = (x as f32 - 74.0).hypot((y as f32 - 58.0) * 1.3);
            let veil = (1.0 - smoothstep((distance - 25.0) / 39.0)) * 64.0;
            let detail = if (x + y).is_multiple_of(2) { 4 } else { -4 };
            let light = (veil as i32 + detail + y as i32 / 12).max(0);
            Rgb([74 + light as u8, 104 + light as u8, 121 + light as u8])
        }));
        let brush = stroke(&[(49.0, 57.0), (117.0, 58.0)], 82.0, 0.53, "brush");
        let definition = patch_definition((9.0, 58.0), vec![brush.clone()]);
        let output = render(&image, &definition);
        assert_eq!(output.dimensions(), image.dimensions());
        let at = |im: &DynamicImage, x, y| im.get_pixel(x, y)[1];
        assert!(at(&image, 74, 58) - at(&output, 74, 58) > 25);
        assert!(at(&output, 74, 58) - at(&output, 75, 58) >= 5);
        assert_eq!(output.get_pixel(111, 58), image.get_pixel(111, 58));
        assert_eq!(output.get_pixel(166, 60), image.get_pixel(166, 60));
        assert_eq!(output.get_pixel(71, 2), image.get_pixel(71, 2));

        let patch = build_patch(&image, false, &definition, &json!({}))
            .unwrap()
            .unwrap();
        let with_strength = |amount| {
            composite_patches_on_image(&image, &json!({
            "aiPatches": [{"visible": true, "patchData": patch,
                "subMasks": [{"type": "reduce-reflection", "parameters": {"reflectionStrength": amount}}]}]
        })).unwrap()
        };
        let half = at(&with_strength(50), 74, 58);
        let midpoint = (f32::from(at(&image, 74, 58)) + f32::from(at(&output, 74, 58))) / 2.0;
        assert!((f32::from(half) - midpoint).abs() <= 1.5);
        assert_eq!(at(&with_strength(0), 74, 58), at(&image, 74, 58));

        let erased = patch_definition(
            (9.0, 58.0),
            vec![
                brush,
                stroke(&[(49.0, 57.0), (117.0, 58.0)], 98.0, 0.0, "eraser"),
            ],
        );
        assert!(
            build_patch(&image, false, &erased, &json!({}))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    #[ignore = "Requires retained museum JPEGs in RAW_EDITOR_REFLECTION_FIXTURES_DIR"]
    fn reduces_reflections_on_museum_photographs() {
        let folder = std::path::PathBuf::from(
            std::env::var_os("RAW_EDITOR_REFLECTION_FIXTURES_DIR").unwrap(),
        );
        let output =
            std::env::var_os("RAW_EDITOR_REFLECTION_EVIDENCE_DIR").map(std::path::PathBuf::from);
        let cases = [
            (
                "DSC04061",
                (305., 130.),
                vec![
                    stroke(&[(456., 18.), (635., 21.)], 246., 0.72, "brush"),
                    stroke(
                        &[(551., 113.), (633., 156.), (613., 225.)],
                        224.,
                        0.77,
                        "brush",
                    ),
                ],
                (545, 68),
                (306, 492),
                (486, 33, 625, 130),
                22.0,
            ),
            (
                "DSC04064",
                (490., 196.),
                vec![
                    stroke(
                        &[(22., 101.), (149., 82.), (263., 180.)],
                        248.,
                        0.72,
                        "brush",
                    ),
                    stroke(
                        &[(15., 225.), (184., 197.), (397., 268.)],
                        213.,
                        0.76,
                        "brush",
                    ),
                ],
                (108, 118),
                (308, 477),
                (57, 87, 177, 224),
                20.0,
            ),
        ];
        for (name, reference, strokes, glint, subject, area, required_drop) in cases {
            let photo = image::open(folder.join(format!("{name}-norm.jpg"))).unwrap();
            let result = render(&photo, &patch_definition(reference, strokes));
            let before = photo.get_pixel(glint.0, glint.1)[1];
            let after = result.get_pixel(glint.0, glint.1)[1];
            let (left, top, right, bottom) = area;
            let mut drop_sum = 0.0;
            for y in top..bottom {
                for x in left..right {
                    drop_sum +=
                        f32::from(photo.get_pixel(x, y)[1]) - f32::from(result.get_pixel(x, y)[1]);
                }
            }
            let average_drop = drop_sum / ((right - left) * (bottom - top)) as f32;
            assert!(
                average_drop >= required_drop,
                "{name}: mean reduction {average_drop:.1}"
            );
            assert_eq!(
                result.get_pixel(subject.0, subject.1),
                photo.get_pixel(subject.0, subject.1)
            );
            assert_eq!(result.dimensions(), photo.dimensions());
            if let Some(folder) = &output {
                result
                    .to_rgb8()
                    .save(folder.join(format!("{name}-reflection.png")))
                    .unwrap();
            }
            println!(
                "{name}: spot {before} → {after}, area mean reduction {average_drop:.1}, subject unchanged"
            );
        }
    }
}
