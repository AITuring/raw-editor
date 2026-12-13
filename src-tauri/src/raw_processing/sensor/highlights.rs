//! V16. Estimate saturation in sensor space using chromaticity from the
//! unclipped rim of the same reflection. Preserve the target's local shading.
use super::{recover, recovery_weight, roll_specular, smooth_unit};
use rayon::prelude::*;

type Rgb = [f32; 3];

const BAND: usize = 128;
const RADIUS: usize = 32;
const SCALES: [usize; 10] = [1, 2, 3, 4, 6, 8, 12, 16, 24, RADIUS];

// Keep an unmodified overlap between bands. Demosaiced f32 input is too
// large to copy for the whole frame. The scratch space is at most 192 rows.
pub(super) fn apply(pixels: &mut [Rgb], width: usize, wb: Rgb, map: impl Fn(Rgb) -> Rgb + Sync) {
    if width == 0 || pixels.is_empty() {
        return;
    }
    let height = pixels.len() / width;
    let mut src = Vec::with_capacity(width * height.min(BAND + 2 * RADIUS));
    for y in (0..height).step_by(BAND) {
        let end = (y + BAND).min(height);
        let overlap = RADIUS.min(y);
        if overlap != 0 {
            let start = src.len() - width * (overlap + RADIUS.min(height - y));
            src.copy_within(start.., 0);
            src.truncate(width * (overlap + RADIUS.min(height - y)));
        }
        let copied = src.len() / width - overlap;
        src.extend_from_slice(&pixels[(y + copied) * width..(end + RADIUS).min(height) * width]);
        let input = &src[..];
        pixels[y * width..end * width]
            .par_chunks_mut(width)
            .enumerate()
            .for_each(|(row, out)| {
                for (x, p) in out.iter_mut().enumerate() {
                    let base = recover(*p, wb);
                    let peak = p[0].max(p[1]).max(p[2]);
                    let balanced = if peak > 0.94 && p[0].min(p[1]).min(p[2]) < 0.94 {
                        propagate(input, width, x, row + overlap, *p, wb, base)
                    } else {
                        base
                    };
                    *p = map(roll_specular(*p, balanced, wb[1]));
                }
            });
    }
}

// Each direction stops at the first reliable rim. Do not search past a
// shadow or differently colored object for a better-fitting distant donor.
fn propagate(src: &[Rgb], width: usize, x: usize, y: usize, p: Rgb, wb: Rgb, base: Rgb) -> Rgb {
    let height = src.len() / width;
    let reliable = p.map(|v| smooth_unit((0.94 - v) / 0.12));
    let gains: Rgb = std::array::from_fn(|c| reliable[c] * wb[c]);
    let anchor: Rgb = std::array::from_fn(|c| gains[c] * p[c]);
    let energy = dot(anchor, anchor);
    let support = smooth_unit((energy / (wb[1] * wb[1]) - 0.04) / 0.12);
    if support == 0. {
        return base;
    }
    let mut sum = [0.; 3];
    let mut square = [0.; 3];
    let mut mass = 0.;
    for (dx, dy) in [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ] {
        let mut inner = 0.;
        let mut inner_peak = p[0].max(p[1]).max(p[2]);
        for d in SCALES {
            let xx = x.wrapping_add_signed(dx * d as isize);
            let yy = y.wrapping_add_signed(dy * d as isize);
            if xx >= width || yy >= height {
                break;
            }
            let q = src[yy * width + xx];
            let peak = q[0].max(q[1]).max(q[2]);
            if peak >= 0.94 {
                // Do not carry a hue across a completely blown-out core.
                if q[0].min(q[1]).min(q[2]) >= 0.94 {
                    break;
                }
                inner = d as f32;
                inner_peak = peak;
                continue;
            }
            if peak < 0.28 {
                break;
            }
            // Fit brightness only on the target channels still measured.
            // Predict the missing channels from the same exposure ratio.
            let guide: Rgb = std::array::from_fn(|c| gains[c] * q[c]);
            let ratio = dot(anchor, guide) / dot(guide, guide).max(1e-8);
            if !(1.0..3.4).contains(&ratio) {
                break;
            }
            let predicted = q.map(|v| v * ratio);
            let residual: Rgb = std::array::from_fn(|c| gains[c] * (p[c] - predicted[c]));
            let agreement = smooth_unit(1. - dot(residual, residual) / (0.015 * energy));
            let demand = (0..3)
                .map(|c| (p[c] - predicted[c]) * recovery_weight(p[c]))
                .fold(0., f32::max);
            // Interpolate the first crossing. Taper support to zero at the
            // last scale to avoid concentric steps in broad metal gradients.
            let edge = inner + (d as f32 - inner) * (inner_peak - 0.94) / (inner_peak - peak);
            let weight = agreement
                * smooth_unit((RADIUS as f32 - edge) / 20.)
                * smooth_unit(1. - demand / 0.10)
                * smooth_unit((3.4 - ratio) / 0.8)
                * smooth_unit((peak - 0.28) / 0.24);
            for c in 0..3 {
                sum[c] += weight * predicted[c];
                square[c] += weight * predicted[c] * predicted[c];
            }
            mass += weight;
            break;
        }
    }
    if mass < 0.25 {
        return base;
    }
    let confidence = support * smooth_unit((mass - 0.25) / 2.5);
    std::array::from_fn(|c| {
        if p[c] <= 0.94 {
            return base[c];
        }
        let mean = sum[c] / mass;
        let variance = (square[c] / mass - mean * mean).max(0.);
        let trust = confidence * smooth_unit(1. - variance / (0.03 * mean * mean + 1e-8));
        let estimate = (mean.max(p[c]) * wb[c]).min(base[c] * 1.8);
        base[c] + trust * recovery_weight(p[c]) * (estimate - base[c])
    })
}

#[inline]
fn dot(a: Rgb, b: Rgb) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::super::{calibrate, reconstruct};
    use super::*;

    fn render(mut input: Vec<Rgb>, width: usize, wb: Rgb, version: u32, fast: bool) -> Vec<Rgb> {
        calibrate(&mut input, width, wb, version, fast, |p| p);
        input
    }

    #[test]
    fn v16_restores_color_and_gradients_at_multiple_highlight_widths() {
        // Clip a linear warm reflection only after making the ground truth.
        // Compare after the same highlight shoulder as the normal pipeline.
        let wb = [1.75, 1., 2.93];
        for sigma in [2.0, 6.0, 12.0, 20.0] {
            let mut truth = Vec::new();
            let mut clipped = Vec::new();
            for i in -64..=64 {
                let x = i as f32 / sigma;
                let intensity = 0.35 + 1.12 * (-0.5 * x * x).exp();
                let raw = [intensity * 0.52, intensity, intensity * 0.28];
                truth.push(roll_specular(
                    raw,
                    [raw[0] * wb[0], raw[1], raw[2] * wb[2]],
                    wb[1],
                ));
                clipped.push(raw.map(|v| v.min(1.)));
            }
            let stripe = clipped.repeat(2 * RADIUS + 1);
            let old = render(stripe.clone(), 129, wb, 15, false);
            let new = render(stripe, 129, wb, 16, false);
            let measure = |image: &[Rgb]| {
                let mut previous = [0.; 3];
                let mut error = 0.;
                let mut gradient = 0.;
                for (rgb, target) in image[129 * RADIUS..].iter().zip(&truth) {
                    for c in 0..3 {
                        let diff = rgb[c] - target[c];
                        error += diff * diff;
                        gradient += (previous[c] - diff).powi(2);
                        previous[c] = diff;
                    }
                }
                (error.sqrt(), gradient.sqrt())
            };
            let (a, b) = (measure(&old), measure(&new));
            eprintln!("sigma {sigma}: {a:?} -> {b:?}");
            assert!(b.0 < a.0 * 0.60 && b.1 < a.1 * 0.85, "{sigma}: {a:?} {b:?}");
        }
    }

    #[test]
    fn v16_keeps_neutral_ramps_and_fully_clipped_cores() {
        for wb in [[1.75, 1., 2.93], [2.4, 1., 1.5], [1.; 3]] {
            let input: Vec<_> = (0..=500)
                .map(|i| wb.map(|g| (i as f32 / (128. * g)).min(1.)))
                .collect();
            let out = render(input.clone(), input.len(), wb, 16, false);
            for (&raw, rgb) in input.iter().zip(out) {
                let old = reconstruct(raw, wb, 15);
                for c in 0..3 {
                    assert!(
                        (rgb[c] - old[c]).abs() < 1e-5,
                        "{wb:?} {raw:?} {rgb:?} {old:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn v16_rejects_cross_edge_color_and_keeps_legacy_fast_decodes() {
        let wb = [1.8, 1., 2.4];
        let target = [0.58, 1., 0.29];
        for border in [[0.08; 3], [0.2, 0.80, 0.60]] {
            let mut input = vec![[0.36, 0.9, 0.18]; 17 * 17];
            for y in 7..=9 {
                for x in 7..=9 {
                    input[y * 17 + x] = border;
                }
            }
            input[8 * 17 + 8] = target;
            let new = render(input.clone(), 17, wb, 16, false);
            let old: Vec<_> = input.iter().map(|p| reconstruct(*p, wb, 15)).collect();
            assert_eq!(new, old);
            assert_eq!(render(input.clone(), 17, wb, 15, false), old);
            assert_eq!(render(input, 17, wb, 16, true), old);
        }
    }

    #[test]
    fn v16_transposing_across_band_boundaries_is_continuous() {
        let wb = [1.8, 1., 2.4];
        for height in [
            1,
            BAND - 1,
            BAND,
            BAND + 1,
            BAND + RADIUS - 1,
            BAND * 2 + 13,
        ] {
            let input: Vec<_> = (0..height)
                .map(|i| {
                    let distance = (i % BAND).min(BAND - i % BAND);
                    let v = 1.4 - (distance as f32 * 0.05).min(0.9);
                    [0.48 * v, v.min(1.), 0.24 * v]
                })
                .collect();
            let row = render(input.clone(), height, wb, 16, false);
            let column = render(input, 1, wb, 16, false);
            assert_eq!(row, column);
        }
    }

    // Only a diagnostic for the bright part of the Basic shoulder. Keep the
    // sensor measurement separate from this approximation of an SDR display.
    fn display(rgb: Rgb) -> Rgb {
        let x = rgb.map(|v| v.min(2.5) * 2.);
        let peak = x[0].max(x[1]).max(x[2]);
        let shoulder = 0.38 + (peak - 0.38) / (1. + (peak - 0.38) / 0.60);
        x.map(|v| {
            let val = v * shoulder / peak;
            let g = (1.055 * val.powf(1. / 2.4) - 0.055).max(0.).powf(1. / 1.1);
            (0.25 * g + 0.75 * smooth_unit(g)) * 255.
        })
    }

    #[test]
    fn v16_noisy_slanted_reflections() {
        let (width, height) = (241, 121);
        let mut state = 3719_u32;
        let mut noise = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state as f32 / 2147483648. - 1.) * 1.732
        };
        let mut gradient_wins = 0;
        for sigma in [4., 10., 19., 32., 56.] {
            for stddev in [0., 0.01, 0.025] {
                // For both versions: linear value, linear first difference,
                // display value, display first difference.
                let mut sums = [[0_f64; 4]; 2];
                let mut count = 0;
                for wb in [[1.75, 1., 2.93], [2.25, 1., 1.56]] {
                    for tint in [
                        [0.52, 1., 0.28],
                        [0.78, 1., 0.31],
                        [1., 0.86, 0.39],
                        [0.36, 0.75, 1.],
                        [0.45, 1., 0.55],
                    ] {
                        let mut truth = Vec::with_capacity(width * height);
                        let mut input = Vec::with_capacity(width * height);
                        for i in 0..width * height {
                            let x = (i % width) as f32 - 120.;
                            let y = (i / width) as f32 - 60.;
                            let d = (x + y * 0.31) / sigma;
                            let amp = 0.20 + 1.27 * (-0.5 * d * d).exp();
                            let rgb = [
                                amp * tint[0] * (1. + 0.05 * (d * 0.36).sin()),
                                amp * tint[1],
                                amp * tint[2] * (1. + 0.08 * (y * 0.2).cos()),
                            ];
                            let balanced = std::array::from_fn(|c| rgb[c] * wb[c]);
                            truth.push(roll_specular(rgb, balanced, 1.));
                            input
                                .push(rgb.map(|v| (v + v.sqrt() * stddev * noise()).clamp(0., 1.)));
                        }
                        for (version, sum) in [15, 16].into_iter().zip(&mut sums) {
                            let result = render(input.clone(), width, wb, version, false);
                            let mut previous = [[0.; 3]; 2];
                            for (i, (p, q)) in result.into_iter().zip(&truth).enumerate() {
                                let visible = i % width != 0 && input[i].iter().any(|v| *v >= 0.94);
                                if visible && version == 15 {
                                    count += 3;
                                }
                                for (k, (a, b)) in
                                    [(p, *q), (display(p), display(*q))].into_iter().enumerate()
                                {
                                    for c in 0..3 {
                                        let diff = a[c] - b[c];
                                        if visible {
                                            sum[2 * k] += diff.powi(2) as f64;
                                            sum[2 * k + 1] +=
                                                (diff - previous[k][c]).powi(2) as f64;
                                        }
                                        previous[k][c] = diff;
                                    }
                                }
                            }
                        }
                    }
                }
                let [old, new] = sums.map(|s| s.map(|n| (n / count as f64).sqrt()));
                println!("reflection sigma={sigma} noise={stddev} RMSE {old:?} -> {new:?}");
                assert!(new[0] < old[0] && new[2] < old[2]);
                // Fine-scale noise can be amplified despite lower RGB error.
                assert!(new[3] < old[3] * 1.02);
                gradient_wins += usize::from(new[3] < old[3]);
            }
        }
        assert!(gradient_wins >= 12);
    }
}
