//! Reconstruct the background gradient across a brushed line using the same image.

use base64::{Engine as _, engine::general_purpose};
use image::{DynamicImage, GenericImageView, GrayImage, ImageEncoder, Luma, Rgb, RgbImage};
use serde::Deserialize;
use serde_json::Value;

use crate::color_management::linear_to_srgb_channel;
use crate::image_processing::{inverse_transform_mask, inverse_transform_point};
use crate::mask_generation::{AiPatchDefinition, MaskDefinition, generate_mask_bitmap};

type Color = [f32; 3];
type Chroma = [f32; 2];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Axis {
    Vertical,
    Horizontal,
}

impl Axis {
    fn xy(self, along: u32, across: u32) -> (u32, u32) {
        match self {
            Self::Vertical => (across, along),
            Self::Horizontal => (along, across),
        }
    }
}

#[derive(Clone, Copy)]
struct Span {
    along: u32,
    start: u32,
    end: u32,
}

#[derive(Clone, Copy)]
struct Guide {
    position: f32,
    color: Color,
    confidence: f32,
    locality: f32,
}

struct Scan {
    span: Span,
    before: Option<Guide>,
    after: Option<Guide>,
}

#[derive(Default, Deserialize)]
struct Stroke {
    #[serde(default)]
    tool: String,
    #[serde(default)]
    points: Vec<Point>,
}

#[derive(Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

struct Patch {
    origin: (u32, u32),
    color: RgbImage,
    mask: GrayImage,
}

pub(super) fn build_patch(
    image: &DynamicImage,
    is_raw: bool,
    patch_definition: &AiPatchDefinition,
    adjustments: &Value,
) -> Result<Option<Value>, String> {
    let source = Source { image, is_raw };
    let (width, height) = image.dimensions();
    let turns = adjustments
        .get("orientationSteps")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let (edit_w, edit_h) = if turns.is_multiple_of(2) {
        (width, height)
    } else {
        (height, width)
    };
    let Some(sub_mask) = patch_definition
        .sub_masks
        .iter()
        .find(|mask| mask.mask_type == "remove-line")
    else {
        return Ok(None);
    };
    let Some(lines) = sub_mask.parameters.get("lines").and_then(Value::as_array) else {
        return Ok(None);
    };
    let directions: Vec<_> = lines
        .iter()
        .map(|line| {
            let stroke = serde_json::from_value::<Stroke>(line.clone()).unwrap_or_default();
            let direction = stroke_direction(&stroke.points, (edit_w, edit_h), adjustments);
            (stroke.tool == "eraser", direction)
        })
        .collect();

    let mut masks = Vec::new();
    let mut bounds = (width, height, 0, 0);
    for axis in [Axis::Vertical, Axis::Horizontal] {
        let mut group = Vec::new();
        let mut tangent_sum = 0.0;
        let mut distance_sum = 0.0;
        for (line, (eraser, (line_axis, tangent, distance))) in lines.iter().zip(&directions) {
            if *eraser || *line_axis == axis {
                group.push(line.clone());
            }
            if !eraser && *line_axis == axis {
                tangent_sum += tangent * distance;
                distance_sum += distance;
            }
        }
        if distance_sum <= 0.0 {
            continue;
        }
        let mut stroke_mask = sub_mask.clone();
        stroke_mask.parameters["lines"] = Value::Array(group);
        let definition = MaskDefinition {
            id: patch_definition.id.clone(),
            name: patch_definition.name.clone(),
            visible: true,
            invert: false,
            opacity: 100.0,
            adjustments: Value::Null,
            sub_masks: vec![stroke_mask],
        };
        let Some(mask) = generate_mask_bitmap(&definition, edit_w, edit_h, 1.0, (0.0, 0.0), None)
        else {
            continue;
        };
        let mask = inverse_transform_mask(mask, adjustments);
        let Some(crop) = nonzero_bounds(&mask) else {
            continue;
        };
        bounds = (
            bounds.0.min(crop.0),
            bounds.1.min(crop.1),
            bounds.2.max(crop.2),
            bounds.3.max(crop.3),
        );
        masks.push((
            axis,
            (tangent_sum / distance_sum) as f32,
            crop,
            image::imageops::crop_imm(&mask, crop.0, crop.1, crop.2 - crop.0, crop.3 - crop.1)
                .to_image(),
        ));
    }
    if masks.is_empty() {
        return Ok(None);
    }
    let mut patch = Patch {
        origin: (bounds.0, bounds.1),
        color: RgbImage::new(bounds.2 - bounds.0, bounds.3 - bounds.1),
        mask: GrayImage::new(bounds.2 - bounds.0, bounds.3 - bounds.1),
    };
    for (axis, tangent, crop, mask) in masks {
        repair(&source, &mask, (crop.0, crop.1), axis, tangent, &mut patch);
    }
    if !patch.mask.as_raw().iter().any(|&alpha| alpha > 0) {
        return Ok(None);
    }
    encode_patch(patch, is_raw).map(Some)
}

fn stroke_direction(
    points: &[Point],
    dimensions: (u32, u32),
    adjustments: &Value,
) -> (Axis, f64, f64) {
    let Some((first, last)) = points.first().zip(points.last()) else {
        return (Axis::Vertical, 0.0, 0.0);
    };
    let unwarp = |point: &Point| {
        inverse_transform_point(
            point.x,
            point.y,
            dimensions.0 as f64,
            dimensions.1 as f64,
            adjustments,
        )
    };
    let (x0, y0) = unwarp(first);
    let (x1, y1) = unwarp(last);
    let (dx, dy) = (x1 - x0, y1 - y0);
    if dx.abs() > dy.abs() {
        (Axis::Horizontal, dy / dx, dx.abs())
    } else if dy.abs() > 0.0 {
        (Axis::Vertical, dx / dy, dy.abs())
    } else {
        // A click is still useful for a short mark.
        (Axis::Vertical, 0.0, 1.0)
    }
}

fn nonzero_bounds(mask: &GrayImage) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (mask.width(), mask.height(), 0, 0);
    for (y, row) in mask
        .as_raw()
        .chunks_exact(mask.width() as usize)
        .enumerate()
    {
        if let Some(first) = row.iter().position(|&alpha| alpha != 0) {
            let end = row.iter().rposition(|&alpha| alpha != 0).unwrap_or(first) + 1;
            (x0, y0, x1, y1) = (
                x0.min(first as u32),
                y0.min(y as u32),
                x1.max(end as u32),
                y as u32 + 1,
            );
        }
    }
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

struct Source<'a> {
    image: &'a DynamicImage,
    is_raw: bool,
}

impl Source<'_> {
    fn pixel(&self, x: u32, y: u32) -> Color {
        if self.is_raw {
            let linear_rgb = match self.image {
                DynamicImage::ImageRgb32F(image) => Some(image.get_pixel(x, y).0),
                DynamicImage::ImageRgba32F(image) => {
                    let [r, g, b, _] = image.get_pixel(x, y).0;
                    Some([r, g, b])
                }
                _ => None,
            };
            if let Some(rgb) = linear_rgb {
                return rgb.map(|value| 255.0 * linear_to_srgb_channel(value));
            }
        }
        let [r, g, b, _] = self.image.get_pixel(x, y).0;
        [r as f32, g as f32, b as f32]
    }
}

fn chroma([r, g, b]: Color) -> Chroma {
    let scale = 96.0 + (r + g + b) / 3.0;
    [(b - r) / scale, (g - (r + b) / 2.0) / scale]
}

fn difference(a: Chroma, b: Chroma) -> f32 {
    (a[0] - b[0]).abs() + 0.6 * (a[1] - b[1]).abs()
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(before: Color, after: Color, amount: f32) -> Color {
    std::array::from_fn(|channel| before[channel] + (after[channel] - before[channel]) * amount)
}

fn guide(source: &Source<'_>, axis: Axis, span: Span, before: bool, limit: u32) -> Option<Guide> {
    let signed = if before { -1 } else { 1 };
    let anchor = if before { span.start } else { span.end } as i64;
    let width = span.end - span.start + 1;
    let step = i64::from((width / 80).clamp(1, 8));
    let mut colors = [[0.0; 5]; 3];
    let mut count = 0;
    let mut positions = 0;
    for i in 1..=5 {
        let across = anchor + signed * step * i;
        if across < 0 || across >= i64::from(limit) {
            break;
        }
        let (x, y) = axis.xy(span.along, across as u32);
        for (channel, value) in source.pixel(x, y).into_iter().enumerate() {
            colors[channel][count] = value;
        }
        count += 1;
        positions += across;
    }
    if count < 3 {
        return None;
    }
    Some(Guide {
        position: positions as f32 / count as f32,
        confidence: 1.0,
        locality: 1.0,
        color: colors.map(|mut channel| {
            channel[..count].sort_unstable_by(f32::total_cmp);
            channel[count / 2]
        }),
    })
}

fn median_chroma(colors: &mut [Chroma]) -> Option<Chroma> {
    if colors.is_empty() {
        return None;
    }
    let middle = colors.len() / 2;
    colors.select_nth_unstable_by(middle, |a, b| a[0].total_cmp(&b[0]));
    let first = colors[middle][0];
    colors.select_nth_unstable_by(middle, |a, b| a[1].total_cmp(&b[1]));
    Some([first, colors[middle][1]])
}

fn background_chroma(source: &Source<'_>, axis: Axis, scans: &[Scan]) -> Option<Chroma> {
    let mut agreed = Vec::new();
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut centers = Vec::new();
    for scan in scans {
        let a = scan.before.map(|guide| chroma(guide.color));
        let b = scan.after.map(|guide| chroma(guide.color));
        before.extend(a);
        after.extend(b);
        match (a, b) {
            (Some(a), Some(b)) if difference(a, b) < 0.105 => {
                agreed.push([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]);
            }
            (Some(value), None) | (None, Some(value)) => agreed.push(value),
            _ => {}
        }
        let span = scan.span;
        let (x, y) = axis.xy(span.along, span.start + (span.end - span.start) / 2);
        centers.push(chroma(source.pixel(x, y)));
    }
    if agreed.len() >= (scans.len() / 8).max(1) {
        return median_chroma(&mut agreed);
    }
    let center = median_chroma(&mut centers)?;
    [median_chroma(&mut before), median_chroma(&mut after)]
        .into_iter()
        .flatten()
        .min_by(|a, b| difference(*a, center).total_cmp(&difference(*b, center)))
}

/// A foreground edge can obscure a sampling side for part of a stroke. Follow
/// the same side from the nearest clear scan, within the width of the brush.
fn nearby_guides(
    scans: &[Scan],
    reference: Chroma,
    before: bool,
    across_limit: u32,
) -> Vec<Option<Guide>> {
    let accepted: Vec<_> = scans
        .iter()
        .map(|scan| if before { scan.before } else { scan.after })
        .map(|guide| guide.filter(|guide| difference(chroma(guide.color), reference) < 0.09))
        .collect();
    let track: Vec<_> = scans
        .iter()
        .zip(&accepted)
        .filter_map(|(scan, guide)| guide.map(|guide| (scan.span.along, guide)))
        .collect();
    scans
        .iter()
        .map(|scan| {
            let span = scan.span;
            let width = span.end - span.start + 1;
            let available = if before {
                span.start
            } else {
                across_limit - 1 - span.end
            };
            if available < (width / 80).clamp(1, 8) * 3 {
                return None;
            }
            let edge = if before { span.start } else { span.end } as f32;
            let same_side =
                |guide: Guide| (edge - guide.position).abs() < (width as f32 * 0.52).max(8.0);
            let seek = |position: u32| {
                let index = track.partition_point(|(along, _)| *along < position);
                [
                    index.checked_sub(1).and_then(|i| track.get(i)),
                    track.get(index),
                ]
                .into_iter()
                .flatten()
                .filter(|(_, guide)| same_side(*guide))
                .min_by_key(|(along, _)| along.abs_diff(position))
                .copied()
            };

            // Average guides along the stroke so isolated glints and transitions
            // between one- and two-sided sampling do not imprint horizontal bands.
            let radius = (width / 4).clamp(12, 340) as i64;
            let (nearest, mut fallback) = seek(span.along)?;
            let gap = nearest.abs_diff(span.along) as f32;
            let locality = 1.0 - smoothstep((gap / radius as f32 - 0.07) / 0.67);
            let mut samples = Vec::with_capacity(9);
            for step in -4..=4 {
                let position = (i64::from(span.along) + radius * step / 4).max(0) as u32;
                if let Some((along, guide)) = seek(position)
                    && i64::from(along.abs_diff(position)) <= (radius / 6).max(1)
                {
                    samples.push(guide);
                }
            }
            if samples.len() >= 3 {
                samples.sort_unstable_by(|a, b| a.color[1].total_cmp(&b.color[1]));
                let median = samples[samples.len() / 2].color[1];
                let mut color = [0.0; 3];
                let mut position = 0.0;
                let mut weight_sum = 0.0;
                for sample in &samples {
                    let weight = 1.0 - smoothstep(((sample.color[1] - median).abs() - 7.0) / 12.0);
                    position += sample.position * weight;
                    for (sum, value) in color.iter_mut().zip(sample.color) {
                        *sum += value * weight;
                    }
                    weight_sum += weight;
                }
                return Some(Guide {
                    position: position / weight_sum,
                    color: color.map(|sum| sum / weight_sum),
                    confidence: 1.0,
                    locality,
                });
            }
            if nearest != span.along {
                let offset = (radius / 2) as u32;
                let inward = if nearest < span.along {
                    nearest.saturating_sub(offset)
                } else {
                    nearest.saturating_add(offset)
                };
                if let Some((position, alternate)) = seek(inward)
                    && position.abs_diff(inward) <= offset / 2
                {
                    fallback.color = mix(fallback.color, alternate.color, 1.0 - locality);
                }
            }
            fallback.locality = locality;
            fallback.confidence = 1.0 - smoothstep((gap / width as f32 - 0.9) / 1.35);
            (fallback.confidence > 0.0).then_some(fallback)
        })
        .collect()
}

fn repair(
    source: &Source<'_>,
    mask: &GrayImage,
    origin: (u32, u32),
    axis: Axis,
    tangent: f32,
    patch: &mut Patch,
) {
    let (along_count, across_count) = axis.xy(mask.width(), mask.height());
    let (along_origin, across_origin) = axis.xy(origin.0, origin.1);
    let (along_limit, across_limit) = axis.xy(source.image.width(), source.image.height());
    let mut scans = Vec::new();
    for along in 0..along_count {
        let sample_mask = |across| {
            let (x, y) = axis.xy(along, across);
            mask.get_pixel(x, y)[0]
        };
        let mut across = 0;
        while across < across_count {
            if sample_mask(across) == 0 {
                across += 1;
                continue;
            }
            let start = across;
            while across + 1 < across_count && sample_mask(across + 1) > 0 {
                across += 1;
            }
            let span = Span {
                along: along + along_origin,
                start: start + across_origin,
                end: across + across_origin,
            };
            scans.push(Scan {
                span,
                before: guide(source, axis, span, true, across_limit),
                after: guide(source, axis, span, false, across_limit),
            });
            across += 1;
        }
    }
    let Some(reference) = background_chroma(source, axis, &scans) else {
        return;
    };
    let before = nearby_guides(&scans, reference, true, across_limit);
    let after = nearby_guides(&scans, reference, false, across_limit);
    for ((scan, before), after) in scans.into_iter().zip(before).zip(after) {
        let span = scan.span;
        let radius = i64::from(((span.end - span.start + 1) / 26).clamp(2, 26));
        for across in span.start..=span.end {
            let (expected, confidence) = match (before, after) {
                (Some(a), Some(b)) => {
                    let start = a.position.min(span.start as f32 - 1.0);
                    let end = b.position.max(span.end as f32 + 1.0);
                    let position = (across as f32 - start) / (end - start);
                    let amount = smoothstep(position);
                    let donor_weight = |guide: Guide, other: Guide| {
                        let light_step = (guide.color[1] - other.color[1]).abs();
                        let only_one_local = (1.0 - guide.locality) * other.locality;
                        guide.confidence
                            * (1.0 - only_one_local * smoothstep((light_step - 26.0) / 22.0))
                    };
                    let weight_a = (1.0 - amount) * donor_weight(a, b);
                    let weight_b = amount * donor_weight(b, a);
                    (
                        mix(
                            a.color,
                            b.color,
                            weight_b / (weight_a + weight_b).max(f32::EPSILON),
                        ),
                        a.confidence.max(b.confidence),
                    )
                }
                (Some(guide), None) | (None, Some(guide)) => (guide.color, guide.confidence),
                (None, None) => break,
            };
            let (x, y) = axis.xy(span.along, across);
            let color = source.pixel(x, y);
            let pixel_chroma = chroma(color);
            let distance = difference(pixel_chroma, reference);
            let protection = 1.0 - smoothstep((distance - 0.12) / 0.115);
            let alpha = (f32::from(mask.get_pixel(x - origin.0, y - origin.1)[0])
                * protection
                * confidence)
                .round() as u8;
            let (px, py) = (x - patch.origin.0, y - patch.origin.1);
            if alpha == 0 || alpha <= patch.mask.get_pixel(px, py)[0] {
                continue;
            }

            // Average along the line to estimate its lighting, then keep the fine residual.
            let mut sum = color;
            let mut count = 1.0;
            let mut perpendicular_edge: f32 = 0.0;
            for offset in [-radius, -radius / 2, radius / 2, radius] {
                let along = i64::from(span.along) + offset;
                let across = i64::from(across) + (tangent * offset as f32).round() as i64;
                if along < 0
                    || across < 0
                    || along >= i64::from(along_limit)
                    || across >= i64::from(across_limit)
                {
                    continue;
                }
                let (sx, sy) = axis.xy(along as u32, across as u32);
                let sample = source.pixel(sx, sy);
                let color_weight =
                    1.0 - smoothstep((difference(chroma(sample), pixel_chroma) - 0.04) / 0.10);
                let light_step = (sample[1] - color[1]).abs();
                perpendicular_edge = perpendicular_edge.max(light_step * color_weight);
                let weight = color_weight * (1.0 - smoothstep((light_step - 9.0) / 18.0));
                for channel in 0..3 {
                    sum[channel] += sample[channel] * weight;
                }
                count += weight;
            }
            // Preserve a strong edge running across the stroke, such as a nearby plinth.
            let alpha = (f32::from(alpha) * (1.0 - smoothstep((perpendicular_edge - 17.0) / 22.0)))
                .round() as u8;
            if alpha == 0 || alpha <= patch.mask.get_pixel(px, py)[0] {
                continue;
            }
            let corrected = std::array::from_fn(|channel| {
                (expected[channel] + color[channel] - sum[channel] / count)
                    .round()
                    .clamp(0.0, 255.0) as u8
            });
            patch.color.put_pixel(px, py, Rgb(corrected));
            patch.mask.put_pixel(px, py, Luma([alpha]));
        }
    }
}

fn encode_patch(patch: Patch, is_raw: bool) -> Result<Value, String> {
    let encode = |pixels: &[u8], color_type: image::ExtendedColorType| {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(pixels, patch.mask.width(), patch.mask.height(), color_type)
            .map_err(|err| err.to_string())?;
        Ok::<String, String>(general_purpose::STANDARD.encode(bytes))
    };
    Ok(serde_json::json!({
        "color": encode(patch.color.as_raw(), image::ExtendedColorType::Rgb8)?,
        "mask": encode(patch.mask.as_raw(), image::ExtendedColorType::L8)?,
        "offsetX": patch.origin.0,
        "offsetY": patch.origin.1,
        "width": patch.mask.width(),
        "height": patch.mask.height(),
        "isSrgbEncoded": is_raw,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_loader::composite_patches_on_image;

    fn stroke(points: &[(f64, f64)], brush_size: f64, feather: f64, tool: &str) -> Value {
        serde_json::json!({"tool": tool, "brushSize": brush_size, "feather": feather,
            "points": points.iter().map(|&(x,y)| serde_json::json!({"x":x,"y":y})).collect::<Vec<_>>()})
    }

    fn definition(lines: Vec<Value>) -> Value {
        serde_json::json!({ "id": "fixture-patch", "prompt": "", "name": "Remove Line",
            "visible":true, "invert":false, "subMasks":[{
                "id":"line", "type":"remove-line", "mode":"additive", "visible":true,
                "opacity":100,"parameters":{"lines":lines}
            }] })
    }

    fn render(image: &DynamicImage, lines: Vec<Value>, mut adjustments: Value) -> DynamicImage {
        let mut edit = definition(lines);
        let definition = serde_json::from_value(edit.clone()).unwrap();
        if let Some(patch) = build_patch(image, false, &definition, &adjustments).unwrap() {
            edit["patchData"] = patch;
        }
        adjustments["aiPatches"] = serde_json::json!([edit]);
        composite_patches_on_image(image, &adjustments).unwrap()
    }

    #[test]
    fn repairs_a_rotated_stroke_and_preserves_pixels_at_a_warm_edge() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(110, 140, |x, y| {
            if y >= 80 && x < 44 {
                return Rgb([173, 125, 74]);
            }
            if (45..=49).contains(&x) {
                return Rgb([153, 165, 179]);
            }
            Rgb([90, 112, 126])
        }));
        let line = stroke(&[(12.0, 47.0), (128.0, 47.0)], 22.0, 0.28, "brush");
        let result = render(
            &image,
            vec![line.clone()],
            serde_json::json!({"orientationSteps":1}),
        );
        assert_eq!(result.get_pixel(47, 45).0, [90, 112, 126, 255]);
        assert_eq!(result.get_pixel(41, 90), image.get_pixel(41, 90));
        assert_eq!(result.get_pixel(20, 40), image.get_pixel(20, 40));
        let erased = render(
            &image,
            vec![
                line,
                stroke(&[(4.0, 47.0), (135.0, 47.0)], 50.0, 0.0, "eraser"),
            ],
            serde_json::json!({"orientationSteps":1}),
        );
        assert_eq!(erased.as_bytes(), image.as_bytes());
    }

    #[test]
    #[ignore = "Uses local museum JPEGs specified by RAW_EDITOR_LINE_FIXTURES_DIR"]
    fn repairs_line_artifacts_in_real_photographs() {
        use std::path::PathBuf;
        let folder = PathBuf::from(std::env::var_os("RAW_EDITOR_LINE_FIXTURES_DIR").unwrap());
        let output = std::env::var_os("RAW_EDITOR_LINE_EVIDENCE_DIR").map(PathBuf::from);
        let files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        let cases = [
            (
                "DSC04078",
                (493.0, 0.0),
                (502.0, 978.0),
                164.0,
                0.32,
                (464, 110, 478, 200),
                (448, 110, 460, 200),
            ),
            (
                "DSC04082",
                (33.0, 0.0),
                (39.0, 998.0),
                55.0,
                0.38,
                (31, 120, 40, 680),
                (60, 120, 68, 680),
            ),
            (
                "DSC04091_1",
                (0.0, 989.0),
                (181.0, 989.0),
                70.0,
                0.2,
                (9, 977, 59, 1004),
                (9, 925, 59, 950),
            ),
            (
                "DSC04091_2",
                (0.0, 989.0),
                (205.0, 989.0),
                70.0,
                0.2,
                (9, 977, 59, 1004),
                (9, 925, 59, 950),
            ),
        ];
        let patch_contrast = |image: &DynamicImage,
                              line: (u32, u32, u32, u32),
                              bg: (u32, u32, u32, u32)| {
            let average = |(x0, y0, x1, y1)| {
                (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .map(|(x, y)| {
                        f64::from(
                            image.get_pixel(x * image.width() / 640, y * image.height() / 1024)[1],
                        )
                    })
                    .sum::<f64>()
                    / f64::from((x1 - x0) * (y1 - y0))
            };
            (average(line) - average(bg)).abs()
        };
        for (name, start, end, brush_width, feather, line, bg) in cases {
            let path = files
                .iter()
                .find(|path| {
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(|stem| {
                            stem.ends_with(name) || stem.ends_with(&format!("{name}-去反光"))
                        })
                })
                .unwrap_or_else(|| panic!("Missing fixture {name}"));
            let image = image::open(path).unwrap();
            let (sx, sy) = (
                f64::from(image.width()) / 640.0,
                f64::from(image.height()) / 1024.0,
            );
            let edit = stroke(
                &[(start.0 * sx, start.1 * sy), (end.0 * sx, end.1 * sy)],
                brush_width * sx,
                feather,
                "brush",
            );
            let result = render(&image, vec![edit], serde_json::json!({}));
            let contrast = |image: &DynamicImage| {
                if name == "DSC04082" {
                    let left = (9, 120, 17, 680);
                    (patch_contrast(image, line, bg) + patch_contrast(image, line, left)
                        - patch_contrast(image, left, bg))
                        / 2.0
                } else {
                    patch_contrast(image, line, bg)
                }
            };
            let (before, after) = (contrast(&image), contrast(&result));
            println!(
                "{name} {}×{} line contrast {before:.2} → {after:.2}",
                image.width(),
                image.height()
            );
            assert_eq!(image.dimensions(), result.dimensions());
            for y in (530..950).step_by(7) {
                for x in (190..404).step_by(7) {
                    let (x, y) = (x * image.width() / 640, y * image.height() / 1024);
                    assert_eq!(
                        image.get_pixel(x, y),
                        result.get_pixel(x, y),
                        "{name} at {x},{y}"
                    );
                }
            }
            if let Some(folder) = &output {
                result
                    .to_rgb8()
                    .save(folder.join(format!("{name}-line-cleanup.png")))
                    .unwrap();
            }
            if name.starts_with("DSC04091") {
                let shift = if name.ends_with("_1") { 0 } else { 21 };
                let near_chin = (114 + shift, 1003, 142 + shift, 1015);
                let remainder = patch_contrast(&result, near_chin, bg);
                assert!(
                    remainder < 16.0,
                    "{name} reflection at the chin: {remainder:.2}"
                );
            }
            assert!(
                before >= 2.0 && after <= before * 0.6,
                "{name} {before:.2} to {after:.2}"
            );
        }
    }
}
