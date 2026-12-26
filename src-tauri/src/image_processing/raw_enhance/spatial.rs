//! High-ISO luminance refinement after the V18 denoising and detail stages.
//! The surrounding gradients distinguish an edge from multi-directional
//! texture. Exclude the center so an isolated clump cannot support itself.
use super::rgb_to_yc_only;
use image::Rgb32FImage;
use rayon::prelude::*;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum V27Ablation {
    Baseline,
    LegacyGenericPrior,
    FixedNoiseRatio(f32),
    UnclampedProfile,
    NoDirectionalRecovery,
    NoCoarseOvershoot,
    FixedNoiseAndNoDirection(f32),
}

#[cfg(test)]
std::thread_local! {
    static V27_ABLATION: std::cell::Cell<V27Ablation> = const { std::cell::Cell::new(V27Ablation::Baseline) };
    static LAST_PROFILE_DIAG: std::cell::RefCell<([f32; 7], [f32; 7])> = const { std::cell::RefCell::new(([0.; 7], [0.; 7])) };
}

#[cfg(test)]
pub(crate) fn set_v27_ablation(mode: V27Ablation) {
    V27_ABLATION.with(|cell| cell.set(mode));
}

#[cfg(test)]
pub(crate) fn last_profile_diag() -> ([f32; 7], [f32; 7]) {
    LAST_PROFILE_DIAG.with(|cell| *cell.borrow())
}

// Gradient centers at ±4, centered differences at ±2 and a 3x3 box.
const RADIUS: usize = 7;

// Compare two center-free rings of the low-pass image. Opposite differences
// respond to steps. Opposite sums cancel a ramp and measure the orientation
// of lines, including a line whose center gradient vanishes. The diagonal
// component distinguishes the two oblique directions.
#[derive(Clone, Copy)]
struct DirectionalSupport {
    edge: f32,
    ridge: f32,
}

fn directional_support(near: [f32; 8], far: [f32; 8], variance: f32) -> DirectionalSupport {
    let features = |[l, r, u, d, nw, ne, sw, se]: [f32; 8]| {
        (
            [r - l, d - u],
            [(l + r - u - d) * 0.25, (nw + se - ne - sw) * 0.25],
        )
    };
    let (grad, line) = features(near);
    let (outer_grad, outer_line) = features(far);
    // Positive normalized correlation, penalizing both changes of direction
    // and unequal magnitudes. Smaller ring contrasts need a lower noise floor.
    let agreement = |[x, y]: [f32; 2], [u, v]: [f32; 2], floor: f32| {
        2. * (x * u + y * v).max(0.) / (x * x + y * y + u * u + v * v + floor)
    };
    DirectionalSupport {
        edge: agreement(grad, outer_grad, variance),
        ridge: agreement(line, outer_line, 0.15 * variance),
    }
}

// Project the change of gradient onto the inner gradient. A flat
// center, a steady ramp or an outward-growing gradient scores zero.
fn gradient_turn([x, y]: [f32; 2], [u, v]: [f32; 2], variance: f32) -> f32 {
    let dot = x * u + y * v;
    let inner = x * x + y * y;
    let outer = u * u + v * v;
    (inner - dot).max(0.) / (inner + outer + variance)
}

// Ring power sees ridges even when the gradient vanishes on their axis.
// The surrounding gradients also catch edges between ring samples. Both
// terms exclude the center and use the same local noise variance.
fn shadow_noise_weight(ring_power: f32, gradient_power: f32, variance: f32) -> f32 {
    let structure = (ring_power + gradient_power) / variance;
    1. / (1. + (structure / 3.).powi(4))
}

// Compare the incoming and original luminance planes in the same strip.
// A pixel can lose fine contrast while the wider neighborhood gains it.
// Separate the change at one pixel from the change across the 4px ring.
struct ContrastChange {
    fine: f32,
    coarse: f32,
}

fn contrast_change(src: &[f32], i: usize, row: usize) -> ContrastChange {
    let delta = |k: usize| src[k + 1] - src[k];
    let cross = |dx, dy| (delta(i - dx) + delta(i + dx) + delta(i - dy) + delta(i + dy)) * 0.25;
    let near = cross(3, row);
    let center = (delta(i)
        + 4. * near
        + delta(i - row - 3)
        + delta(i + row - 3)
        + delta(i - row + 3)
        + delta(i + row + 3))
        / 9.;
    ContrastChange {
        fine: delta(i) - near,
        coarse: center - cross(12, 4 * row),
    }
}

impl ContrastChange {
    // A change opposite to the remaining contrast has already attenuated
    // the structure. Do not suppress it again.
    fn excess(&self, mid: f32, variance: f32) -> f32 {
        let projection = (self.coarse * mid).max(0.);
        self.coarse * projection / (projection + 0.04 * variance)
    }
}

// Only the part of the middle band beyond two local noise standard
// deviations contributes. Keep the correction continuous at the cutoff.
fn isolated_peak(mid: f32, variance: f32) -> f32 {
    let power = mid * mid;
    mid * (power - 4. * variance).max(0.) / (power + variance)
}

// A broad spot falls off on every ray, unlike an extended stroke,
// where at least the tangent stays level. Keep the weakest shared
// slope and reject a center residual with the opposite polarity.
fn radial_peak(inner: [f32; 8], outer: [f32; 8], mid: f32, variance: f32) -> f32 {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for (near, far) in inner.into_iter().zip(outer) {
        let slope = near - far;
        lo = lo.min(slope);
        hi = hi.max(slope);
    }
    let common = lo.max(0.) + hi.min(0.);
    let matched = (common * mid).max(0.);
    common * matched / (matched + 0.10 * variance)
}

// Compare cross-sections of a stroke on both sides of the current pixel.
// Along the tangent, sample at one and two strides. Across it, subtract
// the mean of the flanks so that even a sloping background cancels out.
// No sample in this decision includes the center, even after the 3x3 blur.
fn stroke_correction(
    sample: impl Fn(isize) -> f32,
    row: isize,
    local: f32,
    variance: f32,
    gain: f32,
) -> f32 {
    let mut detail = 0.;
    let mut along = 0.;
    // Strides are in interleaved floats. The farthest axial tap is
    // 6 pixels from the center, and the diagonal also stays within ±6.
    for (tangent, normal) in [
        (3 * row, 9),
        (9, 3 * row),
        (2 * row - 6, 2 * row + 6),
        (2 * row + 6, 2 * row - 6),
    ] {
        let section = |t| {
            let center = sample(t);
            (
                center,
                center - 0.5 * (sample(t - normal) + sample(t + normal)),
            )
        };
        let (left, a) = section(-tangent);
        let (right, b) = section(tangent);
        let (_, c) = section(-2 * tangent);
        let (_, d) = section(2 * tangent);
        let near = a + b;
        let far = c + d;
        // Reject one-sided strokes and contrast reversals across scales.
        let paired = 2. * (a * b).max(0.) / (a * a + b * b + 0.3 * variance);
        let power = near * near + far * far;
        let repeated = 2. * (near * far).max(0.) / (power + 0.5 * variance);
        // A visible stroke may already be over-sharpened. Concentrate the
        // correction near the noise floor instead of reinforcing it again.
        let weight = repeated * paired / (1. + 0.2 * power / variance);
        // A broad stroke also falls away from its axis beyond the
        // first pair of flanks. Require the same polarity as the
        // repeated cross-sections. Ramps and isolated peaks give no vote.
        let flanks = |d: isize| 0.5 * (sample(-d) + sample(d));
        let falloff = flanks(normal) - flanks(2 * normal);
        let agreement =
            2. * (near * falloff).max(0.) / (near * near + falloff * falloff + 0.2 * variance);
        detail += weight * 0.06 * near * agreement;
        detail += 0.5 * weight * (0.013 * near + 0.040 * far);
        along += weight * (0.5 * (left + right) - local);
    }
    gain * detail + 0.049 * along
}

pub(super) fn refine(
    buffer: &mut Rgb32FImage,
    bands: &mut super::bands::Guide,
    original: &[f32],
    iso: u32,
    sharpening: f32,
    version: u32,
    noise_prior: Option<super::SensorNoisePrior>,
) {
    let (w, h) = (buffer.width() as usize, buffer.height() as usize);
    if w <= 2 * RADIUS || h <= 2 * RADIUS || iso <= 1600 {
        return;
    }
    let weight = (iso as f32 / 1600.).log2().min(1.);
    // Estimate once for the whole frame, never separately for each strip.
    let variance_scale = (iso as f32 / 6400.).min(2.) * (1. - 0.24 * weight);
    #[cfg(test)]
    let ablation = V27_ABLATION.with(|cell| cell.get());
    #[cfg(test)]
    let (profile, v27_profile) = {
        let base = (version >= 23)
            .then(|| super::adaptive::Profile::estimate(original, w, variance_scale));
        let v27 = (version >= 27).then(|| {
            let calibrated = if matches!(ablation, V27Ablation::LegacyGenericPrior) {
                super::adaptive::Profile::estimate(original, w, variance_scale)
            } else {
                super::adaptive::Profile::estimate_with_prior(
                    original,
                    w,
                    variance_scale,
                    weight,
                    noise_prior.unwrap_or(super::SensorNoisePrior::GENERIC),
                )
            };
            let (unclamped, raw_powers) =
                super::adaptive::Profile::estimate_unclamped(original, w, variance_scale);
            LAST_PROFILE_DIAG.with(|cell| *cell.borrow_mut() = (calibrated.0, raw_powers));
            if matches!(ablation, V27Ablation::UnclampedProfile) {
                unclamped
            } else {
                calibrated
            }
        });
        let base = if matches!(ablation, V27Ablation::UnclampedProfile) && version >= 27 {
            v27.as_ref().map(|p| super::adaptive::Profile(p.0))
        } else {
            base
        };
        (base, v27)
    };
    #[cfg(not(test))]
    let profile =
        (version >= 23).then(|| super::adaptive::Profile::estimate(original, w, variance_scale));
    #[cfg(not(test))]
    let v27_profile = (version >= 27).then(|| {
        super::adaptive::Profile::estimate_with_prior(
            original,
            w,
            variance_scale,
            weight,
            noise_prior.unwrap_or(super::SensorNoisePrior::GENERIC),
        )
    });
    let row = 3 * w;
    let mut low_pass = Vec::new();
    // Keep experimental recipes on their CPU reference until their filters stabilize.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut detail = {
        #[cfg(test)]
        let use_metal = ablation == V27Ablation::Baseline;
        #[cfg(not(test))]
        let use_metal = true;
        use_metal.then(|| {
            super::metal::Detail::new(
                version,
                iso,
                sharpening,
                profile.as_ref(),
                v27_profile.as_ref(),
            )
        })
    };
    // Include the three extra rows needed for the border taper.
    bands.visit(
        buffer,
        RADIUS + 3,
        |src, rgb, offset| {
            src.par_chunks_exact_mut(row)
                .zip(rgb.par_chunks_exact(row))
                .enumerate()
                .for_each(|(y, (dst, line))| {
                    for (x, (d, p)) in dst
                        .chunks_exact_mut(3)
                        .zip(line.chunks_exact(3))
                        .enumerate()
                    {
                        d[0] = original[offset + y * w + x];
                        d[1] = rgb_to_yc_only(p[0], p[1], p[2]).0;
                    }
                    for x in 1..w - 1 {
                        let i = x * 3;
                        dst[i + 2] = (dst[i - 2] + dst[i + 1] + dst[i + 4]) / 9.;
                    }
                });
        },
        |rows, first, src| {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if let Some(detail) = detail.as_mut()
                && detail.apply(src, rows, w, first)
            {
                return;
            }
            // The directional pass revisits the same 3x3 means across
            // tangents and scales. Cache one scalar per pixel in this
            // strip only. Older versions need no additional storage.
            if version >= 27 {
                cache_low_pass(src, w, &mut low_pass);
                refine_band(
                    rows,
                    w,
                    first,
                    src,
                    iso,
                    sharpening,
                    version,
                    profile.as_ref(),
                    v27_profile.as_ref(),
                    |j| low_pass[j / 3],
                    #[cfg(test)]
                    ablation,
                );
            } else {
                refine_band(
                    rows,
                    w,
                    first,
                    src,
                    iso,
                    sharpening,
                    version,
                    profile.as_ref(),
                    None,
                    |j| src[j - row + 2] + src[j + 2] + src[j + row + 2],
                    #[cfg(test)]
                    ablation,
                );
            }
        },
    );
}

fn cache_low_pass(src: &[f32], w: usize, means: &mut Vec<f32>) {
    let row = 3 * w;
    let len = src.len() / 3;
    // The first strip has no top halo. Avoid doubling its allocation
    // just to accommodate those few extra rows on the next strip.
    means.reserve_exact(len.saturating_sub(means.len()));
    means.resize(len, 0.);
    // Only the interior is read. The first and last rows lack a
    // vertical neighbor and are outside the stencil's valid range.
    means[w..len - w]
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, line)| {
            let rows = &src[y * row..(y + 3) * row];
            for (x, value) in line.iter_mut().enumerate() {
                let j = x * 3 + 2;
                *value = rows[j] + rows[row + j] + rows[2 * row + j];
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn refine_band(
    buffer: &mut [f32],
    w: usize,
    first: usize,
    src: &[f32],
    iso: u32,
    sharpening: f32,
    version: u32,
    profile: Option<&super::adaptive::Profile>,
    v27_profile: Option<&super::adaptive::Profile>,
    low: impl Fn(usize) -> f32 + Sync + Copy,
    #[cfg(test)] ablation: V27Ablation,
) {
    let row = 3 * w;
    let h = src.len() / row;
    let weight = (iso as f32 / 1600.).log2().min(1.);
    let variance_scale = (iso as f32 / 6400.).min(2.) * (1. - 0.24 * weight);
    let faint_weight = (iso as f32 / 3200.).log2().clamp(0., 1.);
    let gain = (sharpening / 0.35).clamp(0., 1.);
    buffer
        .par_chunks_exact_mut(row)
        .enumerate()
        .for_each(|(y, line)| {
            let y = first + y;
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
                if version >= 20 {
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
                if version >= 22 {
                    // Undo only the part reinforced by the previous pass.
                    // Require both a strong gradient and a consistent direction,
                    // tapering at very high contrast (e.g. a specular boundary).
                    let directional = edge * coherence * strength / (strength + 3.);
                    change -= 0.45 * gain * directional * halo / (1. + power / 0.0025);

                    // Shrink the remaining noise on quiet patches. Include the
                    // proposed correction in the residual so a mid-band clump
                    // already suppressed above isn't subtracted twice.
                    change -= 0.13 * flat * fine_gate * (fine + 0.35 * (mid + change));
                }
                if let Some(profile) = profile {
                    // Both the outer ring and surrounding gradients must carry
                    // signal. A noisy center alone must never trigger a boost.
                    #[cfg(test)]
                    let noise_ratio = match ablation {
                        V27Ablation::FixedNoiseRatio(r)
                        | V27Ablation::FixedNoiseAndNoDirection(r) => r,
                        _ => profile.relative(mean),
                    };
                    #[cfg(not(test))]
                    let noise_ratio = profile.relative(mean);
                    let variance = noise * noise_ratio;
                    let power_ratio = power / variance;
                    let support = strength / (strength + 0.5 * noise_ratio);
                    let texture_gain = shadow
                        * support
                        * (1. - coherence)
                        * (1. - 0.55 * coherence)
                        * (power_ratio / (power_ratio + 1.2))
                        / (1. + strength * 0.15 + mid * mid / variance * 0.22);
                    let quiet = flat * noise_ratio.sqrt() / (1. + power_ratio);
                    // Keep the sharpening control independent of the noise floor.
                    // Taper fine-band suppression in low-contrast shadows.
                    change += 0.44 * gain * texture_gain * (mid + 0.5 * fine)
                        - 0.10 * quiet * (mid + fine * fine_gate)
                        - 0.16 * (1. - shadow * shadow) * (fine * fine_gate + 0.45 * gain * halo);
                    // At higher ISO a faint pattern may fall below the outer
                    // ring's noise floor. Compare two rings without including
                    // the center pixel, tapering for isolated excursions.
                    if faint_weight > 0. || version >= 24 {
                        let [left, right, top, bottom] =
                            [i - 6, i + 6, i - 2 * row, i + 2 * row].map(low);
                        let near = (left + right + top + bottom) * 0.25;
                        let inner_band = near - mean;
                        change += 0.38 * flat * weak / (1. + 2. * relative)
                            * gain
                            * shadow
                            * inner_band
                            * faint_weight;

                        if version >= 24 {
                            // Preserve weak, spatially supported variation while
                            // compressing stronger deviations on quiet patches.
                            let inner_band_power = inner_band * inner_band / variance;
                            let quiet_patch = flat * (1. - coherence);
                            // Deep blacks have very little signal. Limit isolated
                            // excursions before restoring the surrounding band.
                            let mut black_weight =
                                0.38 * quiet_patch / (1. + (mean / 0.009).powi(8));
                            let mut fine_weight = 0.16;
                            if version >= 25 {
                                // Extend the near-black roll-off to the next shadow
                                // band. Keep fine-grain shrinkage off directed edges.
                                black_weight += 0.50 * quiet_patch / (1. + (mean / 0.011).powi(8));
                                fine_weight = 0.40;
                            }
                            change -= black_weight * mid * isolated;
                            let grain_balance = quiet_patch
                                * (gain
                                    * (0.5 + 0.17 * faint_weight + 0.25 * dark.powi(4))
                                    * inner_band
                                    / (1. + 12. * inner_band_power)
                                    - 0.08 * mid
                                    - fine_weight * fine * fine_gate);
                            // Apply the second derivative along the contour.
                            // The rotated structure tensor gives more weight to
                            // the tangent than the normal. Use the immutable
                            // input to this pass, including for diagonal samples.
                            let luma = |j: usize| src[j + 1];
                            let horiz = 0.5 * (luma(i - 6) + luma(i + 6)) - src[i + 1];
                            let vert = 0.5 * (luma(i - 2 * row) + luma(i + 2 * row)) - src[i + 1];
                            let diag = 0.25
                                * (luma(i - 2 * row - 6) + luma(i + 2 * row + 6)
                                    - luma(i + 2 * row - 6)
                                    - luma(i - 2 * row + 6));
                            let tangent = (yy * horiz + xx * vert - xy * diag) / (trace + noise);
                            let oriented = coherence * strength
                                / (strength + 0.12)
                                / (1. + power_ratio * 0.16);
                            // Protect low-contrast contours and limit sharpening
                            // already applied to the bright and dark sides.
                            let along_edge = 0.3
                                * oriented
                                * (tangent
                                    + gain * (0.7 * mid / (1. + 0.5 * power_ratio) - 1.4 * halo))
                                / (1. + relative);
                            let detail = gain
                                * mid
                                * (0.16 * texture_gain
                                    + 0.5 * dark.powi(4) * support
                                        / (1. + relative + power_ratio * 0.2));
                            change += grain_balance + along_edge + detail;
                            if version >= 25 {
                                // A single large excursion should not dominate a
                                // quiet patch. Rebalance the middle band around
                                // the noise floor, recovering faint high-ISO
                                // variation only from the center-free rings.
                                let balance = 0.22 * mid * (gain * weak - isolated);
                                let faint = 0.45 * faint_weight * gain * shadow * inner_band
                                    / (1. + 12. * inner_band_power);
                                // Require a consistent normal for extra contrast.
                                // Cap it as either the center or surrounding ring
                                // gets stronger, and undo prior edge overshoot.
                                let contour = 0.42 * oriented * coherence * mid
                                    / (1. + relative + power_ratio);
                                change += flat * (balance + faint)
                                    + gain * (contour - 0.06 * edge * halo)
                                    + 0.30 * detail;
                                if version >= 26 {
                                    let inner = [
                                        left,
                                        right,
                                        top,
                                        bottom,
                                        low(i - 2 * row - 6),
                                        low(i - 2 * row + 6),
                                        low(i + 2 * row - 6),
                                        low(i + 2 * row + 6),
                                    ];
                                    let outer = [l, r, u, d, nw, ne, sw, se];
                                    let dir = directional_support(inner, outer, variance);

                                    // Only return detail lost across both luma passes.
                                    // A single bright center cannot establish a ridge.
                                    let applied = prior + change;
                                    let loss = (-mid * applied).max(0.);
                                    let restore = -applied * loss / (loss + 0.04 * variance);
                                    let alignment = coherence
                                        + 0.30 * (1. - coherence) * (1. - dark) * faint_weight;
                                    let line = 0.9 * dir.ridge * restore * alignment;
                                    // Crossing strokes can have a weak dominant axis.
                                    // Require independent support from the outer gradients.
                                    let weave = 0.01
                                        * shadow
                                        * (1. - coherence)
                                        * dir.ridge
                                        * mid
                                        * strength
                                        / (strength + 0.3);
                                    let overshoot = 0.04 * coherence * dir.edge * halo;

                                    // Separate grain from broad excursions. Only shrink
                                    // the residual after V25, not a second copy of the
                                    // original excursion. Keep the final polarity guard.
                                    let unsupported = flat * (1. - dir.ridge) * (1. - dir.edge);
                                    let residual = mid + fine + change;
                                    let grain = 0.22 * fine * fine_gate * weak;
                                    let clump = 0.12 * residual * dark.powi(4)
                                        + 0.1 * mid * (isolated - gain * weak);
                                    change += gain * (line + weave - overshoot)
                                        - unsupported * (grain + clump);
                                    if version >= 27 {
                                        #[cfg(test)]
                                        let v27_ratio = match ablation {
                                            V27Ablation::FixedNoiseRatio(r)
                                            | V27Ablation::FixedNoiseAndNoDirection(r) => r,
                                            _ => v27_profile
                                                .map_or(noise_ratio, |p| p.relative(mean)),
                                        };
                                        #[cfg(not(test))]
                                        let v27_ratio =
                                            v27_profile.map_or(noise_ratio, |p| p.relative(mean));
                                        let excess_noise = (v27_ratio - noise_ratio).max(0.);
                                        let excess_gate = excess_noise / (excess_noise + 1.);
                                        let v27_variance = noise * v27_ratio;
                                        let v27_support = strength / (strength + 0.5 * v27_ratio);
                                        let v27_dir =
                                            directional_support(inner, outer, v27_variance);

                                        // A clump changes the mean across the two outer rings. Correct
                                        // only its projection on the remaining deviation, and taper at
                                        // coherent edges. All taps still fit inside the 7px halo.
                                        let far = (low(i - 18)
                                            + low(i + 18)
                                            + low(i - 6 * row)
                                            + low(i + 6 * row)
                                            + low(i - 4 * row - 12)
                                            + low(i - 4 * row + 12)
                                            + low(i + 4 * row - 12)
                                            + low(i + 4 * row + 12))
                                            * 0.125;
                                        let wide = mean - far;
                                        let projection = (wide * (mid + fine + change)).max(0.);
                                        let clump = wide
                                            * (projection / (projection + 0.05 * v27_variance))
                                            * (1. - coherence);

                                        // On a ramp the gradient grows with radius. A repeated stroke
                                        // flattens or reverses it sooner. Require evidence beyond the
                                        // center, and taper the recovery as surrounding power rises.
                                        let repeat = gradient_turn(
                                            [right - left, bottom - top],
                                            [r - l, d - u],
                                            v27_variance,
                                        );
                                        let strokes = gain
                                            * mid
                                            * repeat
                                            * v27_support
                                            * shadow
                                            * (1. - coherence * 0.6);
                                        let weave = gain
                                            * shadow
                                            * support
                                            * (inner_band - 0.32 * mid)
                                            * (1. - coherence);
                                        let taper = 1. / (1. + 0.8 * power_ratio + 0.4 * relative);
                                        let grain =
                                            flat * fine * fine_gate * weak * (1. - v27_dir.ridge);
                                        let balance = flat * mid * (isolated - 0.7 * gain * weak);
                                        let overshoot = gain * coherence * dir.edge * halo;
                                        let across = stroke_correction(
                                            |offset| low(i.wrapping_add_signed(offset)),
                                            row as isize,
                                            local,
                                            v27_variance,
                                            gain,
                                        );
                                        // Protect textured areas with several directions,
                                        // keeping the halo correction on coherent edges.
                                        let energy = power_ratio * power_ratio;
                                        let texture = energy / (energy + 0.75) * (1. - coherence);
                                        let along = across * (1. - coherence)
                                            / (1. + 0.03 * power_ratio + 0.08 * relative);
                                        let grain_corr = -0.06 * grain - 0.03 * balance;
                                        let ring_corr = -0.11 * clump
                                            + (0.17 * strokes + 0.15 * weave)
                                                * taper
                                                * (1. + 0.15 * faint_weight);
                                        // Separate shorter variations from the broader ring
                                        // response. Limit recovery to supported shadows and
                                        // trim overshoot on single, coherent edges.
                                        let short =
                                            0.037 * v27_support * (mid - 1.6 * inner_band) * shadow;
                                        let trim = 0.011 * mid * coherence * coherence;
                                        let bands = gain * (short - trim)
                                            / (1. + 0.2 * relative + 0.2 * power_ratio);
                                        // Near black, noise alone can mimic a broad line.
                                        // Taper quickly above the floor so faint strokes
                                        // in the next shadow band keep their contrast.
                                        let floor = 0.016 * dark.powi(7);
                                        let noise_weight =
                                            shadow_noise_weight(power, trace / 32., variance);
                                        let sensor_weight =
                                            shadow_noise_weight(power, trace / 32., v27_variance);
                                        let peaks = flat
                                            * (floor * mid * isolated
                                                + 0.02 * isolated_peak(mid, variance));
                                        // Leave supported contours close to V26. Still undo
                                        // overshoot from the earlier sharpening pass, even
                                        // where the structure outweighs the noise.
                                        let delta = sensor_weight
                                            * ((1. - texture) * grain_corr + along - peaks)
                                            + noise_weight * ((1. - texture) * ring_corr + bands)
                                            - 0.06 * (1. - texture) * overshoot;
                                        // Recover contrast from the inner ring where a line
                                        // persists at both scales. Keep it off flat patches.
                                        let axial =
                                            v27_dir.ridge * (1. - coherence) * shadow * gain;
                                        let ridge = 0.025 * (1. - flat) * axial * inner_band;
                                        let spot = radial_peak(inner, outer, mid, variance);
                                        // Include the current pass when checking for extra
                                        // contrast. A softened edge has no positive projection.
                                        let applied = prior + change + delta;
                                        let projection = (applied * mid).max(0.);
                                        let excess =
                                            gain * coherence * dir.edge * applied * projection
                                                / (projection + 0.05 * variance);
                                        let spot_scale = 0.13 + 0.22 * excess_gate;
                                        let proposed = delta
                                            + sensor_weight * (ridge - spot_scale * spot)
                                            - 0.024 * excess;
                                        // Recover only a loss projected onto the middle band.
                                        // A narrow line has a consistent normal but opposite
                                        // flank gradients. Reject steps and crossing texture.
                                        let applied = prior + change + proposed;
                                        let lost = (-applied * mid).max(0.);
                                        let recover =
                                            -applied * lost / (lost + 0.04 * v27_variance);
                                        let reliable = coherence
                                            * coherence
                                            * v27_dir.ridge
                                            * (1. - v27_dir.edge);
                                        let detail = 0.5 * reliable * coherence * coherence;
                                        // Correct broad overshoot away from the noise floor.
                                        // In deep shadows keep only the short-scale correction
                                        // on crossing ridges confirmed by both rings.
                                        let previous = contrast_change(src, i, row);
                                        let structure = 1. - noise_weight;
                                        let sensor_structure = 1. - sensor_weight;
                                        let crossing =
                                            v27_dir.ridge * (1. - coherence) * (1. - v27_dir.edge);
                                        let short = 0.024 * sensor_structure * (mid - inner_band)
                                            + 0.04 * previous.fine;
                                        let broad = (0.036 + 0.024 * excess_gate)
                                            * structure
                                            * (1. - 0.5 * dark)
                                            * previous.excess(mid, variance);
                                        #[cfg(test)]
                                        match ablation {
                                            V27Ablation::NoDirectionalRecovery
                                            | V27Ablation::FixedNoiseAndNoDirection(_) => {
                                                let iso_delta = sensor_weight
                                                    * ((1. - texture) * grain_corr - peaks)
                                                    + noise_weight
                                                        * ((1. - texture) * (-0.11 * clump))
                                                    - 0.06 * (1. - texture) * overshoot;
                                                change += iso_delta
                                                    - sensor_weight * (spot_scale * spot)
                                                    - 0.024 * excess
                                                    - gain * broad;
                                            }
                                            V27Ablation::NoCoarseOvershoot => {
                                                change += proposed + gain * detail * recover;
                                                change += gain * (crossing * dark * short);
                                            }
                                            _ => {
                                                change += proposed + gain * detail * recover;
                                                change += gain * (crossing * dark * short - broad);
                                            }
                                        }
                                        #[cfg(not(test))]
                                        {
                                            change += proposed + gain * detail * recover;
                                            change += gain * (crossing * dark * short - broad);
                                        }
                                    }
                                }
                                // Both bands can suppress the same peak
                                // in deep shadows. If the signs agree, stay
                                // on the same side of the surrounding mean.
                                let limit = (mid.abs() + fine.abs()).max(0.);
                                change = change.clamp(-limit, limit);
                            }
                        }
                    }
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
mod targets;

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn run(input: &Rgb32FImage, original: &Rgb32FImage, iso: u32, sharp: f32) -> Rgb32FImage {
        run_mode(input, original, iso, sharp, 19)
    }

    fn run_mode(
        input: &Rgb32FImage,
        original: &Rgb32FImage,
        iso: u32,
        sharp: f32,
        version: u32,
    ) -> Rgb32FImage {
        let mut output = input.clone();
        let src: Vec<_> = original
            .as_raw()
            .chunks_exact(3)
            .map(|p| rgb_to_yc_only(p[0], p[1], p[2]).0)
            .collect();
        let mut guide = super::super::bands::Guide::new(input, 32);
        refine(&mut output, &mut guide, &src, iso, sharp, version, None);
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
            assert_eq!(run_mode(&input, &input, 1600, 0.35, 20), input);
            let out = run_mode(&input, &input, 6400, 0., 20);
            assert!(out.as_raw().iter().all(|v| v.is_finite()));
            assert_eq!(out.get_pixel(12, 12), input.get_pixel(12, 12));
            let residual = (out.get_pixel(20, 20)[0] - 0.025) * sign;
            assert!((0.0..0.002).contains(&residual));
            assert_ne!(out, run(&input, &input, 6400, 0.));
        }
    }

    #[test]
    fn v22_preserves_low_iso_highlights_and_chroma() {
        check_low_iso_highlights_and_chroma(22);
    }

    #[test]
    fn v25_preserves_low_iso_highlights_and_chroma() {
        check_low_iso_highlights_and_chroma(25);
    }

    #[test]
    fn v26_preserves_low_iso_highlights_and_chroma() {
        check_low_iso_highlights_and_chroma(26);
    }

    #[test]
    fn v27_preserves_low_iso_highlights_and_chroma() {
        check_low_iso_highlights_and_chroma(27);
    }

    #[test]
    fn v27_shadow_clumps_do_not_reverse_polarity() {
        check_polarity(27);
    }

    #[test]
    fn v27_structure_protection_tracks_the_local_noise_floor() {
        let variance = 0.00001;
        assert_eq!(shadow_noise_weight(0., 0., variance), 1.);
        let ridge = shadow_noise_weight(6. * variance, 0., variance);
        let edge = shadow_noise_weight(0., 6. * variance, variance);
        assert_eq!(ridge, edge);
        assert!(edge < 0.06);
        assert!(shadow_noise_weight(0., 6. * variance, 4. * variance) > 0.9);
        assert_eq!(
            shadow_noise_weight(variance, 2. * variance, variance),
            shadow_noise_weight(4. * variance, 8. * variance, 4. * variance)
        );
    }

    #[test]
    fn v27_isolated_peak_is_symmetric_and_leaves_weak_variations_alone() {
        let sigma = 0.003;
        let variance = sigma * sigma;
        for z in [-2., -1., 0., 1., 2.] {
            assert_eq!(isolated_peak(z * sigma, variance), 0.);
        }
        let peak = isolated_peak(3. * sigma, variance);
        assert!(peak > 0. && peak < 3. * sigma);
        assert_eq!(isolated_peak(-3. * sigma, variance), -peak);
        assert_eq!(isolated_peak(3. * sigma, 4. * variance), 0.);
    }

    #[test]
    fn v27_contrast_change_separates_fine_loss_from_coarse_gain() {
        let row = 9 * 3;
        let i = 4 * row + 12;
        let mut src = vec![0.; 9 * row];
        for y in 0..9 {
            for x in 0..9 {
                src[y * row + 3 * x + 1] = (x + 2 * y) as f32;
            }
        }
        let ramp = contrast_change(&src, i, row);
        assert_eq!(ramp.fine, 0.);
        assert_eq!(ramp.coarse, 0.);
        // A broad gain on a bright patch with an attenuated center.
        for y in 3..=5 {
            for x in 3..=5 {
                src[y * row + 3 * x + 1] += 2.;
            }
        }
        src[i + 1] -= 1.;
        let up = contrast_change(&src, i, row);
        assert_eq!(up.fine, -1.);
        assert!((up.coarse - 17. / 9.).abs() < 1e-6);
        assert_eq!(up.excess(-1., 1.), 0.);
        assert!(up.excess(1., 1.) > up.excess(1., 4.));
        for pixel in src.chunks_exact_mut(3) {
            pixel.swap(0, 1);
        }
        let down = contrast_change(&src, i, row);
        assert_eq!(down.fine, -up.fine);
        assert_eq!(down.excess(-1., 1.), -up.excess(1., 1.));
    }

    #[test]
    fn v27_contrast_change_is_independent_of_strip_boundaries() {
        // Both luminance planes must still refer to the incoming image when
        // the four-pixel stencil reaches into an already processed strip.
        let mut original = Vec::new();
        let input = Rgb32FImage::from_fn(47, 139, |x, y| {
            let broad = ((x + 2 * y) as f32 * 0.35).cos() * 0.009;
            let fine = ((2 * x + y) as f32 * 1.3).sin() * 0.003;
            original.push(0.042 + broad + fine);
            Rgb([0.042 + 1.25 * broad + 0.75 * fine; 3])
        });
        let render = |rows| {
            let mut out = input.clone();
            let mut guide = super::super::bands::Guide::new(&input, rows);
            refine(&mut out, &mut guide, &original, 6400, 0.35, 27, None);
            out
        };
        let full = render(input.height() as usize);
        assert_ne!(full.get_pixel(22, 32), input.get_pixel(22, 32));
        for rows in [32, 64, 128] {
            assert!(render(rows) == full, "strip height {rows}");
        }
    }

    #[test]
    fn v27_radial_peak_requires_falloff_on_every_ray() {
        let variance = 0.00001;
        let mid = 0.01;
        let outer = [0.02; 8];
        let spot = radial_peak([0.025; 8], outer, mid, variance);
        assert!(spot > 0. && spot < 0.005);
        let dip = radial_peak([0.015; 8], outer, -mid, variance);
        assert!((spot + dip).abs() < 1e-8);
        assert_eq!(radial_peak([0.025; 8], outer, -mid, variance), 0.);
        for ray in 0..8 {
            for value in [0.02, 0.018] {
                let mut near = [0.025; 8];
                near[ray] = value;
                assert_eq!(radial_peak(near, outer, mid, variance), 0.);
            }
        }
    }

    #[test]
    fn v27_cached_means_match_direct_sums_across_strip_sizes() {
        let w = 31;
        let row = 3 * w;
        let mut cache = Vec::new();
        for h in [42, 52, 17] {
            let src: Vec<_> = (0..h * row)
                .map(|i| ((i * 53 + h) % 97) as f32 / 3000.)
                .collect();
            cache_low_pass(&src, w, &mut cache);
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    let j = i * 3 + 2;
                    assert_eq!(cache[i], src[j - row] + src[j] + src[j + row]);
                }
            }
        }
    }

    #[test]
    fn v27_strokes_require_both_sides_and_both_distances() {
        let measure = |pattern: fn(isize, isize) -> f32, gain| {
            stroke_correction(
                |offset| {
                    let index = 7 * 15 + 7 + offset / 3;
                    let (x, y) = (index % 15 - 7, index / 15 - 7);
                    assert!(x.abs() <= 6 && y.abs() <= 6);
                    assert!(x.abs().max(y.abs()) >= 2);
                    pattern(x, y)
                },
                15 * 3,
                pattern(0, 0),
                0.1,
                gain,
            )
        };
        // Keep the tangent samples identical and change just the
        // outer flanks. A plateau or reversed gradient adds no detail.
        let plateau = measure(|x, _| f32::from(x == 0), 1.);
        let broad = measure(
            |x, y| {
                if y == 0 && x.abs() == 6 {
                    -1.
                } else {
                    f32::from(x == 0)
                }
            },
            1.,
        );
        let reversed = measure(|x, y| f32::from(x == 0 || (y == 0 && x.abs() == 6)), 1.);
        assert!(broad > plateau);
        assert_eq!(reversed, plateau);
        assert!(plateau > 0.);
        assert_eq!(measure(|_, y| -f32::from(y == 0), 1.), -plateau);
        assert_eq!(measure(|x, _| f32::from(x == 0), 0.), 0.);
        assert_eq!(measure(|x, y| f32::from(x == 0 && y >= 0), 1.), 0.);
        assert_eq!(measure(|x, y| f32::from(x == 0 && y.abs() <= 3), 1.), 0.);
        assert_eq!(measure(|x, y| (2 * x - y) as f32, 1.), 0.);
    }

    #[test]
    fn v27_repeated_gradients_require_a_change_across_scales() {
        for (x, y) in [(1., 0.), (0., 1.), (-0.6, 0.8)] {
            assert_eq!(gradient_turn([0., 0.], [x, y], 0.1), 0.);
            assert_eq!(gradient_turn([x, y], [2. * x, 2. * y], 0.1), 0.);
            let turn = gradient_turn([x, y], [-x, -y], 0.1);
            assert!(turn > 0.9);
            assert!(gradient_turn([x, y], [-x, -y], 4.) < turn);
        }
    }

    fn check_low_iso_highlights_and_chroma(version: u32) {
        let input = Rgb32FImage::from_fn(43, 39, |x, y| {
            if x == 18 && y == 18 {
                return Rgb([0.7, 0.1, 0.05]);
            }
            let noise = 0.0004 * ((x * 13 + y * 23) % 9) as f32;
            Rgb([0.018 + noise, 0.022 + noise, 0.025 + noise])
        });
        assert_eq!(run_mode(&input, &input, 1600, 0.35, version), input);
        let out = run_mode(&input, &input, 6400, 0., version);
        assert_ne!(
            out,
            run_mode(
                &input,
                &input,
                6400,
                0.,
                if version == 22 { 20 } else { version - 1 }
            )
        );
        assert_eq!(out.get_pixel(18, 18), input.get_pixel(18, 18));
        for (a, b) in input.pixels().zip(out.pixels()) {
            assert!(b.0.iter().all(|v| v.is_finite() && *v >= 0.));
            for c in [0, 2] {
                assert!(((a[c] - a[1]) - (b[c] - b[1])).abs() < 1e-7);
            }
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
    fn v22_reduces_overshoot_beyond_v19_and_v20_without_blurring_clean_steps() {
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
            let old = run_mode(&input, &original, 6400, 0.35, 20);
            let new = run_mode(&input, &original, 6400, 0.35, 22);
            let clean = run_mode(&original, &original, 6400, 0., 22);
            for (x, y, p) in output.enumerate_pixels() {
                if !(12..36).contains(&x) || !(12..36).contains(&y) {
                    continue;
                }
                let value = original.get_pixel(x, y)[1];
                if (23..=24).contains(&position(x, y)) {
                    assert!((p[1] - value).abs() < 0.005);
                    let error = |img: &Rgb32FImage| img.get_pixel(x, y)[1] - value;
                    assert!(error(&new) * error(&old) > 0.);
                    assert!(error(&new).abs() < error(&old).abs());
                    assert!(error(&new).abs() < (p[1] - value).abs());
                    assert!(error(&clean).abs() < 0.0005);
                }
            }
        }
    }

    #[test]
    fn v24_reduces_isolated_shadow_blobs_and_limits_ringing() {
        for sign in [-1., 1.] {
            let image = Rgb32FImage::from_fn(65, 65, |x, y| {
                let d = (x as f32 - 32.).powi(2) + (y as f32 - 32.).powi(2);
                Rgb([0.024 + sign * 0.006 * (-d / 5.).exp(); 3])
            });
            for sharp in [0., 0.35] {
                let before = run_mode(&image, &image, 6400, sharp, 23);
                let after = run_mode(&image, &image, 6400, sharp, 24);
                let residual = |im: &Rgb32FImage, x| sign * (im.get_pixel(x, 32)[0] - 0.024);
                let peak = residual(&after, 32);
                assert!(peak > 0. && peak < residual(&before, 32));
                assert!((33..44).all(|x| (-0.0006..peak).contains(&residual(&after, x))));
            }
        }
    }

    #[test]
    fn v25_shadow_clumps_do_not_reverse_polarity() {
        check_polarity(25);
    }

    #[test]
    fn v26_shadow_clumps_do_not_reverse_polarity() {
        check_polarity(26);
    }

    fn check_polarity(version: u32) {
        for sign in [-1., 1.] {
            for amplitude in [0.002, 0.004, 0.006] {
                let image = Rgb32FImage::from_fn(65, 65, |x, y| {
                    let d = (x as f32 - 32.).powi(2) + (y as f32 - 32.).powi(2);
                    Rgb([0.006 + sign * amplitude * (-d / 5.).exp(); 3])
                });
                for sharp in [0., 0.35] {
                    let out = run_mode(&image, &image, 6400, sharp, version);
                    let residual = |x| sign * (out.get_pixel(x, 32)[0] - 0.006);
                    assert!(residual(32) > 0. && residual(32) < 0.8 * amplitude);
                    assert!((33..44).all(|x| residual(x) > -0.1 * amplitude));
                }
            }
        }
    }
    #[test]
    fn v26_directional_support_separates_ridges_steps_and_isotropic_spots() {
        let variance = 0.000005;
        let spot = directional_support([0.016; 8], [0.012; 8], variance);
        assert_eq!(spot.edge, 0.);
        assert_eq!(spot.ridge, 0.);
        for angle in 0..8 {
            let (sin, cos) = (angle as f32 * std::f32::consts::PI / 8.).sin_cos();
            let ring = |radius: f32, diag: f32| {
                [
                    (-radius, 0.),
                    (radius, 0.),
                    (0., -radius),
                    (0., radius),
                    (-diag, -diag),
                    (diag, -diag),
                    (-diag, diag),
                    (diag, diag),
                ]
                .map(|(x, y): (f32, f32)| x * cos + y * sin)
            };
            let [a, b] = [ring(2., 2.), ring(4., 3.)];
            let line = |d: f32| 0.012 + 0.006 * (-d * d * 0.5).exp();
            let ridge = directional_support(a.map(line), b.map(line), variance);
            assert!(ridge.ridge > 0.4, "angle {angle}: {}", ridge.ridge);
            assert_eq!(ridge.edge, 0.);
            let reversed = directional_support(a.map(line), b.map(|d| 0.024 - line(d)), variance);
            assert_eq!(reversed.ridge, 0.);
            let ramp = |d: f32| 0.012 + 0.002 * d;
            let step = directional_support(a.map(ramp), b.map(ramp), variance);
            assert!(step.edge > 0.7 && step.ridge < 1e-5);
        }
    }
}
