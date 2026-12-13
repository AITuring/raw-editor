//! High-ISO luminance refinement after the V18 denoising and detail stages.
//! The surrounding gradients distinguish an edge from multi-directional
//! texture. Exclude the center so an isolated clump cannot support itself.
use super::rgb_to_yc_only;
use image::Rgb32FImage;
use rayon::prelude::*;

// Gradient centers at ±4, centered differences at ±2 and a 3x3 box.
const RADIUS: usize = 7;

pub(super) fn refine(
    buffer: &mut Rgb32FImage,
    src: &mut [f32],
    iso: u32,
    sharpening: f32,
    multiscale: bool,
) {
    let (w, h) = (buffer.width() as usize, buffer.height() as usize);
    if w <= 2 * RADIUS || h <= 2 * RADIUS || iso <= 1600 {
        return;
    }
    let row = 3 * w;
    let weight = (iso as f32 / 1600.).log2().min(1.);
    // Same post-network variance estimate as filter_sensor_luma.
    let variance_scale = (iso as f32 / 6400.).min(2.) * (1. - 0.24 * weight);
    let gain = (sharpening / 0.35).clamp(0., 1.);

    // Reuse the original Y and the two now disposable moment planes.
    // The second pass sees a complete, immutable snapshot of the first.
    src.par_chunks_exact_mut(row)
        .zip(buffer.as_raw().par_chunks_exact(row))
        .for_each(|(dst, line)| {
            for (d, p) in dst.chunks_exact_mut(3).zip(line.chunks_exact(3)) {
                d[1] = rgb_to_yc_only(p[0], p[1], p[2]).0;
            }
            for x in 1..w - 1 {
                let i = x * 3;
                dst[i + 2] = (dst[i - 3 + 1] + dst[i + 1] + dst[i + 3 + 1]) / 9.;
            }
        });

    buffer
        .par_chunks_exact_mut(row)
        .enumerate()
        .for_each(|(y, line)| {
            if y < RADIUS || y + RADIUS >= h {
                return;
            }
            for x in RADIUS..w - RADIUS {
                let p = &mut line[x * 3..x * 3 + 3];
                let peak = p[0].max(p[1]).max(p[2]);
                if peak >= 0.36 {
                    continue;
                }
                let i = y * row + x * 3;
                let low = |j: usize| src[j - row + 2] + src[j + 2] + src[j + row + 2];
                let local = low(i);
                if !(0.0..0.32).contains(&local) {
                    continue;
                }

                // Eight samples at almost equal radii. Keep the middle and
                // fine bands separate, so suppressing a patch need not erase
                // the small variations riding on it.
                let [l, r, u, d, nw, ne, sw, se] = [
                    i - 12,
                    i + 12,
                    i - 4 * row,
                    i + 4 * row,
                    i - 3 * row - 9,
                    i - 3 * row + 9,
                    i + 3 * row - 9,
                    i + 3 * row + 9,
                ]
                .map(low);
                let mean = (l + r + u + d + nw + ne + sw + se) * 0.125;
                let energy = |a: f32, b: f32| (a - mean).powi(2) + (b - mean).powi(2);
                let power = (energy(l, r) + energy(u, d) + energy(nw, se) + energy(ne, sw)) * 0.125;
                let noise = variance_scale * (0.000004 + 0.00085 * mean.max(0.));
                let mid = local - mean;
                let fine = src[i + 1] - local;

                // Structure tensor of the surrounding low-pass gradients.
                // The normalized squared eigenvalue gap approaches one for
                // a single edge. Noise in the denominator limits weak evidence.
                let (mut xx, mut xy, mut yy) = (0., 0., 0.);
                for j in [
                    i - 4 * row - 12,
                    i - 4 * row,
                    i - 4 * row + 12,
                    i - 12,
                    i + 12,
                    i + 4 * row - 12,
                    i + 4 * row,
                    i + 4 * row + 12,
                ] {
                    let gx = low(j + 6) - low(j - 6);
                    let gy = low(j + 2 * row) - low(j - 2 * row);
                    xx += gx * gx;
                    yy += gy * gy;
                    xy += gx * gy;
                }
                let trace = xx + yy;
                let strength = trace / (32. * noise);
                let coherence = ((xx - yy).powi(2) + 4. * xy * xy) / (trace + noise).powi(2);
                let supported = strength * strength / (0.48_f32.powi(2) + strength * strength);
                let texture = supported * (1. - coherence);
                let edge = supported * coherence;
                let rolloff = 1. / (1. + 0.1 * strength);

                // Compress prominent residuals on a quiet background. Let
                // weaker ones survive to avoid a sparse field of large blobs.
                let relative = mid * mid / noise;
                let weak = 1. / (1. + 0.8 * relative);
                let isolated = mid * mid / (mid * mid + 0.18 * noise);
                let fine_gate = 1. / (1. + 0.5 * fine * fine / noise);
                let dark = 1. / (1. + (mean / 0.015).powi(2));
                let shadow = 1. / (1. + (mean / 0.052).powi(2));
                let flat = (1. - supported) / (1. + 0.6 * power / noise);
                let balance =
                    (0.92 * gain * weak * fine_gate - (0.21 + 0.33 * gain) * isolated - 0.15) * mid;
                let grain = flat * (balance - (0.30 * mid + 0.06 * fine) * dark);

                // Only undo an earlier change that reinforced an existing
                // excursion. A positive projection keeps the gate continuous.
                let prior = src[i + 1] - src[i];
                let projection = (prior * (mid + fine)).max(0.);
                let halo = prior * projection / (projection + 0.05 * noise);
                let suppress = 0.70 * gain * edge * halo
                    + (0.025 + 0.14 * (1. - shadow)) * fine * fine_gate * (1. - 0.7 * coherence);
                let restore =
                    gain * 0.30 * shadow * texture * (mid + 0.38 * fine) / (1. + 0.07 * relative);
                let mut change = grain + (restore - suppress) * rolloff;
                if multiscale {
                    // V20 leaves a different residual after same-phase pooling.
                    // Restore contrast only on multi-directional structure.
                    // Keep the positive terms tied to the user's sharpening.
                    let contrast =
                        0.12 * gain * texture * shadow * (1. - coherence) * (mid + 0.95 * fine)
                            / (1. + 0.1 * relative);
                    let trim = 0.06 * edge * fine * fine_gate;
                    let residual = flat * mid * (0.34 * gain * weak * fine_gate - 0.22 * isolated);
                    change += (contrast - trim + residual) * rolloff;
                }

                // Taper the last few pixels next to the unsupported border
                // and preserve color differences and highlight headroom.
                let margin = x.min(w - 1 - x).min(y.min(h - 1 - y));
                let border = ((margin + 1 - RADIUS) as f32 * 0.25).min(1.);
                let headroom = 1. - ((peak - 0.12) / 0.24).clamp(0., 1.);
                let delta = (change * weight * border * headroom * (1. - local / 0.32))
                    .max(-p[0].min(p[1]).min(p[2]).max(0.));
                for c in p {
                    *c += delta;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn run(input: &Rgb32FImage, original: &Rgb32FImage, iso: u32, sharp: f32) -> Rgb32FImage {
        run_mode(input, original, iso, sharp, false)
    }

    fn run_mode(
        input: &Rgb32FImage,
        original: &Rgb32FImage,
        iso: u32,
        sharp: f32,
        multiscale: bool,
    ) -> Rgb32FImage {
        let mut output = input.clone();
        let mut src = original.as_raw().clone();
        for p in src.chunks_exact_mut(3) {
            p[0] = rgb_to_yc_only(p[0], p[1], p[2]).0;
            // The previous stage's two moments must never be read.
            p[1] = f32::NAN;
            p[2] = f32::NAN;
        }
        refine(&mut output, &mut src, iso, sharp, multiscale);
        output
    }

    #[test]
    fn v20_preserves_highlights_and_zero_sharpening_does_not_boost_clumps() {
        for sign in [-1., 1.] {
            let mut input = Rgb32FImage::from_pixel(41, 41, Rgb([0.025; 3]));
            input.put_pixel(12, 12, Rgb([0.6, 0.02, 0.02]));
            for y in 19..=21 {
                for x in 19..=21 {
                    input.put_pixel(x, y, Rgb([0.025 + sign * 0.002; 3]));
                }
            }
            assert_eq!(run_mode(&input, &input, 1600, 0.35, true), input);
            let out = run_mode(&input, &input, 6400, 0., true);
            assert!(out.as_raw().iter().all(|v| v.is_finite()));
            assert_eq!(out.get_pixel(12, 12), input.get_pixel(12, 12));
            let residual = (out.get_pixel(20, 20)[0] - 0.025) * sign;
            assert!((0.0..0.002).contains(&residual));
            assert_ne!(out, run(&input, &input, 6400, 0.));
        }
    }

    #[test]
    fn v19_radius_boundaries_and_low_iso() {
        for (w, h) in [(0, 5), (14, 15), (15, 14), (15, 15), (32, 17), (17, 32)] {
            let input = Rgb32FImage::from_fn(w, h, |x, y| {
                Rgb([0.028 + 0.001 * ((x * 9 + y * 5) % 7) as f32; 3])
            });
            assert_eq!(run(&input, &input, 1600, 0.35), input);
            let out = run(&input, &input, 6400, 0.35);
            assert!(out.as_raw().iter().all(|v| v.is_finite()));
            for (x, y, p) in out.enumerate_pixels() {
                if x.min(y).min(w - 1 - x).min(h - 1 - y) < 7 {
                    assert_eq!(p, input.get_pixel(x, y));
                }
            }
            assert_eq!(input == out, w < 15 || h < 15);
        }
    }

    #[test]
    fn v19_stable_planes_and_out_of_gamut_samples() {
        let mut input = Rgb32FImage::from_fn(56, 57, |x, y| {
            let y = 0.005 + 0.00025 * (x + y) as f32;
            Rgb([y + 0.005, y, y - 0.002])
        });
        let out = run(&input, &input, 6400, 0.35);
        for (&a, &b) in out.as_raw().iter().zip(input.as_raw()) {
            assert!((a - b).abs() < 1e-7);
        }
        input.put_pixel(12, 12, Rgb([0.36, 0.03, 0.05]));
        input.put_pixel(24, 12, Rgb([0.04, 1.62, 0.02]));
        input.put_pixel(35, 29, Rgb([0.065, 0.027, -0.003]));
        let out = run(&input, &input, 6400, 0.35);
        for x in [12, 24] {
            assert_eq!(out.get_pixel(x, 12), input.get_pixel(x, 12))
        }
        for (a, b) in input.pixels().zip(out.pixels()) {
            assert!((b[0] - b[1] - (a[0] - a[1])).abs() < 1e-7);
            assert!((b[2] - b[1] - (a[2] - a[1])).abs() < 1e-7);
            for c in 0..3 {
                assert!(b[c] >= a[c].min(0.));
            }
        }
    }

    #[test]
    fn v19_attenuates_a_clump_without_boosting_weak_residuals_at_zero_sharpening() {
        for sign in [1., -1.] {
            for amplitude in [0.001, 0.007] {
                let mut input = Rgb32FImage::from_pixel(39, 39, Rgb([0.028; 3]));
                for y in 18..=20 {
                    for x in 18..=20 {
                        input.put_pixel(x, y, Rgb([0.028 + sign * amplitude; 3]));
                    }
                }
                let residual =
                    |sharp| (run(&input, &input, 6400, sharp).get_pixel(19, 19)[0] - 0.028) * sign;
                assert!((0.0..amplitude).contains(&residual(0.)));
                if amplitude > 0.005 {
                    assert!((0.0..amplitude).contains(&residual(0.35)));
                }
            }
        }
    }

    #[test]
    fn v19_reduces_existing_overshoot_on_both_sides_of_an_edge() {
        for horizontal in [false, true] {
            let position = |x, y| if horizontal { y } else { x };
            let original = Rgb32FImage::from_fn(48, 48, |x, y| {
                Rgb([if position(x, y) < 24 { 0.025 } else { 0.052 }; 3])
            });
            let mut input = original.clone();
            for (x, y, p) in input.enumerate_pixels_mut() {
                let bias = match position(x, y) {
                    23 => -0.005,
                    24 => 0.005,
                    _ => 0.,
                };
                for c in &mut p.0 {
                    *c += bias;
                }
            }
            let output = run(&input, &original, 6400, 0.35);
            for (x, y, p) in output.enumerate_pixels() {
                if !(12..36).contains(&x) || !(12..36).contains(&y) {
                    continue;
                }
                let value = original.get_pixel(x, y)[1];
                if (23..=24).contains(&position(x, y)) {
                    assert!((p[1] - value).abs() < 0.005);
                }
            }
        }
    }
}
