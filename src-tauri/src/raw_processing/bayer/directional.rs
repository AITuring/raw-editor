//! Full-resolution V16 interpolation. All coordinates here are relative to
//! the active sensor area. Only measured sites are in the input mosaic.
use super::{Mosaic, Rect, RgbF32, adjacent};
use rayon::prelude::*;

impl Mosaic<'_> {
    // Gradient of the chroma residual along an axis, with a 7-sample
    // stencil. An alternating R/G or B/G offset cancels, as does a ramp.
    #[inline]
    fn axis(&self, i: usize, d: usize, gain: f32, noise: f32) -> (f32, f32) {
        let a = self.samples;
        let c = a[i] * gain;
        let (l, r) = (a[i - d], a[i + d]);
        let (cl, cr) = (a[i - 2 * d] * gain, a[i + 2 * d] * gain);
        let bend = c - 0.5 * (cl + cr);
        let rough = (a[i + 3 * d] - a[i - 3 * d]) - 2. * (cr - cl) + (r - l);
        let local = (l - r).abs() + 2. * bend.abs();
        let cost = local * local + 2. * rough * rough + 14. * noise;
        let mean = 0.5 * (l + r);
        let power = bend * bend;
        let detail = 0.5 * bend * power / (power + 3. * noise);
        // A ratio is useful in strongly coloured areas. Damp it near black
        // and fall back to color differences when response is close to linear.
        let correction = (mean - c + 0.5 * bend) / (c - 0.5 * bend + 0.002).max(0.002);
        (
            mean + detail * (1. + 0.95 * correction.clamp(-1., 1.)),
            cost,
        )
    }

    #[inline]
    fn directed_green(&self, i: usize, channel: usize) -> f32 {
        let a = self.samples;
        let d = self.stride;
        let gain = self.gains[channel];
        let noise = self.noise_scale * (0.000004 + 0.00085 * (a[i] * gain).clamp(0., 1.));
        let (gh, h) = self.axis(i, 1, gain, noise);
        let (gv, v) = self.axis(i, d, gain, noise);
        let g = (gh * v + gv * h) / (h + v);
        let lo = a[i - 1].min(a[i + 1]).min(a[i - d]).min(a[i + d]);
        let hi = a[i - 1].max(a[i + 1]).max(a[i - d]).max(a[i + d]);
        let margin = 0.15 * (hi - lo);
        g.clamp((lo - margin).max(0.), (hi + margin).max(0.))
    }

    pub(super) fn interpolate_v16(&self, active: Rect, crop: Rect) -> RgbF32 {
        let (w, h) = (active.d.w, active.d.h);
        let origin = active.p.y * self.stride + active.p.x;
        let offset = crop.adapt(&active).p;
        let mut out = vec![[0.; 3]; crop.d.w * crop.d.h];
        // Compute a small halo from the same immutable raw samples for each
        // strip. Memory is proportional to the number of workers and width.
        out.par_chunks_mut(crop.d.w * 64)
            .enumerate()
            .for_each(|(strip, rows)| {
                let first = strip * 64 + offset.y;
                let last = first + rows.len() / crop.d.w;
                let y0 = first.saturating_sub(4);
                let y1 = (last + 4).min(h);
                let mut plane = vec![0.; (y1 - y0) * w];
                let a = &self.samples[origin + y0 * self.stride..];
                let at = |x, y| self.color(x + active.p.x, y + active.p.y);
                for y in y0..y1 {
                    let (up, down) = adjacent(y, h);
                    for x in 0..w {
                        let i = origin + y * self.stride + x;
                        let c = at(x, y);
                        plane[(y - y0) * w + x] = if c == 1 {
                            self.samples[i]
                        } else if x >= 3 && x + 3 < w && y >= 3 && y + 3 < h {
                            self.directed_green(i, c)
                        } else if x >= 2 && x + 2 < w && y >= 2 && y + 2 < h {
                            self.green(i, c, 1, self.stride)
                        } else {
                            let (l, r) = adjacent(x, w);
                            let b = &self.samples[origin..];
                            0.25 * (b[y * self.stride + l]
                                + b[y * self.stride + r]
                                + b[up * self.stride + x]
                                + b[down * self.stride + x])
                        };
                    }
                }
                // Interpolate the green residual on the native R and B lattices.
                // Opposite colours at R/B sites are then available to support
                // both axes, including edges parallel to a green site's samples.
                let mut rgb = vec![[0.; 3]; plane.len()];
                for y in first.saturating_sub(2)..(last + 2).min(h) {
                    let j = (y - y0) * w;
                    for x in 0..w {
                        let i = j + x;
                        let k = (y - y0) * self.stride + x;
                        let c = at(x, y);
                        let mut g = plane[i];
                        if c != 1 && x >= 2 && x + 2 < w && y >= 2 && y + 2 < h {
                            let gain = self.gains[c];
                            let delta = a[k] * gain - g;
                            let noise = self.noise_scale * (0.000004 + 0.00085 * g.clamp(0., 1.));
                            let residual = |s: usize, t: usize| {
                                let l = plane[i - s];
                                let r = plane[i + s];
                                let dl = delta - (a[k - t] * gain - l);
                                let dr = delta - (a[k + t] * gain - r);
                                let power = (g - l).powi(2) + (g - r).powi(2);
                                let e = power + dl * dl + dr * dr;
                                // Suppress alternating false color where both luminance and
                                // color differences vary. On a saturated, strongly colored
                                // edge the second factor protects genuine chroma contrast.
                                let support = power / (power + 10. * delta * delta + noise) * power
                                    / (e + 15. * noise);
                                ((dl + dr) * 0.5 * support, e + 20. * noise)
                            };
                            let (dh, eh) = residual(2, 2);
                            let (dv, ev) = residual(2 * w, 2 * self.stride);
                            g = (g + 0.62 * (dh * ev + dv * eh) / (eh + ev)).max(0.);
                        }
                        rgb[i][1] = g;
                        rgb[i][c] = a[k];
                    }
                }
                let pair = |p: [f32; 3], q: [f32; 3], c: usize, g: f32, floor: f32| {
                    let (l, r) = (g - p[1], g - q[1]);
                    let (wl, wr) = (floor + l * l, floor + r * r);
                    // A constant color difference understates the modulation
                    // of saturated red or blue fabric. Follow the local ratio
                    // only for excess chroma supported by both endpoints.
                    // A cross product detects disagreements without dividing
                    // by individual green samples in the shadows.
                    let gain = self.gains[c];
                    let sum = gain * (p[c] + q[c]);
                    let green = p[1] + q[1];
                    let excess = (sum - green - 0.42 * green).clamp(0., green.max(0.) * 4.);
                    let energy = green * green;
                    let mismatch = (gain * (p[c] * q[1] - q[c] * p[1])).powi(2);
                    let slope = excess * green / (energy + 20. * floor + 0.0004);
                    let scale =
                        1. + slope * (energy * energy) / (energy * energy + 3. * mismatch + 1e-8);
                    let il = p[c] + scale * l / gain;
                    let ir = q[c] + scale * r / gain;
                    (
                        (il * wr + ir * wl) / (wl + wr),
                        wl + wr + ((il - ir) * self.gains[c]).powi(2),
                    )
                };
                for y in first.saturating_sub(1)..(last + 1).min(h) {
                    let (up, down) = adjacent(y, h);
                    let (u, d) = ((up - y0) * w, (down - y0) * w);
                    for x in 0..w {
                        let c = at(x, y);
                        if c == 1 {
                            continue;
                        }
                        let i = (y - y0) * w + x;
                        let g = rgb[i][1];
                        let floor = self.noise_scale * (0.00004 + 0.0085 * g.clamp(0., 1.));
                        let (l, r) = adjacent(x, w);
                        let (p, hp) = pair(rgb[u + l], rgb[d + r], 2 - c, g, floor);
                        let (q, hq) = pair(rgb[u + r], rgb[d + l], 2 - c, g, floor);
                        rgb[i][2 - c] = ((p * hq + q * hp) / (hp + hq)).max(0.);
                    }
                }
                for (dy, row) in rows.chunks_mut(crop.d.w).enumerate() {
                    let y = first + dy;
                    let (up, down) = adjacent(y, h);
                    let j = (y - y0) * w;
                    for (dx, p) in row.iter_mut().enumerate() {
                        let x = offset.x + dx;
                        *p = rgb[j + x];
                        if at(x, y) != 1 {
                            continue;
                        }
                        let g = p[1];
                        let floor = self.noise_scale * (0.00004 + 0.0085 * g.clamp(0., 1.));
                        let (l, r) = adjacent(x, w);
                        let horizontal = at(l, y);
                        for c in [0, 2] {
                            let (a, ha) = pair(rgb[j + l], rgb[j + r], c, g, floor);
                            let (b, hb) = pair(
                                rgb[(up - y0) * w + x],
                                rgb[(down - y0) * w + x],
                                c,
                                g,
                                floor,
                            );
                            let bias = if c == horizontal { 1.8 } else { 1. / 1.8 };
                            p[c] = ((a * hb * bias + b * ha) / (ha + hb * bias)).max(0.);
                        }
                    }
                }
            });
        RgbF32::new_with(out, crop.d.w, crop.d.h)
    }
}
