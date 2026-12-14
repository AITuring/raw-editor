//! Process version 5: reconstruct in the demosaiced camera space, before
//! white balance and the matrix can turn one saturated channel into three.
use super::*;
use rawler::imgop::{
    matrix::{multiply, multiply_row1, normalize, pseudo_inverse},
    xyz::SRGB_TO_XYZ_D65,
};

pub(super) struct SensorTransform {
    wb: [f32; 3],
    to_rgb: [[f32; 3]; 3],
    gain: f32,
    hue: Option<HueMap>,
    version: u32,
    warm_gain: f32,
    warm_scale: f32,
    warm_red: f32,
}

mod highlights;
mod profiles;
pub(super) use profiles::noise_slope;
use profiles::{HueMap, Residual, camera_profile, chart_residual};

#[inline]
fn map_hue(rgb: [f32; 3], coeff: &HueMap) -> [f32; 3] {
    let [r, g, b] = rgb;
    let peak = r.max(g).max(b);
    let floor = r.min(g).min(b);
    // Fade out at the noise floor, at the gamut boundary and near the
    // highlight shoulder. Never extrapolate into signed or clipped colors.
    if floor <= 0. || peak >= 0.8 || peak <= 0.001 {
        return rgb;
    }
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let gain = 0.75
        * ((peak - 0.001) / 0.009).min(1.)
        * ((0.8 - peak) / 0.4).min(1.)
        * ((floor / peak - 0.04) / 0.20).clamp(0., 1.);
    let u = r - g;
    let v = b - g;
    let [dr, db] = coeff
        .map(|[a, b, c, d, e]| gain * (a * u + b * v + (c * u * u + d * u * v + e * v * v) / y));
    let dg = -(0.2126 * dr + 0.0722 * db) / 0.7152;
    // A common bound prevents pulling any positive channel below zero.
    let scale = (0.8 * floor / (-dr.min(dg).min(db)).max(1e-8)).min(1.);
    [r + scale * dr, g + scale * dg, b + scale * db]
}

fn profile_matrix(residual: Residual) -> [[f32; 3]; 3] {
    // Temper estimates from a limited number of scenes or chart captures.
    let mut m = residual.map(|[r, b]| [0.65 * r, -0.65 * (r + b), 0.65 * b]);
    for (i, row) in m.iter_mut().enumerate() {
        row[i] += 1.;
    }
    m
}

/// A custom profile replaces the built-in color transform, never the
/// sensor-domain processing or the post-demosaic noise model.
pub(super) enum CameraTransform<'a> {
    BuiltIn(SensorTransform),
    Profile {
        version: u32,
        wb: [f32; 3],
        transform: crate::dcp_profile::DcpTransform<'a>,
    },
}

impl<'a> CameraTransform<'a> {
    pub(super) fn prepare(
        raw: &RawImage,
        version: u32,
        iso: u32,
        profile: Option<&'a crate::dcp_profile::DcpProfile>,
        fallback_kelvin: f32,
        calibration: &crate::dcp_profile::CameraCalibrationContext,
        wb_shift: crate::dcp_profile::WhiteBalanceShift,
    ) -> Result<Option<Self>> {
        if version < 5
            || (version < 15 && profile.is_some())
            || !matches!(&raw.photometric, RawPhotometricInterpretation::Cfa(c) if c.cfa.is_rgb())
            || raw.whitelevel.0.windows(2).any(|pair| pair[0] != pair[1])
        {
            return Ok(None);
        }
        let wb = [raw.wb_coeffs[0], raw.wb_coeffs[1], raw.wb_coeffs[2]];
        if !wb.iter().all(|g| g.is_finite() && *g > 0.0) {
            return Ok(None);
        }
        if let Some(profile) = profile {
            let wb = wb.map(|v| v / wb[1]);
            let (transform, effective_wb) = profile
                .prepare_v15_calibrated(wb, fallback_kelvin, calibration, wb_shift)
                .ok_or_else(|| anyhow!("DCP has no usable RGB calibration matrix"))?;
            return Ok(Some(Self::Profile {
                version,
                wb: effective_wb,
                transform,
            }));
        }
        Ok(SensorTransform::new(raw, version, iso, wb).map(Self::BuiltIn))
    }

    pub(super) fn apply(&self, pixels: &mut [[f32; 3]], width: usize, limit: f32, fast: bool) {
        match self {
            Self::BuiltIn(sensor) => sensor.apply(pixels, width, limit, fast),
            Self::Profile {
                version,
                wb,
                transform,
            } => {
                calibrate(pixels, width, *wb, *version, fast, |balanced| {
                    transform
                        .calibrate(balanced)
                        .map(|v| v.clamp(-limit, limit))
                });
            }
        }
    }
}

fn calibrate(
    pixels: &mut [[f32; 3]],
    width: usize,
    wb: [f32; 3],
    version: u32,
    fast: bool,
    map: impl Fn([f32; 3]) -> [f32; 3] + Sync,
) {
    if version >= 16 && !fast {
        highlights::apply(pixels, width, wb, map);
    } else {
        pixels.par_iter_mut().for_each(|p| {
            *p = map(reconstruct(*p, wb, version));
        });
    }
}

#[inline]
fn reconstruct(pixel: [f32; 3], wb: [f32; 3], version: u32) -> [f32; 3] {
    let balanced = recover(pixel, wb);
    if version >= 9 {
        roll_specular(pixel, balanced, wb[1])
    } else if version >= 8 {
        protect_specular(pixel, balanced, wb[1])
    } else {
        balanced
    }
}

impl SensorTransform {
    fn new(raw: &RawImage, version: u32, iso: u32, wb: [f32; 3]) -> Option<Self> {
        let matrix = raw
            .color_matrix
            .get(&Illuminant::D65)
            .or_else(|| raw.color_matrix.values().next())?;
        if matrix.len() != 9 {
            return None;
        }
        // Use rawler's own matrix primitives, postponing conversion until
        // after reconstruction. Do not apply rawler's display-range clamp.
        let xyz_to_camera: [[f32; 3]; 3] =
            std::array::from_fn(|i| std::array::from_fn(|j| matrix[i * 3 + j]));
        let to_rgb = pseudo_inverse(normalize(multiply(&xyz_to_camera, &SRGB_TO_XYZ_D65)));
        if !to_rgb
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() < 32.0)
        {
            return None;
        }
        let (ev, mut residual, hue) = camera_profile(&raw.make, &raw.model, version);
        if version >= 10
            && let Some(chart) = chart_residual(&raw.make, &raw.model, wb)
        {
            residual = chart;
        }
        let to_rgb = if version >= 6 && residual != [[0.; 2]; 3] {
            multiply(&profile_matrix(residual), &to_rgb)
        } else {
            to_rgb
        };
        Some(Self {
            wb,
            to_rgb,
            gain: ev.exp2(),
            hue: if version >= 7 { hue } else { None },
            version,
            warm_red: warm_red_gain(&raw.make, &raw.model, wb, version, iso),
            warm_scale: if version >= 10 {
                warm_exposure(&raw.make, &raw.model, wb).exp2()
            } else {
                1.
            },
            warm_gain: if version >= 9 {
                z6_warm_gain(&raw.make, &raw.model, wb)
            } else {
                0.
            },
        })
    }

    fn apply(&self, pixels: &mut [[f32; 3]], width: usize, limit: f32, fast: bool) {
        let mut warm_red = self.warm_red;
        if self.version >= 14 && warm_red > 0. {
            // Estimate the fraction of diffuse, nearly neutral surfaces before
            // applying the residual. The fixed sequence avoids thread-dependent sums.
            let samples = pixels.iter().step_by(pixels.len().div_ceil(16384).max(1));
            let confidence = scene_support(samples.map(|p| {
                let balanced = std::array::from_fn(|c| p[c] * self.wb[c]);
                multiply_row1(&self.to_rgb, &balanced).map(|v| v * self.gain)
            }));
            // Keep the full correction once the V13 white balance ramp saturates.
            let warm = smooth_unit((self.wb[2] / self.wb[0] - 1.60) / 0.05);
            warm_red *= confidence.max(warm);
        }
        calibrate(pixels, width, self.wb, self.version, fast, |balanced| {
            let rgb = multiply_row1(&self.to_rgb, &balanced).map(|v| v * self.gain);
            let mapped = match &self.hue {
                Some(coeff) => map_hue(rgb, coeff),
                None => rgb,
            };
            let mapped = if self.warm_gain > 0. {
                warm_shadows(mapped, self.warm_gain)
            } else {
                mapped
            };
            let result = if self.warm_scale < 1. {
                scale_warm_tones(mapped, self.warm_scale)
            } else {
                mapped
            };
            let result = correct_warm_red(result, warm_red);
            result.map(|v| v.clamp(-limit, limit))
        });
    }
}

#[inline]
fn smooth_unit(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// V9's Z6 warm midtones ran bright against the paired Adobe renders.
// The blue/red WB gain ratio is a proxy for warm illumination.
// Keep this independent of the Sony chart and the Z6 shadow chroma gain.
fn warm_exposure(make: &str, model: &str, wb: [f32; 3]) -> f32 {
    if let Some(warm) = profiles::warm(make, model) {
        warm.exposure_ev * smooth_unit((wb[2] / wb[0] - 1.35) / 0.40)
    } else {
        0.
    }
}

// Apply after the shadow map so its luminance thresholds stay put. Keep
// part of the color difference as the tones darken, without tinting grey
// or pulling a positive channel through zero. Leave speculars alone.
#[inline]
fn scale_warm_tones(rgb: [f32; 3], scale: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    let peak = r.max(g).max(b);
    if !(0.0005..0.65).contains(&peak) {
        return rgb;
    }
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let amount =
        (1. - scale) * smooth_unit((peak - 0.0005) / 0.005) * smooth_unit((0.65 - peak) / 0.4);
    // The shadow toe attenuates color more than the midtone curve.
    // Fade the compensation out before reaching brighter paper tones.
    let retain =
        0.65 * smooth_unit((0.075 - y) / 0.055) * smooth_unit(r.min(g).min(b) / (0.3 * peak));
    rgb.map(|v| v - amount * (v - retain * (v - y)))
}

// Under intermediate white balances, avoid increasing red on bronze
// reflections without diffuse neutral evidence. Red-dominated frames
// are a separate case: keep the measured V13 red response across the
// entire subject, including its less saturated parts.
fn scene_support(samples: impl Iterator<Item = [f32; 3]>) -> f32 {
    let mut neutral = 0.;
    let mut light = 0.;
    let mut red = 0.;
    let mut count = 0;
    for [r, g, b] in samples {
        let peak = r.max(g).max(b);
        // A light subject against a dark background may provide few gray
        // samples. Require all channels to be bright and exclude speculars.
        let floor = r.min(g).min(b);
        light += smooth_unit((floor - 0.15) / 0.10) * smooth_unit((0.90 - peak) / 0.20);
        if (0.04..0.60).contains(&peak) {
            neutral += smooth_unit((floor / peak - 0.60) / 0.25);
            red += smooth_unit(((r - g.max(b)) / peak - 0.45) / 0.25);
        }
        count += 1;
    }
    let n = count.max(1) as f32;
    smooth_unit(neutral / (0.20 * n))
        .max(smooth_unit((light / n - 0.01) / 0.03))
        .max(smooth_unit((red / n - 0.10) / 0.30))
}

// Fit the original Z 6 warm-light residual on the training split only.
// Keep low-ISO renders and less red subjects on the existing profile.
fn warm_red_gain(make: &str, model: &str, wb: [f32; 3], version: u32, iso: u32) -> f32 {
    if version < 13 || iso <= 1600 {
        return 0.;
    }
    let Some(warm) = profiles::warm(make, model) else {
        return 0.;
    };
    warm.high_iso_red
        * smooth_unit((wb[2] / wb[0] - 1.35) / 0.30)
        * smooth_unit((iso as f32 - 1600.) / 400.)
}

#[inline]
fn correct_warm_red(rgb: [f32; 3], gain: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    if gain == 0. || r <= g || b <= 0. || g <= 0. {
        return rgb;
    }
    let peak = r.max(b);
    let weight = smooth_unit((peak - 0.001) / 0.009)
        * smooth_unit((0.8 - peak) / 0.4)
        * ((g.min(b) / peak - 0.04) / 0.2).clamp(0., 1.);
    let red = gain * weight * (r - g);
    [r + red, g - red * (0.2126 / 0.7152), b]
}

fn z6_warm_gain(make: &str, model: &str, wb: [f32; 3]) -> f32 {
    if let Some(warm) = profiles::warm(make, model) {
        warm.shadow_chroma * smooth_unit((wb[2] / wb[0] - 1.6) / 0.4)
    } else {
        0.
    }
}

#[inline]
fn warm_shadows(rgb: [f32; 3], gain: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    if b <= 0. || r <= g || g <= b {
        return rgb;
    }
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if !(0.001..0.067).contains(&y) {
        return rgb;
    }
    let weight = gain
        * smooth_unit((r - g) / (0.21 * y))
        * smooth_unit((g - b) / (0.22 * y))
        * smooth_unit((0.067 - y) / 0.05)
        * smooth_unit((y - 0.001) / 0.004)
        * smooth_unit((b / r - 0.09) / 0.17);
    rgb.map(|v| v + weight * (v - y))
}

// Gradually desaturate broad-spectrum reflections *before* the last
// reliable channels disappear. Use the weakest balanced channel to avoid
// whitening a bright primary. Keep V8's protection at the clipping limit.
#[inline]
fn roll_specular(sensor: [f32; 3], balanced: [f32; 3], green_gain: f32) -> [f32; 3] {
    let peak = sensor[0].max(sensor[1]).max(sensor[2]);
    if peak <= 0.22 {
        return balanced;
    }
    let weakest = balanced[0].min(balanced[1]).min(balanced[2]);
    let white = balanced[0].max(balanced[1]).max(balanced[2]);
    let protected = protect_specular(sensor, balanced, green_gain);
    if weakest <= 0.14 * green_gain {
        return protected;
    }
    let t = 3.15 * (weakest / green_gain - 0.14);
    let amount = t * t / (1. + t * t)
        * smooth_unit((peak - 0.22) / 0.26)
        * smooth_unit((weakest / white - 0.10) / 0.25);
    protected.map(|v| v + amount * (white - v))
}

// With two near-saturated sites the estimate from the remaining
// channel becomes unstable. Fade toward white before the last site
// clips, but keep saturated colors with a weak third channel intact.
#[inline]
fn protect_specular(sensor: [f32; 3], balanced: [f32; 3], green_gain: f32) -> [f32; 3] {
    let [r, g, b] = sensor;
    let second = r.min(g).max(r.max(g).min(b));
    if second <= 0.84 {
        return balanced;
    }
    let smooth = |v: f32| {
        let t = v.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    // Clipping is measured before WB, but evidence for white must use
    // balanced intensities. A tungsten-lit blue site may be far below
    // raw saturation even in a bright, nearly neutral reflection.
    let weakest = balanced[0].min(balanced[1]).min(balanced[2]) / green_gain;
    let neutral = smooth((second - 0.84) / 0.15) * smooth((weakest - 0.50) / 0.60);
    let white = balanced[0].max(balanced[1]).max(balanced[2]);
    balanced.map(|v| v + neutral * (white - v))
}

fn recovery_weight(v: f32) -> f32 {
    let t = ((v - 0.94) / 0.06).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn recover(sensor: [f32; 3], wb: [f32; 3]) -> [f32; 3] {
    let balanced = [sensor[0] * wb[0], sensor[1] * wb[1], sensor[2] * wb[2]];
    if sensor[0].max(sensor[1]).max(sensor[2]) <= 0.94 {
        return balanced;
    }
    let clipped = sensor.map(recovery_weight);
    let full = clipped[0].min(clipped[1]).min(clipped[2]);
    let white = balanced[0].max(balanced[1]).max(balanced[2]);
    if full >= 1.0 {
        return [white; 3];
    }
    // Partially saturated samples only provide lower bounds. Estimate the
    // missing signal from the trustworthy channels of this pixel. Never
    // borrow color from unrelated bright areas or lower a real primary.
    let w = clipped.map(|c| 1.0 - c);
    let reference = (balanced[0] * w[0] + balanced[1] * w[1] + balanced[2] * w[2])
        / (w[0] + w[1] + w[2]).max(1e-6);
    std::array::from_fn(|i| {
        let repaired = balanced[i] + clipped[i] * (reference - balanced[i]).max(0.0);
        repaired + full * (white - repaired)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_illuminant_is_bounded_neutral_and_specific_to_the_measured_body() {
        let day = 1552_f32 / 2468.;
        let warm = 2952_f32 / 1416.;
        let profile = |ratio| chart_residual("Sony", "ILCE-7M2", [1., 1., ratio]).unwrap();
        let d = profile(day);
        let a = profile(warm);
        let mid = profile((day * warm).sqrt());
        assert_ne!(a, d);
        assert_eq!(profile(day * 0.5), d);
        assert_eq!(profile(warm * 2.), a);
        assert_eq!(
            chart_residual("SONY", "ILCE-7M2", [2468., 1024., 1552.]),
            Some(d)
        );
        for i in 0..3 {
            for j in 0..2 {
                assert!((mid[i][j] - 0.5 * (a[i][j] + d[i][j])).abs() < 1e-6);
            }
        }
        for coeff in [d, mid, a] {
            let neutral = multiply_row1(&profile_matrix(coeff), &[0.18; 3]);
            assert!(neutral.iter().all(|x| (x - 0.18).abs() < 1e-6));
        }
        for (make, model) in [
            ("Sony", "ILCE-7M4"),
            ("Sony", "ILCE-7RM2"),
            ("Nikon", "Z6"),
            ("Other", "ILCE-7M2"),
        ] {
            assert!(chart_residual(make, model, [1.; 3]).is_none());
        }
        assert!(chart_residual("Sony", "ILCE-7M2", [0., 1., 1.]).is_none());
        assert!(chart_residual("Sony", "ILCE-7M2", [1., f32::NAN, 1.]).is_none());
    }

    #[test]
    fn v10_limits_warm_exposure_to_original_z6() {
        let ev = |ratio| warm_exposure("Nikon Corporation", "Nikon Z 6", [1., 1., ratio]);
        assert_eq!(ev(1.3), 0.);
        assert!((ev(1.55) + 0.055).abs() < 1e-6);
        assert_eq!(ev(2.5), -0.11);
        let gain = ev(2.5).exp2();
        assert_eq!(scale_warm_tones([1.; 3], gain), [1.; 3]);
        assert_eq!(scale_warm_tones([0.; 3], gain), [0.; 3]);
        let grey = scale_warm_tones([0.18; 3], gain);
        assert!((grey[0] - 0.18 * gain).abs() < 1e-6 && grey[0] == grey[1] && grey[0] == grey[2]);
        let paper = [0.14, 0.12, 0.10];
        for (v, original) in scale_warm_tones(paper, gain).into_iter().zip(paper) {
            assert!((v - original * gain).abs() < 1e-6);
        }
        let src = [0.03, 0.02, 0.01];
        let out = scale_warm_tones(src, gain);
        let y = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        assert!((y(out) - gain * y(src)).abs() < 1e-6);
        assert!(out[0] - out[2] > (src[0] - src[2]) * gain);
        for i in 0..100 {
            assert!(scale_warm_tones([0.2, 0.1, i as f32 / 500.], gain)[2] >= 0.);
        }
        for model in ["Z6II", "Z6III", "Z7II"] {
            assert_eq!(warm_exposure("Nikon", model, [1., 1., 3.]), 0.);
        }
    }

    #[test]
    fn model_offsets_are_exact_and_never_match_related_cameras() {
        let baseline_ev = |make: &str, model: &str| camera_profile(make, model, 8).0;
        assert_eq!(baseline_ev("NIKON CORPORATION", "NIKON Z 6"), 0.08);
        assert_eq!(baseline_ev("Nikon", "Z 7 II"), -0.07);
        assert_eq!(baseline_ev("Nikon", "NIKON Z 7_2"), -0.07);
        assert_eq!(baseline_ev("SONY", "ILCE-7M4"), 0.03);
        assert_eq!(baseline_ev("SONY", "ILCE-7RM5"), 0.0);
        assert_eq!(baseline_ev("NIKON CORPORATION", "NIKON Z 6_2"), 0.0);
        assert_eq!(baseline_ev("other", "ILCE-7M4"), 0.0);
    }

    #[test]
    fn model_color_preserves_neutrals_and_luminance() {
        let mut changes = Vec::new();
        for (make, model) in [
            ("Nikon", "Z6"),
            ("Nikon", "Z7II"),
            ("Sony", "ILCE-7M4"),
            ("Sony", "ILCE-7RM5"),
        ] {
            let m = profile_matrix(camera_profile(make, model, 8).1);
            for value in multiply_row1(&m, &[1.3; 3]) {
                assert!((value - 1.3).abs() < 1e-6);
            }
            let pixel = [0.7, 0.2, 0.1];
            let y = |p: [f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            let result = multiply_row1(&m, &pixel);
            assert!((y(pixel) - y(result)).abs() < 1e-5);
            assert_ne!(result, pixel);
            assert!(!changes.contains(&result));
            changes.push(result);
        }
        assert_eq!(camera_profile("Nikon", "Z6III", 8).1, [[0.; 2]; 3]);
    }

    #[test]
    fn v8_changes_only_the_original_z6_hue_map() {
        let before = camera_profile("Nikon", "Z6", 7);
        let after = camera_profile("NIKON CORPORATION", "NIKON Z 6", 8);
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert_ne!(before.2, after.2);
        for (make, model) in [
            ("Nikon", "Z6II"),
            ("Nikon", "Z6III"),
            ("Nikon", "Z7II"),
            ("Sony", "A7IV"),
            ("Sony", "A7RV"),
            ("Other", "Z6"),
        ] {
            assert_eq!(
                camera_profile(make, model, 7),
                camera_profile(make, model, 8)
            );
        }
    }

    #[test]
    fn hue_mapping_is_camera_specific_and_bounded() {
        let mut mapped = Vec::new();
        for (make, model) in [
            ("Sony", "A7IV"),
            ("Sony", "A7RV"),
            ("Nikon", "Z6"),
            ("Nikon", "Z7II"),
        ] {
            let coeff = camera_profile(make, model, 8).2.unwrap();
            for rgb in [
                [0.; 3],
                [0.25; 3],
                [1.5; 3],
                [-0.01, 0.2, 0.3],
                [0.9, 0.4, 0.1],
                [0.4, 0., 0.],
            ] {
                assert_eq!(map_hue(rgb, &coeff), rgb);
            }
            let y = |p: [f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            for rgb in [[0.22, 0.14, 0.12], [0.03, 0.55, 0.40], [0.09, 0.07, 0.64]] {
                let result = map_hue(rgb, &coeff);
                assert!(result.iter().all(|&v| v > 0. && v.is_finite()));
                assert!((y(result) - y(rgb)).abs() < 1e-6);
                assert_ne!(result, rgb);
                assert!(!mapped.contains(&result));
                mapped.push(result);
            }
        }
        assert!(camera_profile("Nikon", "Z6II", 8).2.is_none());
    }

    #[test]
    fn reconstruction_uses_sensor_saturation_before_white_balance() {
        let wb = [2., 1., 1.5];
        assert_eq!(recover([0.7, 0.6, 0.1], wb), [1.4, 0.6, 0.15]);
        let green = recover([0.75, 1., 0.8], wb);
        assert!((green[1] - 1.35).abs() < 1e-5);
        assert_eq!(green[0], 1.5);
        assert_eq!(green[2], 1.2);
        assert_eq!(recover([1., 0.1, 0.2], wb), [2., 0.1, 0.3]);
        assert_eq!(recover([0.9, 1., 1.], wb), [1.8; 3]);
        assert_eq!(recover([1.0595; 3], wb), [2.119; 3]);
    }

    #[test]
    fn multiple_saturated_sites_fade_without_tinting_neutral_or_primary_colors() {
        let wb = [2., 1., 1.5];
        for p in [
            [1., 0.3, 1.],
            [0.2, 1., 1.],
            [1., 1., 0.05],
            [0.52, 0.65, 0.7],
            [1., 0.5, 0.5],
        ] {
            assert_eq!(protect_specular(p, recover(p, wb), wb[1]), recover(p, wb));
        }
        for p in [[1., 1., 0.84], [0.85, 1., 1.]] {
            let out = protect_specular(p, recover(p, wb), wb[1]);
            assert_eq!(out, [out[0]; 3]);
        }
        // An unsaturated green at 88% of white still encodes real
        // chroma. The falloff must soften the tint without erasing it.
        let partial = [1., 0.88, 1.];
        let out = protect_specular(partial, recover(partial, wb), wb[1]);
        assert_eq!(out[0], 2.);
        assert!(out[1] > 0.88 && out[1] < out[2] && out[2] < out[0]);
        let warm = [1.75, 1., 2.93];
        let hot = [1.06, 1.07, 0.40];
        let corrected = protect_specular(hot, recover(hot, warm), warm[1]);
        assert!((corrected[0] - corrected[1]).abs() < 1e-5);
        assert!((corrected[2] - corrected[1]).abs() < 1e-5);
        for n in 0..=2100 {
            let y = n as f32 / 1000.;
            let p = wb.map(|g| (y / g).min(1.));
            for v in protect_specular(p, recover(p, wb), wb[1]) {
                assert!((v - y.min(2.)).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn v14_confidence_depends_on_diffuse_neutral_samples() {
        assert_eq!(scene_support(std::iter::empty()), 0.);
        assert_eq!(
            scene_support([[1.; 3], [0.01; 3], [0.05, 0.04, 0.32]].into_iter()),
            0.
        );
        assert_eq!(scene_support([[0.2; 3]; 10].into_iter()), 1.);
        assert_eq!(scene_support([[0.30, 0.05, 0.06]; 10].into_iter()), 1.);
        assert_eq!(scene_support([[0.22, 0.14, 0.10]; 10].into_iter()), 0.);
        let mut light_subject = [[0.01; 3]; 100];
        light_subject[..5].fill([0.48, 0.36, 0.26]);
        assert_eq!(scene_support(light_subject.into_iter()), 1.);
        light_subject[..5].fill([0.98, 0.98, 0.98]);
        assert_eq!(scene_support(light_subject.into_iter()), 0.);
        let mut scene = [[0.01; 3]; 10];
        scene[0] = [0.15, 0.14, 0.14];
        assert!((scene_support(scene.into_iter()) - 0.5).abs() < 1e-6);
        let wb = [1., 1., 1.55];
        for (make, model) in [("Sony", "Z 6"), ("Nikon", "Z 6II")] {
            assert_eq!(warm_red_gain(make, model, wb, 14, 2500), 0.);
        }
        assert_eq!(warm_red_gain("Nikon", "Z 6", wb, 14, 1600), 0.);
    }

    #[test]
    fn v13_z6_red_adjustment_is_bounded_and_specific_to_warm_high_iso() {
        let wb = [1.2, 1., 2.4];
        for (make, model) in [("Nikon", "Z6 II"), ("Nikon", "Z7II"), ("Sony", "Z6")] {
            assert_eq!(warm_red_gain(make, model, wb, 13, 3200), 0.);
        }
        let gain = |wb, v, iso| warm_red_gain("Nikon Corporation", "Nikon Z 6", wb, v, iso);
        assert_eq!(gain(wb, 12, 6400), 0.);
        assert_eq!(gain(wb, 13, 1600), 0.);
        assert_eq!(gain([2., 1., 1.2], 13, 6400), 0.);
        let amount = gain(wb, 13, 3200);
        assert!(gain(wb, 13, 1800) > 0. && gain(wb, 13, 1800) < amount);
        for p in [
            [0.1; 3],
            [0.05, 0.1, 0.04],
            [0.3, 0.2, -0.01],
            [0.85, 0.3, 0.2],
            [0.38, 0.01, 0.02],
        ] {
            assert_eq!(correct_warm_red(p, amount), p);
        }
        let p = [0.14, 0.09, 0.08];
        let q = correct_warm_red(p, amount);
        assert!(q[0] > p[0] && q[1] < p[1] && q[2] == p[2]);
        let y = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!((y(q) - y(p)).abs() < 1e-7);
    }

    #[test]
    fn z6_warm_light_is_bounded_and_luminance_preserving() {
        let wb = [1.2, 1., 2.4];
        for (make, body) in [
            ("Nikon", "Z 6II"),
            ("Nikon", "Z 6III"),
            ("Nikon", "Z7II"),
            ("Sony", "Z 6"),
        ] {
            assert_eq!(z6_warm_gain(make, body, wb), 0.);
        }
        assert_eq!(z6_warm_gain("Nikon", "Z6", [1.8, 1., 1.5]), 0.);
        let gain = z6_warm_gain("Nikon Corporation", "Nikon Z 6", wb);
        assert!((gain - 0.1).abs() < 1e-5);
        for p in [
            [0.02; 3],
            [0.01, 0.02, 0.03],
            [0.4, 0.24, 0.19],
            [0.03, 0.02, -0.01],
            [0.03, 0.02, 0.001],
        ] {
            assert_eq!(warm_shadows(p, gain), p);
        }
        let p = [0.04, 0.026, 0.015];
        let out = warm_shadows(p, gain);
        let y = |p: [f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        assert!(out[0] > p[0] && out[2] < p[2] && out[2] > 0.);
        assert!((y(out) - y(p)).abs() < 1e-6);
    }

    #[test]
    fn v9_rolls_warm_reflections_without_clipping_primaries() {
        let wb = [1.75, 1., 2.93];
        for sensor in [
            [1., 0.05, 0.04],
            [0.25, 1., 0.02],
            [0.03, 0.09, 1.],
            [0.18; 3],
        ] {
            let balanced = recover(sensor, wb);
            assert_eq!(roll_specular(sensor, balanced, 1.), balanced);
        }
        let mut max_step = [0_f32; 2];
        let mut last = [0.; 2];
        for i in 0..1501 {
            let v = i as f32 / 1000.;
            let neutral = wb.map(|g| (v / g).min(1.));
            for c in roll_specular(neutral, recover(neutral, wb), 1.) {
                assert!((c - v).abs() < 1e-5);
            }
            let sensor = [(v * 0.78).min(1.), v.min(1.), v * 0.255];
            let rgb = recover(sensor, wb);
            for (k, p) in [
                protect_specular(sensor, rgb, 1.),
                roll_specular(sensor, rgb, 1.),
            ]
            .into_iter()
            .enumerate()
            {
                let chroma = p[0] - p[2];
                max_step[k] = max_step[k].max((chroma - last[k]).abs());
                last[k] = chroma;
            }
        }
        assert!(max_step[1] < 0.5 * max_step[0], "{max_step:?}");
    }

    #[test]
    fn clipped_neutral_ramp_is_continuous_and_monotone() {
        let mut last = 0.0;
        for i in 0..=2300 {
            let y = i as f32 * 0.001;
            let p = recover(
                [(y / 2.).min(1.), y.min(1.), (y / 1.5).min(1.)],
                [2., 1., 1.5],
            );
            for v in p {
                assert!((v - y.min(2.)).abs() < 1e-5, "{p:?} at {y}");
            }
            assert!(p[1] + 1e-5 >= last);
            last = p[1];
        }
    }
}
