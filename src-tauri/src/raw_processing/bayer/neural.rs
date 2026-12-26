//! Same-phase residual networks before demosaicing. Convolutions
//! operate on a single CFA phase at a time so red, blue and the two green
//! lattices cannot leak into one another. V20 adds eight outer region
//! averages to the 24 local inputs. See scripts/train-bayer-multiscale.py.
use super::{Rect, denoise::Noise};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

#[cfg(target_os = "macos")]
mod metal;

const N: usize = 24 * 16 + 16 * 8 + 8;
const DIGEST: &str = "beaf7958c4df5badd6d895a804688ee03845d64b848992f4daf59144f94c607a";
const WIDE: usize = 32 * 16 + 16 * 8 + 8;
const WIDE_DIGEST: &str = "23ec38460fa3b44cf27fe945c7da02d72434b775999361630b1060650e8f30ca";

const PIXELS_PER_STRIP: usize = 1024 * 1024;

fn radius(weights: &[f32]) -> usize {
    if weights.len() == WIDE { 8 } else { 4 }
}

fn parse_weights<const COUNT: usize>(bytes: &str) -> Option<[f32; COUNT]> {
    #[derive(serde::Deserialize)]
    struct Model {
        schema: u32,
        layers: [usize; 4],
        weights: Vec<f32>,
    }
    let model: Model = serde_json::from_str(bytes).ok()?;
    let (inputs, digest) = match COUNT {
        N => (24, DIGEST),
        WIDE => (32, WIDE_DIGEST),
        _ => return None,
    };
    if model.schema != 1 || model.layers != [inputs, 16, 8, 1] {
        return None;
    }
    let weights: [f32; COUNT] = model.weights.try_into().ok()?;
    let mut hash = Sha256::new();
    for v in weights {
        hash.update(v.to_le_bytes());
    }
    (hex::encode(hash.finalize()) == digest).then_some(weights)
}

fn model(version: u32) -> Option<&'static [f32]> {
    static MULTISCALE: OnceLock<Option<[f32; WIDE]>> = OnceLock::new();
    if version >= 20 {
        let wide = MULTISCALE.get_or_init(|| {
            let parsed = parse_weights(include_str!("neural/v20.json"));
            if parsed.is_none() {
                log::warn!("Invalid V20 RAW denoising model, using the V17 predictor");
            }
            parsed
        });
        if let Some(weights) = wide {
            return Some(weights);
        }
    }
    static MODEL: OnceLock<Option<[f32; N]>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let parsed = parse_weights(include_str!("neural/v17.json"));
            if parsed.is_none() {
                log::warn!("Invalid V17 RAW denoising model, retaining the V16 prefilter");
            }
            parsed
        })
        .as_ref()
        .map(|weights| weights.as_slice())
}

#[inline(always)]
fn activate(v: f32) -> f32 {
    let x = v.clamp(-3., 3.);
    let s = x * x;
    x * (27. + s) / (27. + 9. * s)
}

#[inline]
fn predict(src: &[f32], i: usize, w: usize, weights: &[f32], noise: Noise) -> f32 {
    let center = src[i];
    let up = i - 2 * w;
    let down = i + 2 * w;
    let mean = (src[up - 2]
        + src[up]
        + src[up + 2]
        + src[i - 2]
        + center
        + src[i + 2]
        + src[down - 2]
        + src[down]
        + src[down + 2])
        / 9.;
    let sigma = (noise.read + noise.shot * mean.clamp(0., 1.)).sqrt();
    let mut a = [0.; 16];
    let hidden = weights.len() - 136;
    let mut params = weights[..hidden].chunks_exact(16);
    for y in 0..5 {
        let row = i - 4 * w - 4 + 2 * y * w;
        for x in 0..5 {
            if y == 2 && x == 2 {
                continue;
            }
            let v = ((src[row + 2 * x] - center) / sigma).clamp(-6., 6.);
            let coeffs = params.next().unwrap();
            for k in 0..16 {
                a[k] += v * coeffs[k];
            }
        }
    }
    if weights.len() == WIDE {
        // The eight outer cells of a 3x3 grid. Each pools nine sites on
        // this CFA lattice. No extra image-sized low-pass buffer is needed.
        for y in 0..3 {
            for x in 0..3 {
                if y == 1 && x == 1 {
                    continue;
                }
                let start = i - 8 * w - 8 + y * 6 * w + x * 6;
                let mut sum = 0.;
                for j in 0..3 {
                    let q = start + j * 2 * w;
                    sum += (src[q] - center) + (src[q + 2] - center) + (src[q + 4] - center);
                }
                let v = (sum / (9. * sigma)).clamp(-6., 6.);
                let coeffs = params.next().unwrap();
                for k in 0..16 {
                    a[k] += v * coeffs[k];
                }
            }
        }
    }
    let mut b = [0.; 8];
    for (v, coeffs) in a
        .into_iter()
        .zip(weights[hidden..hidden + 128].chunks_exact(8))
    {
        let h = activate(v);
        for k in 0..8 {
            b[k] += h * coeffs[k];
        }
    }
    let pred = b
        .into_iter()
        .zip(&weights[hidden + 128..])
        .map(|(v, k)| activate(v) * k)
        .sum::<f32>();
    sigma * pred.clamp(-2.5, 2.5)
}

fn cpu(input: &[f32], w: usize, weights: &[f32], noise: Noise, output: &mut [f32]) {
    let halo = radius(weights);
    output
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            row.fill(0.);
            for (x, value) in row.iter_mut().enumerate().take(w - halo).skip(halo) {
                *value = predict(input, (y + halo) * w + x, w, weights, noise);
            }
        });
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Backend {
    Cpu,
    #[cfg(target_os = "macos")]
    Metal,
}

impl Backend {
    fn infer(&mut self, src: &[f32], w: usize, weights: &[f32], noise: Noise, dst: &mut [f32]) {
        #[cfg(target_os = "macos")]
        if *self == Self::Metal {
            match metal::infer(src, w, dst.len() / w, weights, noise.shot, noise.read, dst) {
                Ok(()) => return,
                Err(e) => {
                    log::warn!("RAW denoising falling back to CPU: {e}");
                    *self = Self::Cpu;
                }
            }
        }
        cpu(src, w, weights, noise, dst);
    }
}

struct Filter<'a> {
    weights: &'a [f32],
    noise: Noise,
    pattern: [usize; 4],
    strength: f32,
    backend: Backend,
    adaptive: bool,
}

// Four independent sites at a time. Each lane visits exactly the same
// same-phase neighbors in the same order as the scalar reference. No extra
// strip of temporary samples is required.
#[inline]
fn neighborhood4(src: &[f32], i: usize, w: usize) -> [f32; 4] {
    use wide::f32x4;
    let load = |j: usize| f32x4::new(src[j..j + 4].try_into().unwrap());
    let center = load(i);
    let mut sum = f32x4::ZERO;
    let mut energy = f32x4::ZERO;
    for y in 0..5 {
        let j = i - 4 * w - 4 + 2 * y * w;
        for x in 0..5 {
            if x != 2 || y != 2 {
                let v = load(j + 2 * x) - center;
                sum += v;
                energy += v * v;
            }
        }
    }
    (energy - sum * sum / f32x4::splat(24.)).to_array()
}

#[test]
fn neighborhood_keeps_phase_and_float_order() {
    let w = 57;
    let src: Vec<_> = (0..w * 13)
        .map(|i| ((i * i * 37 + i * 71) % 673) as f32 / 777.)
        .collect();
    for i in 4 * w + 4..5 * w - 7 {
        for (lane, value) in neighborhood4(&src, i, w).into_iter().enumerate() {
            let k = i + lane;
            let mut sum = 0.;
            let mut energy = 0.;
            for y in 0..5 {
                for x in 0..5 {
                    if x == 2 && y == 2 {
                        continue;
                    }
                    let v = src[k - 4 * w - 4 + 2 * y * w + 2 * x] - src[k];
                    sum += v;
                    energy += v * v;
                }
            }
            assert_eq!(value, energy - sum * sum / 24.);
        }
    }
}

impl Filter<'_> {
    // Blend with the classic estimator rather than accumulating the two
    // corrections. Avoid erasing isolated detail or steering near clipping.
    #[inline]
    fn blend(
        &self,
        src: &[f32],
        i: usize,
        w: usize,
        green: bool,
        pred: f32,
        scatter: Option<f32>,
    ) -> f32 {
        let p = src[i];
        if !(0.0..0.8).contains(&p) {
            return p;
        }
        let classic = self.noise.correction(src, i, w, green);
        let (l, r, u, d) = (src[i - 2], src[i + 2], src[i - 2 * w], src[i + 2 * w]);
        let mean = (l + r + u + d) * 0.25;
        let variance = self.noise.read + self.noise.shot * mean.clamp(0., 1.);
        let gradient = (l - r).powi(2) + (u - d).powi(2) + 2. * (p - mean).powi(2);
        let edge = gradient / (19. * variance);
        let shadow = 1. / (1. + mean.max(0.) / 0.045);
        // Preserve the green samples that drive V16's direction estimator.
        let mut amount = if green { 0.08 } else { 0.17 } + 0.09 * shadow;
        if self.adaptive && !green {
            // Remove more red/blue noise before it spreads into luminance.
            // Ease off near black where weak chroma may be real detail.
            amount += 0.17 * (1. - shadow);
        }
        let protect = ((0.8 - p) * 5.).min(1.) / (1. + edge * edge);

        let pred = if let Some(scatter) = scatter {
            // Unbiased variance of the other 24 same-phase sites.
            let power = scatter / (23. * variance);
            let detail = (power - 0.93).max(0.);
            let structure = detail / (detail + 0.55);
            // Let structured green samples guide interpolation. Favor
            // learned red/blue corrections where the signal is quiet.
            let adjustment = if green {
                -0.18 * structure
            } else {
                0.4 * (1. - structure)
            };
            pred + adjustment * (pred - classic)
        } else {
            pred
        };
        let delta = if pred.is_finite() {
            classic + (pred - classic) * (amount * self.strength * protect)
        } else {
            classic
        };
        (p + delta).max(0.)
    }

    fn apply(&mut self, mosaic: &mut [f32], stride: usize, active: Rect, band: usize) {
        let (w, h) = (active.d.w, active.d.h);
        let (x0, y0) = (active.p.x, active.p.y);
        let halo = radius(self.weights);
        let mut input = Vec::with_capacity((band + 2 * halo) * w);
        let mut prediction = vec![0.; band * w];
        // Keep the full overlap from the unmodified input. Padded predictions
        // at the physical border are discarded in favor of the classic filter.
        for y in (2..h - 2).step_by(band) {
            let rows = band.min(h - 2 - y);
            if y > 2 {
                input.copy_within(band * w.., 0);
                input.truncate(2 * halo * w);
            }
            for j in input.len() / w..rows + 2 * halo {
                let sy = (y + j).saturating_sub(halo).min(h - 1);
                let first = (y0 + sy) * stride + x0;
                input.extend_from_slice(&mosaic[first..first + w]);
            }
            let dst = &mut prediction[..rows * w];
            self.backend.infer(&input, w, self.weights, self.noise, dst);
            let dst_y = y0 + y;
            mosaic[dst_y * stride..(dst_y + rows) * stride]
                .par_chunks_exact_mut(stride)
                .enumerate()
                .for_each(|(j, row)| {
                    let green =
                        |x: usize| self.pattern[((dst_y + j) & 1) * 2 + ((x0 + x) & 1)] == 1;
                    let middle = y + j >= halo && y + j + halo < h && w > 2 * halo;
                    let (start, end) = if middle { (halo, w - halo) } else { (2, 2) };
                    let base = (j + halo) * w;
                    for x in (2..start).chain(end..w - 2) {
                        let i = base + x;
                        let v = input[i];
                        row[x0 + x] = if (0.0..0.8).contains(&v) {
                            v + self.noise.correction(&input, i, w, green(x))
                        } else {
                            v
                        };
                    }
                    for first in (start..end).step_by(4) {
                        // The wide network has an eight-column halo: reading
                        // up to three extra lanes at the tail stays in-bounds.
                        let energy = (self.weights.len() == WIDE)
                            .then(|| neighborhood4(&input, base + first, w));
                        for x in first..(first + 4).min(end) {
                            row[x0 + x] = self.blend(
                                &input,
                                base + x,
                                w,
                                green(x),
                                dst[j * w + x],
                                energy.map(|v| v[x - first]),
                            );
                        }
                    }
                });
        }
    }
}

/// Return the compatible RGB enhancement version. None guarantees no
/// writes, so the classic prefilter can still handle the whole frame.
pub(super) fn prefilter(
    mosaic: &mut [f32],
    stride: usize,
    active: Rect,
    pattern: [usize; 4],
    noise: Noise,
    iso: u32,
    version: u32,
) -> Option<(u32, Noise)> {
    let (w, h) = (active.d.w, active.d.h);
    if iso <= 1600 || w <= 8 || h <= 8 {
        return None;
    }
    // Small frames without the V20 context keep the V19 implementation.
    let weights = model(if w <= 16 || h <= 16 {
        version.min(19)
    } else {
        version
    })?;
    let adaptive = version >= 18;
    let noise = if adaptive {
        noise.measured(mosaic, stride, active, pattern)
    } else {
        noise
    };
    let strength = (iso as f32 / 1600.).log2().min(1.);
    #[cfg(target_os = "macos")]
    let backend = Backend::Metal;
    #[cfg(not(target_os = "macos"))]
    let backend = Backend::Cpu;
    let mut filter = Filter {
        weights,
        noise,
        pattern,
        strength,
        backend,
        adaptive,
    };
    let band = (PIXELS_PER_STRIP / w).clamp(1, 256).min(h - 4);
    filter.apply(mosaic, stride, active, band);
    crate::export_timing::annotate(|p| {
        p.neural_backend = Some(match filter.backend {
            Backend::Cpu => "cpu",
            #[cfg(target_os = "macos")]
            Backend::Metal => "metal",
        })
    });
    log::info!(
        "Neural RAW denoise: {:?}, ISO {iso}, {w}x{h}, {band} rows per strip",
        filter.backend
    );
    Some((
        if weights.len() == WIDE {
            version
        } else {
            version.min(19)
        },
        filter.noise,
    ))
}

#[cfg(test)]
mod tests;
