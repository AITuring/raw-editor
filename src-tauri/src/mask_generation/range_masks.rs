//! Colour and luminance range sub-masks.
//!
//! Maps output pixels back to the range source and scores each sample against
//! the picked reference colour or luminance.

use image::GrayImage;
use image::Rgba;
use rayon::prelude::*;
use serde_json::Value;
use std::f32::consts::PI;

use super::{ParametricMaskParameters, RangeMaskSource, apply_grow_and_feather};

#[derive(Clone, Copy)]
pub(super) struct RangeMaskCoordinateMapper {
    pub(super) full_width: u32,
    pub(super) full_height: u32,
    pub(super) scaled_coarse_width: f32,
    pub(super) scaled_coarse_height: f32,
    pub(super) center_x: f32,
    pub(super) center_y: f32,
    pub(super) cos_angle: f32,
    pub(super) sin_angle: f32,
    pub(super) inverse_scale: f32,
    pub(super) flip_horizontal: bool,
    pub(super) flip_vertical: bool,
    pub(super) orientation_steps: u8,
}

impl RangeMaskCoordinateMapper {
    pub(super) fn new(
        params: &ParametricMaskParameters,
        full_width: u32,
        full_height: u32,
        scale: f32,
    ) -> Self {
        let angle_radians = params.rotation * PI / 180.0;
        let cos_angle = angle_radians.cos();
        let sin_angle = angle_radians.sin();
        let (coarse_width, coarse_height) = if params.orientation_steps % 2 == 1 {
            (full_height, full_width)
        } else {
            (full_width, full_height)
        };
        let scaled_coarse_width = coarse_width as f32 * scale;
        let scaled_coarse_height = coarse_height as f32 * scale;
        Self {
            full_width,
            full_height,
            scaled_coarse_width,
            scaled_coarse_height,
            center_x: scaled_coarse_width / 2.0,
            center_y: scaled_coarse_height / 2.0,
            cos_angle,
            sin_angle,
            inverse_scale: 1.0 / scale,
            flip_horizontal: params.flip_horizontal,
            flip_vertical: params.flip_vertical,
            orientation_steps: params.orientation_steps,
        }
    }

    pub(super) fn source_coordinates(
        self,
        output_x: u32,
        output_y: u32,
        crop_offset: (f32, f32),
        output_origin: (u32, u32),
    ) -> Option<(u32, u32)> {
        let x_uncropped = (output_x + output_origin.0) as f32 + crop_offset.0;
        let y_uncropped = (output_y + output_origin.1) as f32 + crop_offset.1;
        let x_centered = x_uncropped - self.center_x;
        let y_centered = y_uncropped - self.center_y;
        let x_unrotated = x_centered * self.cos_angle + y_centered * self.sin_angle + self.center_x;
        let y_unrotated =
            -x_centered * self.sin_angle + y_centered * self.cos_angle + self.center_y;
        let x_unflipped = if self.flip_horizontal {
            self.scaled_coarse_width - x_unrotated
        } else {
            x_unrotated
        };
        let y_unflipped = if self.flip_vertical {
            self.scaled_coarse_height - y_unrotated
        } else {
            y_unrotated
        };
        let (x_unrotated_coarse, y_unrotated_coarse) = match self.orientation_steps {
            0 => (x_unflipped, y_unflipped),
            1 => (y_unflipped, self.scaled_coarse_width - x_unflipped),
            2 => (
                self.scaled_coarse_width - x_unflipped,
                self.scaled_coarse_height - y_unflipped,
            ),
            3 => (self.scaled_coarse_height - y_unflipped, x_unflipped),
            _ => (x_unflipped, y_unflipped),
        };
        if x_unrotated_coarse < 0.0 || y_unrotated_coarse < 0.0 {
            return None;
        }
        let source_x = (x_unrotated_coarse * self.inverse_scale) as u32;
        let source_y = (y_unrotated_coarse * self.inverse_scale) as u32;
        (source_x < self.full_width && source_y < self.full_height).then_some((source_x, source_y))
    }
}

impl ParametricMaskParameters {
    // Older presets store -10000 for both coordinates. A later manual pick
    // overrides their HSL fields, including in previously saved edits.
    fn preset_rgb(&self) -> Option<Rgba<u8>> {
        if self.target_x >= 0.0 || self.target_y >= 0.0 {
            return None;
        }
        let h = self.target_hue?;
        let s = self.target_sat? / 100.0;
        let l = self.target_lum? / 100.0;
        if !h.is_finite() || !(0.0..=1.0).contains(&s) || !(0.0..=1.0).contains(&l) {
            return None;
        }
        let a = s * l.min(1.0 - l);
        let channel = |offset: f32| {
            let k = (offset + h / 30.0).rem_euclid(12.0);
            let value = l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
            (value * 255.0).round() as u8
        };
        Some(Rgba([channel(0.0), channel(8.0), channel(4.0), 255]))
    }

    fn sample_point(&self, source: &dyn RangeMaskSource) -> Option<(u32, u32)> {
        let (width, height) = source.source_dimensions();
        let (x, y) = (self.target_x.round(), self.target_y.round());
        (self.target_x >= 0.0 && self.target_y >= 0.0 && x < width as f64 && y < height as f64)
            .then_some((x as u32, y as u32))
    }

    pub(super) fn has_target(&self, color: bool) -> bool {
        (self.target_x >= 0.0 && self.target_y >= 0.0) || (color && self.preset_rgb().is_some())
    }

    pub(super) fn has_reference(&self, source: &dyn RangeMaskSource, color: bool) -> bool {
        self.sample_point(source).is_some() || (color && self.preset_rgb().is_some())
    }
}

#[derive(Clone, Copy)]
pub(super) enum RangeMaskMatch {
    Color { tolerance_squared: f32 },
    Luminance { tolerance: f32 },
}

impl RangeMaskMatch {
    pub(super) fn intensity(self, pixel: Rgba<u8>, reference: Rgba<u8>) -> u8 {
        match self {
            Self::Color { tolerance_squared } => {
                let distance_squared = (pixel[0] as f32 - reference[0] as f32).powi(2)
                    + (pixel[1] as f32 - reference[1] as f32).powi(2)
                    + (pixel[2] as f32 - reference[2] as f32).powi(2);
                if distance_squared <= tolerance_squared {
                    ((1.0 - distance_squared.sqrt() / tolerance_squared.sqrt()) * 255.0) as u8
                } else {
                    0
                }
            }
            Self::Luminance { tolerance } => {
                let reference_luma = 0.299 * reference[0] as f32
                    + 0.587 * reference[1] as f32
                    + 0.114 * reference[2] as f32;
                let luma =
                    0.299 * pixel[0] as f32 + 0.587 * pixel[1] as f32 + 0.114 * pixel[2] as f32;
                let distance = (luma - reference_luma).abs();
                if distance <= tolerance {
                    ((1.0 - distance / tolerance) * 255.0) as u8
                } else {
                    0
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn generate_range_bitmap_from_parameters(
    params: &ParametricMaskParameters,
    width: u32,
    height: u32,
    scale: f32,
    crop_offset: (f32, f32),
    output_origin: (u32, u32),
    source: &dyn RangeMaskSource,
    range_match: RangeMaskMatch,
) -> Option<GrayImage> {
    let (full_w, full_h) = source.source_dimensions();

    let reference = if let Some((x, y)) = params.sample_point(source) {
        source.sample_rgba8(x, y)?
    } else if matches!(range_match, RangeMaskMatch::Color { .. }) {
        params.preset_rgb()?
    } else {
        return None;
    };
    let mut mask = GrayImage::new(width, height);
    if width == 0 || height == 0 {
        return Some(mask);
    }
    let mapper = RangeMaskCoordinateMapper::new(params, full_w, full_h, scale);
    mask.as_mut()
        .par_chunks_mut(width as usize)
        .enumerate()
        .for_each(|(output_y, mask_row)| {
            let mut source_coordinates = Vec::with_capacity(width as usize);
            let mut output_columns = Vec::with_capacity(width as usize);
            for output_x in 0..width {
                if let Some(coordinates) =
                    mapper.source_coordinates(output_x, output_y as u32, crop_offset, output_origin)
                {
                    source_coordinates.push(coordinates);
                    output_columns.push(output_x as usize);
                }
            }
            let mut source_pixels = vec![Rgba([0, 0, 0, 0]); source_coordinates.len()];
            let sampled = source.sample_rgba8_points(&source_coordinates, &mut source_pixels);
            debug_assert!(
                sampled,
                "validated range-mask source coordinates must be readable"
            );
            if !sampled {
                return;
            }
            for (output_x, pixel) in output_columns.into_iter().zip(source_pixels) {
                mask_row[output_x] = range_match.intensity(pixel, reference);
            }
        });

    Some(mask)
}

pub(super) fn generate_color_bitmap_from_parameters(
    params: &ParametricMaskParameters,
    width: u32,
    height: u32,
    scale: f32,
    crop_offset: (f32, f32),
    output_origin: (u32, u32),
    source: &dyn RangeMaskSource,
) -> Option<GrayImage> {
    let tolerance = (params.tolerance * 2.55).max(1.0);
    generate_range_bitmap_from_parameters(
        params,
        width,
        height,
        scale,
        crop_offset,
        output_origin,
        source,
        RangeMaskMatch::Color {
            // Preset tolerance is a radius in RGB space. Preserve the
            // existing per-channel tolerance for manually sampled masks.
            tolerance_squared: tolerance.powi(2)
                * if params.preset_rgb().is_some() {
                    1.0
                } else {
                    3.0
                },
        },
    )
}

pub(super) fn generate_color_bitmap(
    params_value: &Value,
    width: u32,
    height: u32,
    scale: f32,
    crop_offset: (f32, f32),
    range_source: Option<&dyn RangeMaskSource>,
) -> Option<GrayImage> {
    let params: ParametricMaskParameters = serde_json::from_value(params_value.clone()).ok()?;
    let mut mask = generate_color_bitmap_from_parameters(
        &params,
        width,
        height,
        scale,
        crop_offset,
        (0, 0),
        range_source?,
    )?;
    apply_grow_and_feather(&mut mask, params.grow, params.feather, width, height);
    Some(mask)
}

pub(super) fn generate_luminance_bitmap_from_parameters(
    params: &ParametricMaskParameters,
    width: u32,
    height: u32,
    scale: f32,
    crop_offset: (f32, f32),
    output_origin: (u32, u32),
    source: &dyn RangeMaskSource,
) -> Option<GrayImage> {
    generate_range_bitmap_from_parameters(
        params,
        width,
        height,
        scale,
        crop_offset,
        output_origin,
        source,
        RangeMaskMatch::Luminance {
            tolerance: (params.tolerance * 2.55).max(1.0),
        },
    )
}

pub(super) fn generate_luminance_bitmap(
    params_value: &Value,
    width: u32,
    height: u32,
    scale: f32,
    crop_offset: (f32, f32),
    range_source: Option<&dyn RangeMaskSource>,
) -> Option<GrayImage> {
    let params: ParametricMaskParameters = serde_json::from_value(params_value.clone()).ok()?;
    let mut mask = generate_luminance_bitmap_from_parameters(
        &params,
        width,
        height,
        scale,
        crop_offset,
        (0, 0),
        range_source?,
    )?;
    apply_grow_and_feather(&mut mask, params.grow, params.feather, width, height);
    Some(mask)
}
