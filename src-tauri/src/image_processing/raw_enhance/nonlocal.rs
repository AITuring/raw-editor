//! Sparse non-local means on the immutable pre-sharpening luminance plane.
//! The caller excludes a 10px border (8px search plus 2px patch radius).
//! All offsets are even in pixels so Bayer phases remain aligned.
#[inline]
pub(super) fn correction(
    src: &[f32],
    i: usize,
    row: usize,
    noise: f32,
    ratio: f32,
    line: f32,
    boost: f32,
) -> f32 {
    let center = src[i];
    if !(0.0..0.6).contains(&center) || ratio >= 4. {
        return 0.;
    }
    // Four pairs of patches across the axes and diagonals. The row
    // stride and horizontal offsets are in interleaved f32 elements.
    let offsets = [24, 6 * row - 18, 8 * row, 6 * row + 18];
    let mut ac = 0.;
    let mut total = 0.;
    let mut dc = 0.;
    for offset in offsets {
        for j in [i - offset, i + offset] {
            let delta = src[j] - center;
            let mut shift = 0.;
            let mut distance = 0.;
            for k in [6, 2 * row] {
                let plus = src[j + k] - src[i + k];
                let minus = src[j - k] - src[i - k];
                shift += plus + minus;
                distance += plus * plus + minus * minus;
            }
            // Give the potentially noisy center half the importance of
            // the other four samples. Compare squared error in noise units.
            let mismatch = (distance + 0.5 * delta * delta) / (4.5 * noise);
            let weight = 1. / (1. + mismatch * mismatch);
            // Blend the AC residual more than the local DC offset so
            // similar patches on a slow gradient retain their brightness.
            ac += weight * (delta - 0.25 * shift);
            dc += weight * 0.25 * shift;
            total += weight;
        }
    }
    let support = (1. - 0.85 * line) / (1. + ratio * ratio);
    let dark = 1. / (1. + (center / 0.024).powi(2));
    let mut fine = 0.;
    let mut energy = 0.;
    for k in [3, row] {
        fine += 2. * center - src[i - k] - src[i + k];
        energy += (center - src[i - k]).powi(2) + (center - src[i + k]).powi(2);
    }
    // Mean squared neighbor differences approach twice the variance
    // for independent noise. Restore less as that limit is approached.
    let soft = (1. - energy / (5. * noise * (ratio + 0.04))).clamp(0., 1.);
    let trust = total / (total + 2.);
    let amount = (ratio * 1.6).min(1.);
    let smooth = amount * ((0.15 + 0.18 * dark) * ac + 0.06 * dc);
    let recover = boost.min(0.5) * trust * (1. - dark) * soft * 1.45 * (1. - 0.6 * amount) * fine;
    support * (smooth / (total + 2.) + recover)
}

#[test]
fn v13_rejects_dissimilar_patches() {
    // A matching patch should contribute more than a patch across a step.
    let row = 3 * 25;
    let i = 12 * row + 3 * 12;
    let mut samples = vec![0.02; row * 25];
    let correction = |src: &[f32], sharp| self::correction(src, i, row, 0.00002, 0.8, 0., sharp);
    assert!(correction(&samples, 0.).abs() < 1e-8);
    samples[i + 24] = 0.023;
    let close = correction(&samples, 0.);
    assert!(close > 0.);
    samples[i + 24] = 0.4;
    assert!(correction(&samples, 0.).abs() < 0.001 * close);
}
