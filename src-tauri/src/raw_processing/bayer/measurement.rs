//! Estimate read and shot variance from linear, unbalanced CFA samples.
//! A diagonal Haar difference on one green lattice cancels affine ramps.
//! It has unit noise gain: four independent coefficients of magnitude 1/2.
use super::{Rect, denoise::Noise};

#[derive(Default)]
struct Band {
    residuals: Vec<f32>,
    signal: f64,
}

impl Band {
    fn estimate(mut self) -> Option<(f32, f32)> {
        let n = self.residuals.len();
        if n < 192 {
            return None;
        }
        let (_, mad, _) = self.residuals.select_nth_unstable_by(n / 2, f32::total_cmp);
        // The median absolute residual for unit Gaussian noise is 0.67449.
        let relative = (*mad / 0.67449).powi(2);
        // Reject degenerate, quantization-dominated or textured bands.
        (0.24..1.70)
            .contains(&relative)
            .then_some(((self.signal / n as f64) as f32, relative))
    }
}

fn robust_scale(values: &mut [f32], low: f32, high: f32) -> f32 {
    if values.len() < 2 {
        return 1.;
    }
    values.sort_unstable_by(f32::total_cmp);
    // The lower median is less sensitive to structure left in brighter bins.
    let observation = values[(values.len() - 1) / 2].clamp(low, high);
    1. + (observation - 1.) * (values.len() as f32 / 4.).min(0.8)
}

impl Noise {
    pub(super) fn measured(
        self,
        samples: &[f32],
        stride: usize,
        active: Rect,
        pattern: [usize; 4],
    ) -> Self {
        let (w, h) = (active.d.w, active.d.h);
        if w < 64 || h < 64 || self.read <= 0. || self.shot <= 0. {
            return self;
        }
        let mut bins: [Band; 8] = Default::default();
        // Sample both green sites but keep their phases separate. Bound the
        // number of samples also for very large sensors.
        let step = 2 * (w.max(h).div_ceil(768)).max(2);
        let (x0, y0) = (active.p.x, active.p.y);
        for y in (y0..y0 + h - 3).step_by(step) {
            for x in (x0..x0 + w - 3).step_by(step) {
                for dy in 0..2 {
                    let dx = usize::from(pattern[2 * ((y + dy) & 1) + (x & 1)] != 1);
                    let i = (y + dy) * stride + x + dx;
                    let [a, b, c, d] = [
                        samples[i],
                        samples[i + 2],
                        samples[i + 2 * stride],
                        samples[i + 2 * stride + 2],
                    ];
                    let m = 0.25 * (a + b + c + d);
                    if !(0.001..0.256).contains(&m) || a.min(b).min(c).min(d) <= 0. {
                        continue;
                    }
                    let variance = self.read + self.shot * m;
                    // Avoid bias from black-level clipping in the deepest bin.
                    if m * m < 2.25 * variance {
                        continue;
                    }
                    let bin = &mut bins[((1000. * m).log2() as usize).min(7)];
                    bin.residuals
                        .push(0.5 * ((a - b) - (c - d)).abs() / variance.sqrt());
                    bin.signal += f64::from(m);
                }
            }
        }
        let estimates = bins.map(Band::estimate);
        let mut slopes = Vec::new();
        for &(m, scale) in estimates[3..].iter().flatten() {
            let signal = self.shot * m;
            slopes.push((scale * (signal + self.read) - self.read) / signal);
        }
        let shot = self.shot * robust_scale(&mut slopes, 0.75, 1.18);
        let mut floors = Vec::new();
        for &(m, scale) in estimates[..3].iter().flatten() {
            floors.push((scale * (self.read + self.shot * m) - shot * m) / self.read);
        }
        let read = self.read * robust_scale(&mut floors, 0.30, 1.40);
        let mut result = self;
        result.read = read;
        result.shot = shot;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawler::imgop::{Dim2, Point};
    const RGGB: [usize; 4] = [0, 1, 1, 2];

    #[test]
    fn v18_falls_back_without_supported_signal_bands() {
        let prior = Noise::new("Sony", "ILCE-7M4", 3200);
        for level in [0., 0.02, 1., f32::NAN] {
            let plane = vec![level; 192 * 192];
            let active = Rect::new(Point::new(3, 5), Dim2::new(185, 187));
            let n = prior.measured(&plane, 192, active, RGGB);
            assert_eq!((n.shot, n.read), (prior.shot, prior.read));
        }
        assert_eq!(robust_scale(&mut [0.5], 0.3, 1.4), 1.);
        assert_eq!(robust_scale(&mut [0.9, 1., 8.], 0.3, 1.4), 1.);
    }

    #[test]
    fn v18_tracks_sensor_variance_without_leaking_other_phases() {
        let prior = Noise::new("Sony", "ILCE-7M4", 2500);
        let (w, h) = (643, 647);
        let active = Rect::new(Point::new(3, 1), Dim2::new(639, 643));
        let mut seed = 18072u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216. - 0.5
        };
        for pattern in [RGGB, [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
            // Constant-signal bands with independent noise and occasional outliers.
            let mut plane = vec![0.; w * h];
            for (i, sample) in plane.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let m = 0.00145 * (1 << (x / 80).min(7)) as f32;
                let z: f32 = (0..12).map(|_| random()).sum();
                *sample = (m + z * (0.42 * prior.read + 0.78 * prior.shot * m).sqrt()).max(0.);
                if i % 191 == 0 {
                    *sample = 0.98;
                }
                if pattern[2 * (y & 1) + (x & 1)] != 1 {
                    *sample = 0.;
                }
            }
            let estimate = prior.measured(&plane, w, active, pattern);
            assert!((0.79..0.98).contains(&(estimate.shot / prior.shot)));
            assert!((0.47..0.90).contains(&(estimate.read / prior.read)));
            for (i, v) in plane.iter_mut().enumerate() {
                if pattern[2 * ((i / w) & 1) + ((i % w) & 1)] != 1 {
                    *v = random() + 0.5;
                }
            }
            let changed = prior.measured(&plane, w, active, pattern);
            assert_eq!((changed.shot, changed.read), (estimate.shot, estimate.read));
        }
    }
}

/// Audit the estimator independently from demosaicing and tone mapping.
#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR and RAW_EDITOR_EXTRA_DIR"]
fn v18_camera_noise_estimates() {
    use rawler::{
        decoders::RawDecodeParams,
        imgop::Point,
        rawimage::{RawImageData, RawPhotometricInterpretation},
        rawsource::RawSource,
    };
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;
    let mut count = 0;
    for (var, manifest) in [
        (
            "RAW_EDITOR_FOUR_CAMERA_DIR",
            include_str!("../../../../tests/acceptance/four-camera-raw.json"),
        ),
        (
            "RAW_EDITOR_EXTRA_DIR",
            include_str!("../../../../tests/acceptance/four-camera-extra-40.json"),
        ),
    ] {
        let dir = PathBuf::from(std::env::var_os(var).expect("set both RAW fixture directories"));
        let manifest: serde_json::Value = serde_json::from_str(manifest).unwrap();
        for sample in manifest["samples"].as_array().unwrap() {
            let iso = sample["iso"].as_u64().unwrap() as u32;
            if iso <= 1600 {
                continue;
            }
            let bytes = std::fs::read(dir.join(sample["relativePath"].as_str().unwrap())).unwrap();
            assert_eq!(hex::encode(Sha256::digest(&bytes)), sample["sha256"]);
            let src = RawSource::new_from_slice(&bytes);
            let decoder = rawler::get_decoder(&src).unwrap();
            let mut raw = decoder
                .raw_image(&src, &RawDecodeParams::default(), false)
                .unwrap();
            let RawPhotometricInterpretation::Cfa(c) = &raw.photometric else {
                panic!("expected CFA")
            };
            let pattern = std::array::from_fn(|k| c.cfa.color_at(k / 2, k % 2));
            let full = Rect::new(Point::new(0, 0), raw.dim());
            let active = raw.active_area.unwrap_or(full).intersection(&full);
            let prior = Noise::new(&raw.make, &raw.model, iso);
            // Replicate develop_for_render's float headroom and Bayer scaling.
            let black = raw.blacklevel.levels[0].as_f32();
            let white = raw.whitelevel.0[0] as f32;
            let scale = (u32::MAX as f32 - black) / (white - black).max(1.);
            raw.whitelevel.0.fill(u32::MAX);
            raw.apply_scaling().unwrap();
            let RawImageData::Float(data) = &mut raw.data else {
                panic!("expected float")
            };
            data.iter_mut().for_each(|v| *v *= scale);
            let fitted = prior.measured(data, raw.width, active, pattern);
            assert!((0.79..1.15).contains(&(fitted.shot / prior.shot)));
            assert!((0.47..1.31).contains(&(fitted.read / prior.read)));
            println!(
                "v18_estimate,{},{iso},{},{},{},{}",
                sample["id"].as_str().unwrap(),
                prior.shot,
                fitted.shot,
                prior.read,
                fitted.read
            );
            count += 1;
        }
    }
    assert_eq!(count, 34);
}
