//! V11 sensor-domain noise reduction. All offsets are multiples of the
//! Bayer period, including for the two green phases and odd active offsets.
use super::Rect;
use rayon::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct Noise {
    pub(super) shot: f32,
    pub(super) read: f32,
    strength: f32,
}

impl Noise {
    pub(super) fn new(make: &str, model: &str, iso: u32) -> Self {
        let slope = super::super::sensor::noise_slope(make, model);
        let gain = iso.min(12800) as f32 / 6400.;
        Self {
            shot: slope * gain,
            read: 0.000002 * gain,
            strength: ((iso.max(800) as f32 / 800.).log2() * 0.5).min(1.),
        }
    }

    // This is also the V17 baseline where the predictor has little support.
    #[inline]
    pub(super) fn correction(self, source: &[f32], i: usize, stride: usize, green: bool) -> f32 {
        let value = source[i];
        let l = source[i - 2];
        let r = source[i + 2];
        let u = source[i - 2 * stride];
        let d = source[i + 2 * stride];
        let mean = (l + r + u + d) * 0.25;
        let variance = self.read + self.shot * mean.clamp(0., 1.);
        let pair = |a: f32, b: f32| {
            let residual = 0.5 * (a + b) - value;
            let energy = ((a - b).powi(2) + 2. * residual * residual) / (10. * variance);
            residual / (1. + energy * energy)
        };
        let amount = if green { 0.065 } else { 0.22 };
        let shoulder = ((0.8 - value) * 5.).min(1.);
        0.5 * amount * self.strength * shoulder * (pair(l, r) + pair(u, d))
    }
}

// Estimate along the two axes using a symmetric pair. If either pair
// contains an edge, taper its contribution instead of smoothing across it.
// Very large residuals can be speculars or sub-pixel detail: leave them.
pub(super) fn prefilter(
    mosaic: &mut [f32],
    stride: usize,
    active: Rect,
    pattern: [usize; 4],
    noise: Noise,
) {
    let (w, h) = (active.d.w, active.d.h);
    if w < 5 || h < 5 || noise.strength == 0. {
        return;
    }
    let x0 = active.p.x;
    let y0 = active.p.y;
    // Release before interpolation allocates its green plane. All threads
    // read the same snapshot, even where their neighbor rows overlap.
    let source = mosaic[y0 * stride..(y0 + h) * stride].to_vec();
    mosaic[(y0 + 2) * stride..(y0 + h - 2) * stride]
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(row, dst)| {
            let y = row + 2;
            for (x, v) in dst.iter_mut().enumerate().take(x0 + w - 2).skip(x0 + 2) {
                let value = *v;
                if !(0.0..0.8).contains(&value) {
                    continue;
                }
                let i = y * stride + x;
                let green = pattern[((y0 + y) & 1) * 2 + (x & 1)] == 1;
                *v += noise.correction(&source, i, stride, green);
            }
        });
}

#[cfg(test)]
#[path = "denoise_tests.rs"]
mod tests;
