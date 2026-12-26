//! Residual noise after Bayer interpolation and color conversion. The sensor
//! prior alone cannot predict the gain of the color matrix or demosaicer.
use super::rgb_to_yc_only;
use image::Rgb32FImage;
use rayon::prelude::*;

const SIGNALS: [f32; 7] = [0.003, 0.006, 0.012, 0.024, 0.048, 0.096, 0.192];
const BANDS: usize = SIGNALS.len();

pub(super) struct Profile(pub(super) [f32; BANDS]);

impl Profile {
    // Sample the original luma, before the sharpening and spatial passes.
    // Diagonal differences reject affine ramps; two-pixel offsets reduce
    // correlation introduced by interpolation. Reject texture-dominated bins.
    pub(super) fn estimate(src: &[f32], w: usize, scale: f32) -> Self {
        let h = src.len() / w;
        let step = w.max(h).div_ceil(384).max(3);
        let mut bands: [Vec<f32>; BANDS] = Default::default();
        for y in (0..h.saturating_sub(2)).step_by(step) {
            for x in (0..w.saturating_sub(2)).step_by(step) {
                let i = y * w + x;
                let [a, b, c, d] = [i, i + 2, i + 2 * w, i + 2 * w + 2].map(|j| src[j]);
                let m = (a + b + c + d) * 0.25;
                if !(0.002..0.256).contains(&m) || a.min(b).min(c).min(d) <= 0. {
                    continue;
                }
                let variance = scale * (0.000004 + 0.00085 * m);
                let z = 0.5 * ((a - b) - (c - d)).abs() / variance.sqrt();
                bands[((m * 500.).log2() as usize).min(BANDS - 1)].push(z);
            }
        }
        Self(bands.map(|mut bin| {
            let n = bin.len();
            if n < 192 {
                return 1.;
            }
            let (_, median, _) = bin.select_nth_unstable_by(n / 2, f32::total_cmp);
            let power = (*median / 0.67449).powi(2);
            if !(0.12..1.8).contains(&power) {
                return 1.;
            }
            // Do not interpret loss of power due to interpolation as
            // absence of noise. Shrink unreliable estimates toward the prior.
            let confidence = ((n - 192) as f32 / 640.).min(1.);
            1. + confidence * ((power / 0.65).clamp(0.55, 1.45) - 1.)
        }))
    }

    // Calibrate the valid residual-noise ceiling, clamp headroom, and texture-rejection
    // fallback using the measured CFA sensor prior (`Noise::measured`) for V27+.
    // When `prior == SensorNoisePrior::GENERIC`, this reduces algebraically to `estimate`.
    pub(super) fn estimate_with_prior(
        src: &[f32],
        w: usize,
        scale: f32,
        weight: f32,
        prior: super::SensorNoisePrior,
    ) -> Self {
        let h = src.len() / w;
        let step = w.max(h).div_ceil(384).max(3);
        let mut bands: [Vec<f32>; BANDS] = Default::default();
        for y in (0..h.saturating_sub(2)).step_by(step) {
            for x in (0..w.saturating_sub(2)).step_by(step) {
                let i = y * w + x;
                let [a, b, c, d] = [i, i + 2, i + 2 * w, i + 2 * w + 2].map(|j| src[j]);
                let m = (a + b + c + d) * 0.25;
                if !(0.002..0.256).contains(&m) || a.min(b).min(c).min(d) <= 0. {
                    continue;
                }
                let variance = scale * (0.000004 + 0.00085 * m);
                let z = 0.5 * ((a - b) - (c - d)).abs() / variance.sqrt();
                bands[((m * 500.).log2() as usize).min(BANDS - 1)].push(z);
            }
        }
        let mut ratios = [1.; BANDS];
        for (idx, mut bin) in bands.into_iter().enumerate() {
            let s = SIGNALS[idx];
            let prior_ratio =
                ((prior.read + prior.shot * s) / (0.000004 + 0.00085 * s)).clamp(0.55, 3.0);
            let fallback = 1. + (1. - 0.35 * weight) * (prior_ratio - 1.);
            let ceiling_scale = prior_ratio.max(1.);
            let n = bin.len();
            if n < 192 {
                ratios[idx] = fallback;
                continue;
            }
            let (_, median, _) = bin.select_nth_unstable_by(n / 2, f32::total_cmp);
            let power = (*median / 0.67449).powi(2);
            if !(0.12..1.8 * ceiling_scale).contains(&power) {
                ratios[idx] = fallback;
                continue;
            }
            let confidence = ((n - 192) as f32 / 640.).min(1.);
            let target = (power / 0.65).clamp(0.55, 1.45 * ceiling_scale);
            ratios[idx] = fallback + confidence * (target - fallback);
        }
        Self(ratios)
    }

    #[cfg(test)]
    pub(super) fn estimate_unclamped(src: &[f32], w: usize, scale: f32) -> (Self, [f32; BANDS]) {
        let h = src.len() / w;
        let step = w.max(h).div_ceil(384).max(3);
        let mut bands: [Vec<f32>; BANDS] = Default::default();
        for y in (0..h.saturating_sub(2)).step_by(step) {
            for x in (0..w.saturating_sub(2)).step_by(step) {
                let i = y * w + x;
                let [a, b, c, d] = [i, i + 2, i + 2 * w, i + 2 * w + 2].map(|j| src[j]);
                let m = (a + b + c + d) * 0.25;
                if !(0.002..0.256).contains(&m) || a.min(b).min(c).min(d) <= 0. {
                    continue;
                }
                let variance = scale * (0.000004 + 0.00085 * m);
                let z = 0.5 * ((a - b) - (c - d)).abs() / variance.sqrt();
                bands[((m * 500.).log2() as usize).min(BANDS - 1)].push(z);
            }
        }
        let mut raw_powers = [f32::NAN; BANDS];
        let mut ratios = [1.; BANDS];
        for (idx, mut bin) in bands.into_iter().enumerate() {
            let n = bin.len();
            if n < 192 {
                continue;
            }
            let (_, median, _) = bin.select_nth_unstable_by(n / 2, f32::total_cmp);
            let power = (*median / 0.67449).powi(2);
            raw_powers[idx] = power;
            if !(0.12..4.5).contains(&power) {
                continue;
            }
            let confidence = ((n - 192) as f32 / 640.).min(1.);
            ratios[idx] = 1. + confidence * ((power / 0.65).clamp(0.55, 2.8) - 1.);
        }
        (Self(ratios), raw_powers)
    }

    #[inline]
    pub(super) fn relative(&self, signal: f32) -> f32 {
        let j = SIGNALS.partition_point(|&s| s < signal);
        if j == 0 {
            return self.0[0];
        }
        if j == BANDS {
            return self.0[BANDS - 1];
        }
        let t = (signal - SIGNALS[j - 1]) / SIGNALS[j - 1];
        self.0[j - 1] + t * (self.0[j] - self.0[j - 1])
    }
}

pub(super) fn chroma(
    buffer: &mut Rgb32FImage,
    guide: &mut super::bands::Guide,
    iso: u32,
    amount: f32,
) {
    let w = buffer.width() as usize;
    let h = buffer.height() as usize;
    if amount <= 0. || iso <= 1600 || w < 13 || h < 13 {
        return;
    }
    // Save the final luma guide and two difference channels. The chroma
    // estimate cannot feed back into detail detection or sharpening.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut metal = super::metal::Filter::new(23);
    guide.visit(
        buffer,
        9,
        |src, rgb, _| {
            src.par_chunks_exact_mut(3 * w)
                .zip(rgb.par_chunks_exact(3 * w))
                .for_each(|(row, line)| {
                    for (d, p) in row.chunks_exact_mut(3).zip(line.chunks_exact(3)) {
                        d[0] = rgb_to_yc_only(p[0], p[1], p[2]).0;
                        d[1] = p[0] - p[1];
                        d[2] = p[2] - p[1];
                    }
                });
        },
        |rows, first, src| {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if metal.adaptive(src, rows, w, first, iso, amount) {
                return;
            }
            chroma_band(rows, first, src, w, iso, amount)
        },
    );
}

fn chroma_band(buffer: &mut [f32], first: usize, src: &[f32], w: usize, iso: u32, amount: f32) {
    let h = src.len() / (3 * w);
    let scale = (iso as f32 / 6400.).min(2.);
    let strength = amount * (iso as f32 / 1600.).log2().min(1.);
    let row = 3 * w;
    buffer
        .par_chunks_exact_mut(row)
        .enumerate()
        .for_each(|(y, line)| {
            let y = first + y;
            if y < 6 || y + 6 >= h {
                return;
            }
            for x in 6..w - 6 {
                let i = y * row + x * 3;
                let l = src[i];
                if !(0.0..0.18).contains(&l) {
                    continue;
                }
                let p = &mut line[3 * x..3 * x + 3];
                let peak = p[0].max(p[1]).max(p[2]);
                if peak >= 0.35 || p[0].min(p[1]).min(p[2]) <= 0. {
                    continue;
                }
                let noise = scale * (0.000004 + 0.00085 * l);
                let mut total = 1.;
                let (mut red, mut blue) = (0., 0.);
                // Each diameter gets one weight. A chroma edge on either side
                // discounts both samples, keeping an affine color ramp unbiased.
                let residual = |j: usize| {
                    let dl = src[j] - l;
                    let dr = src[j + 1] - src[i + 1];
                    let db = src[j + 2] - src[i + 2];
                    let dist = (0.12 * dl * dl + 2.5 * (dr * dr + db * db)) / noise;
                    (dr, db, dist)
                };
                for offset in [18, 6 * row, 4 * row + 12, 4 * row - 12] {
                    let (r0, b0, a) = residual(i - offset);
                    let (r1, b1, b) = residual(i + offset);
                    let weight = 1. / (1. + a.max(b).powi(2));
                    red += weight * (r0 + r1);
                    blue += weight * (b0 + b1);
                    total += 2. * weight;
                }
                let margin = x.min(w - 1 - x).min(y.min(h - 1 - y));
                let fade = ((margin - 5) as f32 * 0.25).min(1.);
                let k = strength * fade * (1. - l / 0.18) * (1. - peak / 0.35) / total;
                // Reconstruct the change at zero luminance. Use a common scale
                // for all channels to avoid clipping one and shifting hue.
                let dg = -0.299 * red - 0.114 * blue;
                let delta = [red + dg, dg, blue + dg];
                let mut mix = k;
                for c in 0..3 {
                    if delta[c] * mix < -p[c] {
                        mix = -p[c] / delta[c];
                    }
                }
                for c in 0..3 {
                    p[c] += mix * delta[c];
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn v23_noise_profile_tracks_signal_and_falls_back_for_unsupported_bands() {
        let w = 256;
        let mut src = vec![f32::NAN; 3 * w * w];
        let mut seed = 62319_u32;
        for (i, p) in src.chunks_exact_mut(3).enumerate() {
            let (m, power) = if i % w < w / 2 {
                (0.012, 0.38)
            } else {
                (0.048, 1.1)
            };
            let z: f32 = (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 8) as f32 / 16777216. - 0.5
                })
                .sum();
            p[0] = m + z * (power * 0.2_f32 * (0.000004 + m * 0.00085)).sqrt();
        }
        let mut src: Vec<_> = src.chunks_exact(3).map(|p| p[0]).collect();
        let profile = Profile::estimate(&src, w, 0.2);
        let dark = profile.relative(0.012);
        let bright = profile.relative(0.048);
        assert!((0.55..0.8).contains(&dark));
        assert!((1.2..=1.45).contains(&bright));
        assert_eq!(profile.relative(0.192), 1.);
        assert!((profile.relative(0.018) - (dark + 1.) * 0.5).abs() < 1e-5);
        for level in [0., 0.03, 0.25599998, 1., f32::NAN] {
            src.fill(level);
            assert_eq!(Profile::estimate(&src, w, 0.2).0, [1.; BANDS]);
        }
        assert_eq!(Profile::estimate(&src[..48], 4, 0.2).0, [1.; BANDS]);
    }

    fn filtered(input: &Rgb32FImage, iso: u32, amount: f32) -> Rgb32FImage {
        let mut copy = input.clone();
        let mut scratch = super::super::bands::Guide::new(input, 32);
        chroma(&mut copy, &mut scratch, iso, amount);
        copy
    }

    #[test]
    fn v23_chroma_only_reduces_opponent_noise_without_luma_drift() {
        let input = Rgb32FImage::from_fn(81, 83, |x, y| {
            let l = 0.025 + 0.001 * ((x + y) % 5) as f32;
            let n = 0.00024 * (((x * x + 7 * y + 3 * x * y) % 11) as f32 - 5.);
            Rgb([l + n, l, l - n * 0.299 / 0.114])
        });
        assert_eq!(filtered(&input, 6400, 0.), input);
        assert_eq!(filtered(&input, 1600, 1.), input);
        let energy = |img: &Rgb32FImage| {
            img.pixels()
                .map(|p| (p[2] - p[1]).powi(2) + (p[0] - p[1]).powi(2))
                .sum::<f32>()
        };
        let half = filtered(&input, 6400, 0.5);
        let full = filtered(&input, 6400, 1.);
        assert!(energy(&full) < energy(&half) && energy(&half) < 0.94 * energy(&input));
        for (a, b) in input.pixels().zip(full.pixels()) {
            let luma = |p: &Rgb<f32>| rgb_to_yc_only(p[0], p[1], p[2]).0;
            assert!((luma(a) - luma(b)).abs() < 1e-7);
        }
    }

    #[test]
    fn v23_chroma_respects_isoluminant_boundaries_highlights_and_border() {
        for w in [11, 13, 57] {
            let input = Rgb32FImage::from_fn(w, 43, |x, y| {
                if (x, y) == (15, 15) {
                    return Rgb([0.55, 0.02, 0.01]);
                }
                let v = if x < w / 2 { 0.018 } else { -0.018 };
                Rgb([0.06 + v, 0.06 - 0.299 / 0.587 * v, 0.06])
            });
            let out = filtered(&input, 6400, 1.);
            for (a, b) in input.pixels().zip(out.pixels()) {
                for c in 0..3 {
                    assert!((a[c] - b[c]).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn v27_prior_calibrated_profile_matches_generic_and_preserves_high_shot_noise_bins() {
        use super::super::SensorNoisePrior;
        let w = 256;
        let mut seed = 91823_u32;
        let mut next_gauss = || -> f32 {
            (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 8) as f32 / 16777216. - 0.5
                })
                .sum()
        };
        let src: Vec<f32> = (0..w * w)
            .map(|i| {
                let (m, power) = if i % w < w / 2 {
                    (0.024, 2.25)
                } else {
                    (0.048, 8.5)
                };
                m + next_gauss() * (power * 0.5_f32 * (0.000004 + m * 0.00085)).sqrt()
            })
            .collect();

        let legacy = Profile::estimate(&src, w, 0.5);
        let generic = Profile::estimate_with_prior(&src, w, 0.5, 1.0, SensorNoisePrior::GENERIC);
        for (a, b) in legacy.0.iter().zip(generic.0.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }

        let a7rv_prior = SensorNoisePrior::from_measured_cfa(0.000002, 0.00210, 6400);
        assert_eq!(a7rv_prior.read, 0.000004);
        assert_eq!(a7rv_prior.shot, 0.00210);
        let calibrated = Profile::estimate_with_prior(&src, w, 0.5, 0.64, a7rv_prior);
        // Legacy rejects `power ≈ 2.25 >= 1.8` back to 1.0; prior-calibrated V27 keeps it > 2.0.
        assert_eq!(legacy.relative(0.024), 1.0);
        assert!(calibrated.relative(0.024) > 2.0, "{:?}", calibrated.0);
        // Heavy texture (`power ≈ 8.5`) is still rejected, falling back to sensor residual prior (> 1.6) rather than 1.0.
        assert!(
            (1.6..2.5).contains(&calibrated.relative(0.048)),
            "{:?}",
            calibrated.0
        );
    }
}
