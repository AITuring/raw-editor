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
}

// Conservative offsets from the four-camera Basic SDR comparison. Never
// infer a model from a filename or match a different body by prefix.
// Each row adds a multiple of R-G and B-G to one linear RGB channel.
// Fit with scripts/four-camera-fit.py, independently of the ACR comparison.
type Residual = [[f32; 2]; 3];

// Per-model quadratic corrections in normalized linear R-G and B-G.
// Rows predict changes in red and blue. Green follows from luminance.
// Coefficients are fitted by scripts/four-camera-map.py.
type HueMap = [[f32; 5]; 2];

pub(super) fn camera_key(make: &str, model: &str) -> (String, String) {
    let make = make.trim().to_ascii_uppercase();
    let key: String = model
        .to_ascii_uppercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .collect();
    (make, key)
}

fn camera_profile(make: &str, model: &str, version: u32) -> (f32, Residual, Option<HueMap>) {
    let (make, key) = camera_key(make, model);
    match (make.as_str(), key.as_str()) {
        ("NIKON" | "NIKON CORPORATION", "NIKONZ6" | "Z6") => (
            0.08,
            [
                [0.09005, -0.07916],
                [-0.02481, 0.02137],
                [-0.01936, 0.02141],
            ],
            // V8 fits the Lab chromatic residual at fixed Y using the
            // original training split (scripts/four-camera-z6.py).
            Some(if version >= 8 {
                [
                    [0.04604, -0.03430, 0.00819, -0.00286, 0.00208],
                    [-0.02138, -0.02433, -0.00134, -0.00016, -0.00033],
                ]
            } else {
                [
                    [0.08394, -0.05351, 0.00915, -0.01144, 0.00973],
                    [-0.03455, 0.01528, 0.00305, 0.00931, -0.01041],
                ]
            }),
        ),
        ("NIKON" | "NIKON CORPORATION", "NIKONZ72" | "Z72" | "Z7II" | "NIKONZ7II") => (
            -0.07,
            [
                [0.19767, -0.08853],
                [-0.05669, 0.02251],
                [-0.02055, 0.03771],
            ],
            Some([
                [0.10781, -0.05336, 0.01352, -0.00855, 0.00401],
                [-0.01531, 0.01214, -0.00430, -0.00150, 0.00043],
            ]),
        ),
        ("SONY", "ILCE7M4" | "A7IV") => (
            0.03,
            [[0.09684, -0.04636], [-0.03103, 0.01458], [0.0222, -0.00794]],
            Some([
                [0.05426, -0.06408, -0.00542, -0.00844, 0.00696],
                [-0.00306, -0.00333, -0.01594, 0.00617, -0.01047],
            ]),
        ),
        ("SONY", "ILCE7RM5" | "A7RV") => (
            0.0,
            [[0.09953, -0.10276], [-0.03252, 0.02719], [0.02904, 0.03326]],
            Some([
                [0.07399, -0.08716, 0.01000, -0.01660, 0.01723],
                [-0.02172, 0.02271, -0.00454, 0.00949, -0.01816],
            ]),
        ),
        _ => (0.0, [[0.; 2]; 3], None),
    }
}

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

// White balance is taken from the capture, before any user adjustments.
// The anchors are the measured blue/red gains of the two ILCE-7M2 charts.
// Interpolate in log gain so scaling all WB coefficients has no effect.
fn chart_residual(make: &str, model: &str, wb: [f32; 3]) -> Option<Residual> {
    let (make, key) = camera_key(make, model);
    if make != "SONY" || key != "ILCE7M2" || !wb.iter().all(|v| v.is_finite() && *v > 0.) {
        return None;
    }
    // scripts/fit-dual-illuminant.py, after matching grey exposure separately.
    const DAY: Residual = [
        [-0.093050, 0.033818],
        [0.026366, 0.039225],
        [0.037245, 0.002189],
    ];
    const WARM: Residual = [
        [-0.071212, -0.021250],
        [-0.035185, 0.138309],
        [0.044580, 0.131337],
    ];
    const D: f32 = 1552. / 2468.;
    const A: f32 = 2952. / 1416.;
    let t = (((wb[2] / wb[0]) / D).ln() / (A / D).ln()).clamp(0., 1.);
    Some(std::array::from_fn(|i| {
        std::array::from_fn(|j| DAY[i][j] + t * (WARM[i][j] - DAY[i][j]))
    }))
}

fn profile_matrix(residual: Residual) -> [[f32; 3]; 3] {
    // Temper estimates from a limited number of scenes or chart captures.
    let mut m = residual.map(|[r, b]| [0.65 * r, -0.65 * (r + b), 0.65 * b]);
    for (i, row) in m.iter_mut().enumerate() {
        row[i] += 1.;
    }
    m
}

impl SensorTransform {
    pub(super) fn new(raw: &RawImage, version: u32) -> Option<Self> {
        if !matches!(&raw.photometric, RawPhotometricInterpretation::Cfa(c) if c.cfa.is_rgb())
            || raw.whitelevel.0.windows(2).any(|pair| pair[0] != pair[1])
        {
            return None;
        }
        let wb = [raw.wb_coeffs[0], raw.wb_coeffs[1], raw.wb_coeffs[2]];
        if !wb.iter().all(|g| g.is_finite() && *g > 0.0) {
            return None;
        }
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

    pub(super) fn apply(&self, pixels: &mut [[f32; 3]], limit: f32) {
        pixels.par_iter_mut().for_each(|p| {
            let mut balanced = recover(*p, self.wb);
            if self.version >= 9 {
                balanced = roll_specular(*p, balanced, self.wb[1]);
            } else if self.version >= 8 {
                balanced = protect_specular(*p, balanced, self.wb[1]);
            }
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
            *p = result.map(|v| v.clamp(-limit, limit));
        });
    }
}

#[inline]
fn smooth_unit(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// The blue/red WB gain ratio is a proxy for warm illumination. Do not
// apply a cast to neutral surfaces or transfer it to unrelated bodies.
fn original_z6(make: &str, model: &str) -> bool {
    let (make, key) = camera_key(make, model);
    matches!(
        (make.as_str(), key.as_str()),
        ("NIKON" | "NIKON CORPORATION", "NIKONZ6" | "Z6")
    )
}

// V9's Z6 warm midtones ran bright against the paired Adobe renders.
// Keep this independent of the Sony chart and the Z6 shadow chroma gain.
fn warm_exposure(make: &str, model: &str, wb: [f32; 3]) -> f32 {
    if original_z6(make, model) {
        -0.11 * smooth_unit((wb[2] / wb[0] - 1.35) / 0.40)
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

fn z6_warm_gain(make: &str, model: &str, wb: [f32; 3]) -> f32 {
    if original_z6(make, model) {
        0.10 * smooth_unit((wb[2] / wb[0] - 1.6) / 0.4)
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
