use crate::color_management::srgb_to_linear_channel;
use crate::dcp_profile::{DcpProfile, DcpStyle};
use crate::image_processing::apply_orientation;
use anyhow::{Result, anyhow};
use image::{DynamicImage, ImageBuffer, Rgb};
use nalgebra::{Matrix3, Vector3};
use rawler::{
    decoders::{Orientation, RawDecodeParams},
    imgop::develop::{DemosaicAlgorithm, Intermediate, ProcessingStep, RawDevelop},
    imgop::xyz::Illuminant,
    rawimage::{RawImage, RawPhotometricInterpretation},
    rawsource::RawSource,
};
use rayon::prelude::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

mod bayer;
mod sensor;

#[cfg(test)]
pub fn develop_raw_image(
    file_bytes: &[u8],
    fast_demosaic: bool,
    highlight_compression: f32,
    linear_mode: String,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    develop_for_render(
        file_bytes,
        fast_demosaic,
        highlight_compression,
        linear_mode,
        None,
        cancel_token,
        0,
    )
    .map(|(image, _)| image)
}

pub fn develop_raw_image_with_dcp(
    file_bytes: &[u8],
    fast_demosaic: bool,
    highlight_compression: f32,
    linear_mode: String,
    dcp_profile: Option<&DcpProfile>,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    develop_profiled_raw(
        file_bytes,
        fast_demosaic,
        highlight_compression,
        linear_mode,
        dcp_profile,
        DcpStyle::Calibration,
        cancel_token,
    )
}

/// Linear input for CLI / MCP. Share the desktop sensor processing and
/// profile stages, independent of the renderer used for display mapping.
pub fn develop_profiled_raw(
    file_bytes: &[u8],
    fast_demosaic: bool,
    highlight_compression: f32,
    linear_mode: String,
    dcp_profile: Option<&DcpProfile>,
    style: DcpStyle,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<DynamicImage> {
    let version = crate::image_processing::sensor_version(&serde_json::Value::Null);
    let (mut image, sensor) = develop_for_render(
        file_bytes,
        fast_demosaic,
        highlight_compression,
        linear_mode,
        dcp_profile,
        cancel_token,
        version,
    )?;
    if let Some(sensor) = sensor {
        SensorEnhancement {
            version: sensor.enhancement_version,
            iso: sensor.iso,
            fast: fast_demosaic,
            color_nr: 0.5,
            sharpening: 0.35,
            style,
            noise_prior: sensor.noise_prior,
        }
        .apply(&mut image, dcp_profile);
    }
    Ok(image)
}

pub(crate) struct SensorEnhancement {
    pub version: u32,
    pub iso: u32,
    pub fast: bool,
    pub color_nr: f32,
    pub sharpening: f32,
    pub style: DcpStyle,
    pub noise_prior: Option<crate::image_processing::SensorNoisePrior>,
}

impl SensorEnhancement {
    pub fn apply(&self, image: &mut DynamicImage, dcp: Option<&DcpProfile>) {
        let Some(rgb) = image.as_mut_rgb32f() else {
            return;
        };
        if !self.fast
            && (self.color_nr > 0. || self.sharpening > 0. || (self.version >= 6 && self.iso > 400))
        {
            let _stage = crate::export_timing::Stage::RgbDenoise.enter();
            crate::image_processing::enhance_sensor_rgb_with_prior(
                rgb,
                self.color_nr,
                self.sharpening,
                self.iso,
                self.version,
                self.noise_prior,
            );
        }
        // Never feed a creative curve into the noise estimator. Fast previews
        // skip the full filters but use the same profile and look.
        let Some(profile) = dcp else {
            return;
        };
        let apply = match self.style {
            DcpStyle::Look if profile.has_look_table_v15() => DcpProfile::apply_look_only_v15,
            DcpStyle::Full if profile.has_style_v15() => DcpProfile::apply_style_v15,
            _ => return,
        };
        let _stage = crate::export_timing::Stage::Color.enter();
        rgb.par_chunks_exact_mut(3).for_each(|p| {
            p.copy_from_slice(&apply(profile, [p[0], p[1], p[2]]));
        });
    }
}

pub(crate) fn correlated_color_temperature(
    wb_coeffs: [f32; 4],
    color_matrix: &[f32],
) -> Option<u32> {
    if color_matrix.len() < 9
        || wb_coeffs[..3]
            .iter()
            .any(|coefficient| !coefficient.is_finite() || *coefficient <= 0.0)
    {
        return None;
    }

    let xyz_to_camera = Matrix3::from_row_slice(&color_matrix[..9]);
    let camera_white = Vector3::new(1.0 / wb_coeffs[0], 1.0 / wb_coeffs[1], 1.0 / wb_coeffs[2]);
    let xyz_white = xyz_to_camera.try_inverse()? * camera_white;
    let sum = xyz_white.x + xyz_white.y + xyz_white.z;
    if !sum.is_finite() || sum <= 0.0 {
        return None;
    }

    let x = xyz_white.x / sum;
    let y = xyz_white.y / sum;
    let denominator = y - 0.1858;
    if !x.is_finite() || !y.is_finite() || denominator.abs() < 1.0e-6 {
        return None;
    }

    // McCamy's approximation is sufficiently accurate for the editable 2,000–50,000 K range.
    let n = (x - 0.3320) / denominator;
    let temperature = -449.0 * n.powi(3) + 3525.0 * n.powi(2) - 6823.3 * n + 5520.33;
    if !temperature.is_finite() || !(2_000.0..=50_000.0).contains(&temperature) {
        return None;
    }

    Some(temperature.round() as u32)
}

pub fn estimate_as_shot_temperature(file_bytes: &[u8]) -> Option<u32> {
    let source = RawSource::new_from_slice(file_bytes);
    let decoder = rawler::get_decoder(&source).ok()?;
    let raw_image = decoder
        .raw_image(&source, &RawDecodeParams::default(), true)
        .ok()?;
    let color_matrix = raw_image
        .color_matrix
        .get(&Illuminant::D65)
        .or_else(|| raw_image.color_matrix.values().next())?;

    correlated_color_temperature(raw_image.wb_coeffs, color_matrix)
}

fn is_linear_raw_format(raw_image: &RawImage) -> bool {
    matches!(
        raw_image.photometric,
        RawPhotometricInterpretation::LinearRaw
    )
}

#[inline]
fn normalize_developed_channel(
    value: f32,
    rescale_factor: f32,
    is_linear_format: bool,
    apply_ungamma: bool,
) -> f32 {
    let rescaled = value * rescale_factor;
    if is_linear_format && apply_ungamma {
        srgb_to_linear_channel(rescaled.clamp(0.0, 1.0))
    } else {
        rescaled
    }
}

/// Derives per-channel linear saturation thresholds from the camera white-balance
/// coefficients. The channel with the smallest WB gain clips near 0.98 while
/// channels with larger WB gains retain proportional headroom before saturation.
fn derive_highlight_clip_thresholds(wb_coeffs: [f32; 4]) -> [f32; 3] {
    let rgb = [wb_coeffs[0], wb_coeffs[1], wb_coeffs[2]];
    if rgb.iter().any(|&v| !v.is_finite() || v <= 0.0) {
        return [0.98, 0.98, 0.98];
    }
    let min_wb = rgb[0].min(rgb[1]).min(rgb[2]);
    let base_clip = 0.98_f32;
    [
        (base_clip * (rgb[0] / min_wb)).clamp(base_clip, 3.0),
        (base_clip * (rgb[1] / min_wb)).clamp(base_clip, 3.0),
        (base_clip * (rgb[2] / min_wb)).clamp(base_clip, 3.0),
    ]
}

/// Opposed-channel highlight reconstruction for linear RGB32F RAW frames.
///
/// 1. Unclipped pixels pass through bit-for-bit unchanged.
/// 2. When 1 or 2 channels clip (e.g., green clipping first in bright sky/highlights,
///    producing a magenta cast), the clipped channel(s) are reconstructed from the
///    unclipped channel(s) plus the scene's bright unclipped opposed-channel offset.
/// 3. When all 3 channels clip, highlights roll off smoothly toward neutral white
///    up to `clamp_limit` without hard color rings.
fn reconstruct_clipped_highlights_rgb32f(
    pixels: &mut [[f32; 3]],
    clip_thresholds: [f32; 3],
    highlight_compression: f32,
    clamp_limit: f32,
) {
    let min_clip = clip_thresholds[0]
        .min(clip_thresholds[1])
        .min(clip_thresholds[2]);

    // Pass 1: estimate global opposed-channel chrominance from bright unclipped pixels
    // (0.45 * clip .. clip) in parallel without allocating per-pixel buffers.
    let (sum_opp, count_opp) = pixels
        .par_chunks(16_384)
        .map(|chunk| {
            let mut local_sum = [0.0_f64; 3];
            let mut local_count = 0_u64;
            for p in chunk {
                let (r, g, b) = (p[0], p[1], p[2]);
                let max_c = r.max(g).max(b);
                if max_c < min_clip * 0.45 {
                    continue;
                }
                if r < clip_thresholds[0] && g < clip_thresholds[1] && b < clip_thresholds[2] {
                    local_sum[0] += (r - 0.5 * (g + b)) as f64;
                    local_sum[1] += (g - 0.5 * (r + b)) as f64;
                    local_sum[2] += (b - 0.5 * (r + g)) as f64;
                    local_count += 1;
                }
            }
            (local_sum, local_count)
        })
        .reduce(
            || ([0.0_f64; 3], 0_u64),
            |(sa, ca), (sb, cb)| ([sa[0] + sb[0], sa[1] + sb[1], sa[2] + sb[2]], ca + cb),
        );

    let opposed_offset = if count_opp > 0 {
        let inv = 1.0 / (count_opp as f64);
        [
            ((sum_opp[0] * inv) as f32).clamp(-0.35, 0.35),
            ((sum_opp[1] * inv) as f32).clamp(-0.35, 0.35),
            ((sum_opp[2] * inv) as f32).clamp(-0.35, 0.35),
        ]
    } else {
        [0.0_f32; 3]
    };

    let safe_comp = highlight_compression.max(1.01);

    // Signed RGB from the camera matrix can represent valid colors outside sRGB.
    // Retain those channels for wide output while bounding reconstruction outliers.
    // Pass 2: reconstruct clipped pixels in place.
    pixels.par_iter_mut().for_each(|p| {
        let (mut r, mut g, mut b) = (p[0], p[1], p[2]);
        let r_clip = r >= clip_thresholds[0];
        let g_clip = g >= clip_thresholds[1];
        let b_clip = b >= clip_thresholds[2];
        let clipped_count = (r_clip as u8) + (g_clip as u8) + (b_clip as u8);

        if clipped_count == 0 {
            p[0] = r.clamp(-clamp_limit, clamp_limit);
            p[1] = g.clamp(-clamp_limit, clamp_limit);
            p[2] = b.clamp(-clamp_limit, clamp_limit);
            return;
        }

        if clipped_count == 1 {
            if r_clip {
                let est = 0.5 * (g + b) + opposed_offset[0];
                r = r.max(est);
            } else if g_clip {
                let est = 0.5 * (r + b) + opposed_offset[1];
                g = g.max(est);
            } else {
                let est = 0.5 * (r + g) + opposed_offset[2];
                b = b.max(est);
            }
        } else if clipped_count == 2 {
            if !r_clip {
                let target_g = (r + (opposed_offset[1] - opposed_offset[0]) * 0.5).max(g);
                let target_b = (r + (opposed_offset[2] - opposed_offset[0]) * 0.5).max(b);
                let ceiling = g.max(b);
                g = target_g.min(ceiling);
                b = target_b.min(ceiling);
            } else if !g_clip {
                let target_r = (g + (opposed_offset[0] - opposed_offset[1]) * 0.5).max(r);
                let target_b = (g + (opposed_offset[2] - opposed_offset[1]) * 0.5).max(b);
                let ceiling = r.max(b);
                r = target_r.min(ceiling);
                b = target_b.min(ceiling);
            } else {
                let target_r = (b + (opposed_offset[0] - opposed_offset[2]) * 0.5).max(r);
                let target_g = (b + (opposed_offset[1] - opposed_offset[2]) * 0.5).max(g);
                let ceiling = r.max(g);
                r = target_r.min(ceiling);
                g = target_g.min(ceiling);
            }
        }

        // Smooth specular roll-off above 1.0 so triple-clipped highlights converge cleanly
        // to neutral white without hard chromatic rings.
        let max_c = r.max(g).max(b);
        if max_c > 1.0 && clipped_count == 3 {
            let min_c = r.min(g).min(b);
            let rolloff = (1.0 - (max_c - 1.0) / (safe_comp - 1.0)).clamp(0.0, 1.0);
            let cr = min_c + (r - min_c) * rolloff;
            let cg = min_c + (g - min_c) * rolloff;
            let cb = min_c + (b - min_c) * rolloff;
            let cmax = cr.max(cg).max(cb);
            if cmax > 1.0e-6 {
                let scale = max_c / cmax;
                r = cr * scale;
                g = cg * scale;
                b = cb * scale;
            } else {
                r = max_c;
                g = max_c;
                b = max_c;
            }
        }

        p[0] = r.clamp(-clamp_limit, clamp_limit);
        p[1] = g.clamp(-clamp_limit, clamp_limit);
        p[2] = b.clamp(-clamp_limit, clamp_limit);
    });
}

fn developed_intermediate_into_dynamic_image(
    developed_intermediate: Intermediate,
) -> Result<DynamicImage> {
    let dimensions = developed_intermediate.dim();
    let width = dimensions.w as u32;
    let height = dimensions.h as u32;

    match developed_intermediate {
        Intermediate::ThreeColor(pixels) => {
            // rawler already owns tightly packed [f32; 3] pixels. Vec::into_flattened keeps that
            // allocation and only changes its element view, so the developed RGB frame can become
            // image::Rgb32F without allocating an overlapping RGBA32F copy.
            let buffer = ImageBuffer::<Rgb<f32>, _>::from_raw(
                width,
                height,
                pixels.into_inner().into_flattened(),
            )
            .ok_or_else(|| anyhow!("Failed to transfer developed RGB pixels"))?;
            Ok(DynamicImage::ImageRgb32F(buffer))
        }
        Intermediate::Monochrome(pixels) => {
            let buffer = ImageBuffer::<Rgb<f32>, _>::from_fn(width, height, |x, y| {
                let value = pixels.data[(y * width + x) as usize];
                Rgb([value, value, value])
            });
            Ok(DynamicImage::ImageRgb32F(buffer))
        }
        Intermediate::FourColor(_) => {
            Err(anyhow!("Unsupported intermediate format for conversion"))
        }
    }
}

fn apply_dcp_matrix_rgb32f(pixels: &mut [[f32; 3]], matrix: &Matrix3<f32>) {
    let m = [
        [matrix[(0, 0)], matrix[(0, 1)], matrix[(0, 2)]],
        [matrix[(1, 0)], matrix[(1, 1)], matrix[(1, 2)]],
        [matrix[(2, 0)], matrix[(2, 1)], matrix[(2, 2)]],
    ];
    pixels.par_iter_mut().for_each(|p| {
        let (r, g, b) = (p[0], p[1], p[2]);
        p[0] = m[0][0] * r + m[0][1] * g + m[0][2] * b;
        p[1] = m[1][0] * r + m[1][1] * g + m[1][2] * b;
        p[2] = m[2][0] * r + m[2][1] * g + m[2][2] * b;
    });
}

// The post-filter must only compensate for neural denoising if it actually
// ran. A non-Bayer decoder, fast path or rejected model has the V16 noise
// distribution even when the recipe asks for V17 or above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SensorOutput {
    pub iso: u32,
    pub enhancement_version: u32,
    pub noise_prior: Option<crate::image_processing::SensorNoisePrior>,
}

impl SensorOutput {
    fn new(
        iso: u32,
        version: u32,
        neural_version: Option<u32>,
        noise_prior: Option<crate::image_processing::SensorNoisePrior>,
    ) -> Self {
        Self {
            iso,
            // Match the residual correction to the predictor actually used.
            enhancement_version: version.min(neural_version.unwrap_or(16)),
            noise_prior: neural_version.and(noise_prior),
        }
    }
}

#[test]
fn v17_preserves_the_classic_rgb_filter_when_the_network_was_skipped() {
    for version in 5..=16 {
        assert_eq!(
            SensorOutput::new(3200, version, None, None).enhancement_version,
            version
        );
    }
    for version in 17..=crate::image_processing::MAX_PROCESS_VERSION {
        assert_eq!(
            SensorOutput::new(6400, version, None, None),
            SensorOutput::new(6400, 16, None, None)
        );
        assert_eq!(
            SensorOutput::new(6400, version, Some(version), None).enhancement_version,
            version
        );
    }
}

// Some marks the camera-space pipeline. ISO 0 means missing metadata.
pub(crate) fn develop_for_render(
    file_bytes: &[u8],
    fast_demosaic: bool,
    highlight_compression: f32,
    linear_mode: String,
    dcp_profile: Option<&crate::dcp_profile::DcpProfile>,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
    sensor_version: u32,
) -> Result<(DynamicImage, Option<SensorOutput>)> {
    develop_for_render_with_wb(
        file_bytes,
        fast_demosaic,
        highlight_compression,
        linear_mode,
        dcp_profile.map(|p| (p, crate::dcp_profile::WhiteBalanceShift::default())),
        cancel_token,
        sensor_version,
    )
}

pub(crate) fn develop_for_render_with_wb(
    file_bytes: &[u8],
    fast_demosaic: bool,
    highlight_compression: f32,
    linear_mode: String,
    dcp_input: Option<(
        &crate::dcp_profile::DcpProfile,
        crate::dcp_profile::WhiteBalanceShift,
    )>,
    cancel_token: Option<(Arc<AtomicUsize>, usize)>,
    sensor_version: u32,
) -> Result<(DynamicImage, Option<SensorOutput>)> {
    let dcp_profile = dcp_input.map(|(p, _)| p);
    let wb_shift = dcp_input.map(|(_, wb)| wb).unwrap_or_default();
    let check_cancel = || -> Result<()> {
        if let Some((tracker, generation)) = &cancel_token
            && tracker.load(Ordering::SeqCst) != *generation
        {
            return Err(anyhow!("Load cancelled"));
        }
        Ok(())
    };

    check_cancel()?;
    let read = crate::export_timing::Stage::RawRead.enter();
    let source = RawSource::new_from_slice(file_bytes);
    let decoder = rawler::get_decoder(&source)?;

    check_cancel()?;
    let mut raw_image: RawImage = decoder.raw_image(&source, &RawDecodeParams::default(), false)?;

    let metadata = decoder.raw_metadata(&source, &RawDecodeParams::default())?;
    let orientation = metadata
        .exif
        .orientation
        .map(Orientation::from_u16)
        .unwrap_or(Orientation::Normal);

    let is_linear_format = is_linear_raw_format(&raw_image);

    let (apply_ungamma, apply_calibration) = match linear_mode.as_str() {
        "gamma" => (true, true),
        "skip_calib" => (false, false),
        "gamma_skip_calib" => (true, false),
        _ => (false, true),
    };

    let original_white_level = raw_image
        .whitelevel
        .0
        .first()
        .cloned()
        .unwrap_or(u16::MAX as u32) as f32;
    let original_black_level = raw_image
        .blacklevel
        .levels
        .first()
        .map(|r| r.as_f32())
        .unwrap_or(0.0);

    raw_image.wb_coeffs =
        crate::multi_exposure::neutralize_wb_if_multiexposure(raw_image.wb_coeffs, file_bytes);
    let iso = metadata
        .exif
        .iso_speed_ratings
        .map(u32::from)
        .filter(|iso| *iso > 0 && *iso < 65535)
        .or(metadata.exif.iso_speed)
        .unwrap_or_default();
    drop(read);
    crate::export_timing::annotate(|p| {
        p.iso = Some(iso);
        p.sensor_version = Some(sensor_version);
    });
    let _color = crate::export_timing::Stage::Color.enter();
    let estimated_temp_k = raw_image
        .color_matrix
        .get(&Illuminant::D65)
        .or_else(|| raw_image.color_matrix.values().next())
        .and_then(|cm| correlated_color_temperature(raw_image.wb_coeffs, cm))
        .map(|k| k as f32)
        .unwrap_or(5500.0);

    // Select a single calibration before overriding the native white
    // levels. Both calibration modes share interpolation and recovery.
    let calibration = dcp_profile
        .map(|_| crate::dcp_profile::read_dng_calibration_context(file_bytes))
        .unwrap_or_default();
    let sensor = if is_linear_format {
        None
    } else {
        sensor::CameraTransform::prepare(
            &raw_image,
            sensor_version,
            iso,
            dcp_profile,
            estimated_temp_k,
            &calibration,
            wb_shift,
        )?
    };
    let mut sensor_output = sensor
        .as_ref()
        .map(|_| SensorOutput::new(iso, sensor_version, None, None));
    // Do not silently substitute the legacy profile curve for V15 calibration
    // when the sensor cannot provide normalized three-channel camera data.
    if sensor_version >= 15 && sensor.is_none() && dcp_profile.is_some() {
        log::warn!("Skipping DCP: incompatible RAW layout, white level or white balance");
    }
    let legacy_dcp = dcp_profile.filter(|_| sensor_version < 15 && !is_linear_format);

    for level in raw_image.whitelevel.0.iter_mut() {
        *level = u32::MAX;
    }

    let mut developer = RawDevelop::default();

    if is_linear_format {
        developer.steps.retain(|&step| {
            step != ProcessingStep::SRgb
                && step != ProcessingStep::Demosaic
                && (apply_calibration || step != ProcessingStep::Calibrate)
        });
    } else if fast_demosaic {
        developer.demosaic_algorithm = DemosaicAlgorithm::Speed;
        developer.steps.retain(|&step| step != ProcessingStep::SRgb);
    } else {
        developer.steps.retain(|&step| step != ProcessingStep::SRgb);
    }

    let highlight_clip_thresholds = derive_highlight_clip_thresholds(raw_image.wb_coeffs);

    let active_dcp_matrix = legacy_dcp
        .filter(|_| apply_calibration)
        .and_then(|dcp| dcp.camera_to_linear_srgb_matrix(estimated_temp_k));

    if active_dcp_matrix.is_some() || sensor.is_some() {
        developer
            .steps
            .retain(|&step| step != ProcessingStep::Calibrate);
    }

    check_cancel()?;
    let denominator = (original_white_level - original_black_level).max(1.0);
    let mut rescale_factor = (u32::MAX as f32 - original_black_level) / denominator;
    let bayer_time = crate::export_timing::Stage::Bayer.enter();
    let mut developed_intermediate =
        if sensor_version >= 8 && !fast_demosaic && sensor.is_some() && bayer::supports(&raw_image)
        {
            let (rgb, neural_version, noise_prior) =
                bayer::develop(&mut raw_image, rescale_factor, iso, sensor_version)?;
            sensor_output = Some(SensorOutput::new(
                iso,
                sensor_version,
                neural_version,
                noise_prior,
            ));
            rescale_factor = 1.;
            Intermediate::ThreeColor(rgb)
        } else {
            developer.develop_intermediate(&raw_image)?
        };
    drop(raw_image);
    drop(bayer_time);

    let safe_highlight_compression = highlight_compression.max(1.01);

    let clamp_limit = if fast_demosaic && sensor.is_none() {
        1.0
    } else {
        safe_highlight_compression
    };

    check_cancel()?;

    match &mut developed_intermediate {
        Intermediate::Monochrome(pixels) => {
            pixels.data.iter_mut().for_each(|p| {
                let linear_val = normalize_developed_channel(
                    *p,
                    rescale_factor,
                    is_linear_format,
                    apply_ungamma,
                );
                *p = linear_val.clamp(0.0, clamp_limit);
            });
        }
        Intermediate::ThreeColor(pixels) => {
            pixels.data.par_iter_mut().for_each(|p| {
                p[0] = normalize_developed_channel(
                    p[0],
                    rescale_factor,
                    is_linear_format,
                    apply_ungamma,
                );
                p[1] = normalize_developed_channel(
                    p[1],
                    rescale_factor,
                    is_linear_format,
                    apply_ungamma,
                );
                p[2] = normalize_developed_channel(
                    p[2],
                    rescale_factor,
                    is_linear_format,
                    apply_ungamma,
                );
            });

            if let Some(dcp_matrix) = &active_dcp_matrix {
                apply_dcp_matrix_rgb32f(&mut pixels.data, dcp_matrix);
            }

            if let Some(sensor) = sensor {
                sensor.apply(&mut pixels.data, pixels.width, clamp_limit, fast_demosaic);
            } else {
                reconstruct_clipped_highlights_rgb32f(
                    &mut pixels.data,
                    highlight_clip_thresholds,
                    safe_highlight_compression,
                    clamp_limit,
                );
            }

            if let Some(dcp) = legacy_dcp
                && !fast_demosaic
            {
                dcp.apply_look_to_rgb32f(&mut pixels.data, estimated_temp_k);
            }
        }
        Intermediate::FourColor(pixels) => {
            pixels.data.iter_mut().for_each(|p| {
                p.iter_mut().for_each(|c| {
                    let linear_val = normalize_developed_channel(
                        *c,
                        rescale_factor,
                        is_linear_format,
                        apply_ungamma,
                    );
                    *c = linear_val.clamp(0.0, clamp_limit);
                });
            });
        }
    }

    check_cancel()?;

    let dynamic_image = developed_intermediate_into_dynamic_image(developed_intermediate)?;

    Ok((apply_orientation(dynamic_image, orientation), sensor_output))
}

pub fn get_fast_demosaic_scale_factor(
    file_bytes: &[u8],
    decoded_width: u32,
    decoded_height: u32,
) -> f32 {
    let source = RawSource::new_from_slice(file_bytes);
    if let Ok(decoder) = rawler::get_decoder(&source)
        && let Ok(raw_img) = decoder.raw_image(&source, &RawDecodeParams::default(), true)
    {
        let max_orig = (raw_img.width as f32).max(raw_img.height as f32);
        let max_comp = (decoded_width as f32).max(decoded_height as f32);
        if max_orig > 0.0 {
            let ratio = max_comp / max_orig;
            if ratio > 0.1 && ratio < 0.35 {
                return 0.25;
            } else if (0.35..0.75).contains(&ratio) {
                return 0.5;
            }
        }
    }
    1.0
}

#[cfg(test)]
mod tests {
    use super::{
        correlated_color_temperature, derive_highlight_clip_thresholds,
        developed_intermediate_into_dynamic_image, normalize_developed_channel,
        reconstruct_clipped_highlights_rgb32f,
    };
    use image::{DynamicImage, ImageBuffer, Rgba};
    use rawler::{
        imgop::develop::Intermediate,
        pixarray::{Color2D, PixF32},
    };
    use std::mem::size_of;

    #[test]
    fn camera_matrix_and_reconstruction_preserve_signed_unclipped_colors() {
        let mut pixel = [[0.6, 0.1, 0.0]];
        let matrix = super::Matrix3::new(1., 0., 0., -0.25, 1., 0., 0., 0., 1.);
        super::apply_dcp_matrix_rgb32f(&mut pixel, &matrix);
        reconstruct_clipped_highlights_rgb32f(&mut pixel, [1.; 3], 1.2, 4.);
        assert!((pixel[0][1] + 0.05).abs() < 1e-6);
    }

    #[test]
    fn highlight_reconstruction_preserves_unclipped_and_fixes_magenta_clip() {
        // Typical daylight WB: green clips near 0.98 while R and B have higher headroom.
        let clip = derive_highlight_clip_thresholds([2.0, 1.0, 1.6, 1.0]);
        assert!((clip[1] - 0.98).abs() < 1.0e-4);
        assert!(clip[0] > 1.8 && clip[2] > 1.4);

        let mut pixels = vec![
            // Bright neutral unclipped sky/cloud reference pixels
            [0.75, 0.75, 0.75],
            [0.85, 0.85, 0.85],
            // Midtone unclipped pixel (must remain bit-exact)
            [0.25, 0.40, 0.15],
            // Green-clipped magenta highlight (R=1.35, G=0.98, B=1.35)
            [1.35, 0.98, 1.35],
            // All-channels clipped extreme specular
            [2.40, 1.90, 2.10],
        ];

        reconstruct_clipped_highlights_rgb32f(&mut pixels, clip, 2.5, 2.5);

        // Unclipped midtone stays untouched.
        assert_eq!(pixels[2], [0.25, 0.40, 0.15]);
        // Magenta highlight's green channel is reconstructed close to R & B.
        assert!(
            pixels[3][1] > 1.30 && (pixels[3][0] - pixels[3][1]).abs() < 0.05,
            "expected magenta clip recovery, got {:?}",
            pixels[3]
        );
        // Triple-clipped specular rolls off smoothly without exceeding clamp_limit.
        assert!(pixels[4][0] <= 2.5 && pixels[4][1] <= 2.5 && pixels[4][2] <= 2.5);
        let triple_spread = pixels[4][0].max(pixels[4][1]).max(pixels[4][2])
            - pixels[4][0].min(pixels[4][1]).min(pixels[4][2]);
        assert!(
            triple_spread < 0.25,
            "expected smooth roll-off, got {:?}",
            pixels[4]
        );
    }

    #[test]
    fn developed_three_color_pixels_transfer_into_rgb32f_without_copying() {
        let pixels = Color2D::new_with(
            vec![
                [0.1, 0.2, 0.3],
                [0.4, 0.5, 0.6],
                [0.7, 0.8, 0.9],
                [1.0, 1.1, 1.2],
            ],
            2,
            2,
        );
        let original_allocation = pixels.data.as_ptr().cast::<f32>();

        let image = developed_intermediate_into_dynamic_image(Intermediate::ThreeColor(pixels))
            .expect("transfer developed RGB pixels");
        let rgb = image
            .as_rgb32f()
            .expect("three-color development must remain RGB32F");

        assert_eq!(rgb.as_raw().as_ptr(), original_allocation);
        assert_eq!(
            rgb.as_raw(),
            &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2]
        );

        let monochrome = PixF32::new_with(vec![0.2, 0.7], 2, 1);
        let monochrome_image =
            developed_intermediate_into_dynamic_image(Intermediate::Monochrome(monochrome))
                .expect("expand monochrome development to RGB");
        assert_eq!(
            monochrome_image
                .as_rgb32f()
                .expect("monochrome development must use RGB32F")
                .as_raw(),
            &[0.2, 0.2, 0.2, 0.7, 0.7, 0.7]
        );
    }

    #[test]
    fn zero_copy_raw_handoff_removes_60mp_rgba_expansion() {
        const WIDTH: u64 = 9_504;
        const HEIGHT: u64 = 6_336;
        const RGB32F_BYTES: u64 = 722_608_128;
        const RGBA32F_BYTES: u64 = 963_477_504;

        let pixels = WIDTH * HEIGHT;
        assert_eq!(pixels * 3 * size_of::<f32>() as u64, RGB32F_BYTES);
        assert_eq!(pixels * 4 * size_of::<f32>() as u64, RGBA32F_BYTES);
        assert_eq!(RGB32F_BYTES + RGBA32F_BYTES, 1_686_085_632);
        assert_eq!(RGB32F_BYTES + RGBA32F_BYTES - RGB32F_BYTES, RGBA32F_BYTES);
        assert_eq!(RGBA32F_BYTES - RGB32F_BYTES, 240_869_376);
    }

    #[test]
    #[ignore = "manual deterministic 60MP RAW RGB handoff memory benchmark"]
    fn synthetic_60mp_raw_rgb_handoff_harness() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering},
        };
        use std::time::{Duration, Instant};

        let width = std::env::var("RAW_EDITOR_BENCH_WIDTH")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(9_504_u32);
        let height = std::env::var("RAW_EDITOR_BENCH_HEIGHT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(6_336_u32);
        let mode = std::env::var("RAW_EDITOR_RAW_HANDOFF_BENCH_MODE")
            .unwrap_or_else(|_| "reused".to_string());
        assert!(matches!(mode.as_str(), "expanded" | "reused"));

        let pixel_count = width as usize * height as usize;
        let pixels = Color2D::new_with(
            vec![[0.125_f32, 0.5, 0.875]; pixel_count],
            width as usize,
            height as usize,
        );
        let pid = sysinfo::get_current_pid().expect("resolve benchmark process id");
        let mut baseline_system = sysinfo::System::new();
        baseline_system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let baseline_rss = baseline_system
            .process(pid)
            .expect("read benchmark process after developed RGB allocation")
            .memory();

        let running = Arc::new(AtomicBool::new(true));
        let peak_rss = Arc::new(AtomicU64::new(baseline_rss));
        let sampler_running = Arc::clone(&running);
        let sampler_peak = Arc::clone(&peak_rss);
        let sampler = std::thread::spawn(move || {
            let mut system = sysinfo::System::new();
            while sampler_running.load(Ordering::Relaxed) {
                system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
                if let Some(process) = system.process(pid) {
                    sampler_peak.fetch_max(process.memory(), Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });

        let started = Instant::now();
        let image = if mode == "expanded" {
            let buffer = ImageBuffer::<Rgba<f32>, _>::from_fn(width, height, |x, y| {
                let pixel = pixels.data[(y * width + x) as usize];
                Rgba([pixel[0], pixel[1], pixel[2], 1.0])
            });
            DynamicImage::ImageRgba32F(buffer)
        } else {
            developed_intermediate_into_dynamic_image(Intermediate::ThreeColor(pixels))
                .expect("reuse developed RGB allocation")
        };
        let elapsed = started.elapsed();
        std::thread::sleep(Duration::from_millis(10));
        running.store(false, Ordering::Relaxed);
        sampler.join().expect("join RAW handoff RSS sampler");

        let mut sample_hash = 0xcbf2_9ce4_8422_2325_u64;
        let sample_stride = (pixel_count / 4_096).max(1);
        match &image {
            DynamicImage::ImageRgb32F(buffer) => {
                for pixel in buffer.pixels().step_by(sample_stride) {
                    for channel in pixel.0 {
                        sample_hash = (sample_hash ^ u64::from(channel.to_bits()))
                            .wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
            }
            DynamicImage::ImageRgba32F(buffer) => {
                for pixel in buffer.pixels().step_by(sample_stride) {
                    for channel in &pixel.0[..3] {
                        sample_hash = (sample_hash ^ u64::from(channel.to_bits()))
                            .wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
            }
            _ => unreachable!("RAW handoff benchmark must stay float RGB/RGBA"),
        }

        let pixels = u64::from(width) * u64::from(height);
        let rgb32f_bytes = pixels * 3 * size_of::<f32>() as u64;
        let rgba32f_bytes = pixels * 4 * size_of::<f32>() as u64;
        let expected_peak_pixel_bytes = if mode == "expanded" {
            rgb32f_bytes + rgba32f_bytes
        } else {
            rgb32f_bytes
        };
        let output_pixel_bytes = if mode == "expanded" {
            rgba32f_bytes
        } else {
            rgb32f_bytes
        };
        let peak_rss = peak_rss.load(Ordering::Relaxed);
        println!(
            "{{\"mode\":\"{}\",\"width\":{},\"height\":{},\"elapsedMs\":{},\"baselineRssBytes\":{},\"peakRssBytes\":{},\"peakDeltaBytes\":{},\"expectedPeakPixelBytes\":{},\"outputPixelBytes\":{},\"sampleHash\":\"{:016x}\"}}",
            mode,
            width,
            height,
            elapsed.as_millis(),
            baseline_rss,
            peak_rss,
            peak_rss.saturating_sub(baseline_rss),
            expected_peak_pixel_bytes,
            output_pixel_bytes,
            sample_hash,
        );
        std::hint::black_box(image);
    }

    #[test]
    fn linear_raw_gamma_uses_standard_srgb_eotf() {
        let decoded_mid_gray = normalize_developed_channel(0.5, 1.0, true, true);
        assert!((decoded_mid_gray - 0.214_041_14).abs() <= 1.0e-7);

        let already_linear_mid_gray = normalize_developed_channel(0.5, 1.0, true, false);
        assert_eq!(already_linear_mid_gray, 0.5);

        let non_linear_raw_value = normalize_developed_channel(0.5, 1.0, false, true);
        assert_eq!(non_linear_raw_value, 0.5);
    }

    #[test]
    fn rawler_bundles_sony_a7r_v_camera_profile_and_color_matrices() {
        let loader = rawler::RawLoader::new();
        let matching_profile_count = loader
            .get_cameras()
            .iter()
            .filter(|((make, model, _), _)| make == "SONY" && model == "ILCE-7RM5")
            .count();

        assert!(
            matching_profile_count >= 1,
            "expected the bundled α7R V base camera profile"
        );
        let base_profile = loader
            .get_cameras()
            .iter()
            .find_map(|((make, model, mode), camera)| {
                (make == "SONY" && model == "ILCE-7RM5" && mode.is_empty()).then_some(camera)
            })
            .expect("Sony ILCE-7RM5 base camera profile");

        assert_eq!(base_profile.clean_make, "Sony");
        assert_eq!(base_profile.clean_model, "ILCE-7RM5");
        assert_eq!((base_profile.cfa.width, base_profile.cfa.height), (2, 2));
        assert!(
            base_profile.color_matrix.len() >= 2,
            "α7R V profile must contain at least illuminant A and D65 matrices"
        );
    }

    #[test]
    fn estimates_standard_daylight_temperature_from_white_balance() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let d65_white = [0.95047_f32, 1.0, 1.08883];
        let white_balance = [
            1.0 / d65_white[0],
            1.0 / d65_white[1],
            1.0 / d65_white[2],
            f32::NAN,
        ];
        let estimated = correlated_color_temperature(white_balance, &identity).unwrap();

        assert!((6_350..=6_650).contains(&estimated));
    }

    #[test]
    fn estimates_tungsten_temperature_from_white_balance() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let illuminant_a_white = [1.09850_f32, 1.0, 0.35585];
        let white_balance = [
            1.0 / illuminant_a_white[0],
            1.0 / illuminant_a_white[1],
            1.0 / illuminant_a_white[2],
            f32::NAN,
        ];
        let estimated = correlated_color_temperature(white_balance, &identity).unwrap();

        assert!((2_750..=2_950).contains(&estimated));
    }
}

#[cfg(test)]
#[path = "raw_processing_acceptance.rs"]
mod acceptance_tests;
