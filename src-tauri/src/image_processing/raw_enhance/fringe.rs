//! Suppress narrow green deficits beside nearly white reflections. Work
//! from the immutable linear YCbCr guide so the traversal order is irrelevant.
use super::yc_to_rgb;

#[inline]
pub(super) fn repair(p: &mut [f32], src: &[f32], i: usize, width: usize, amount: f32) {
    let excess = p[0].min(p[2]) - p[1];
    if excess <= 0.012 || src[i] <= 0.015 {
        return;
    }
    let row = width * 3;
    let x = i % row;
    if x < 9 || x + 9 >= row || i < 3 * row || i + 3 * row >= src.len() {
        return;
    }

    // On at least one chord the bright end must be close to neutral,
    // and the opposite end must have lost the purple cast. A broad
    // purple field that borders white should keep its original color.
    let rgb = |j: usize| yc_to_rgb(src[j], src[j + 1], src[j + 2]);
    let mut support = 0.0_f32;
    let mut color = [0.; 2];
    let mut total = 0.;
    for step in [3, row - 3, row, row + 3] {
        for (first, second, third, far) in [
            (i + step, i + 2 * step, i + 3 * step, i - 3 * step),
            (i - step, i - 2 * step, i - 3 * step, i + 3 * step),
        ] {
            let mut j = third;
            for near in [second, first] {
                if src[near] > src[j] {
                    j = near;
                }
            }
            if src[j] < 0.42 || src[j] < src[i] * 1.6 {
                continue;
            }
            let (r, g, b) = rgb(j);
            let white = r.min(g).min(b);
            if white < 0.32 || white < 0.68 * r.max(g).max(b) {
                continue;
            }
            let (r, g, b) = rgb(far);
            let y = src[far];
            if y <= 0. || y > src[i] * 1.5 || r.min(b) - g > 0.08 * y {
                continue;
            }
            let w = ((white - 0.32) * 3.).min(1.);
            support = support.max(w);
            // Borrow the darker shoulder's chromaticity, never its
            // luminance. Bound the tint in case it belongs to a different object.
            let scale = w / (y + 0.012);
            color[0] += scale * src[far + 1];
            color[1] += scale * src[far + 2];
            total += w;
        }
    }
    if total > 0. {
        let y = src[i];
        let tint = |c: f32| y * (c / total).clamp(-0.14, 0.14);
        let (r, g, b) = yc_to_rgb(y, tint(color[0]), tint(color[1]));
        let mix = amount * support * ((excess - 0.012) / (0.12 * y + 0.008)).min(1.);
        for (v, target) in p.iter_mut().zip([r, g, b]) {
            *v += mix * (target - *v);
        }
    }
}
