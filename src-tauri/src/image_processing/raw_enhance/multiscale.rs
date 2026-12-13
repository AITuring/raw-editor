//! V7 residual chroma and directional protection, after the V5 pixel filter.
use super::{rgb_to_yc_only, yc_to_rgb};
use image::Rgb32FImage;
use rayon::prelude::*;

const CELL: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Cell {
    y: f32,
    cb: f32,
    cr: f32,
}

impl Cell {
    // Work on chroma relative to signal: a shadow on a colored surface
    // should not inherit the absolute chroma of its brighter surroundings.
    fn new(y: f32, cb: f32, cr: f32) -> Self {
        let norm = 1. / (y.max(0.) + 0.006);
        Self {
            y,
            cb: cb * norm,
            cr: cr * norm,
        }
    }

    #[inline]
    fn affinity(self, other: Self, inv_range: f32) -> f32 {
        let dy = (self.y - other.y) / (self.y.abs() + other.y.abs() + 0.012);
        let db = self.cb - other.cb;
        let dr = self.cr - other.cr;
        let d = 9. * dy * dy + inv_range * (db * db + dr * dr);
        1. / (1. + d * d)
    }
}

// Ping-pong two quarter-resolution grids. Each stage reads a complete,
// immutable previous level and carries the original luminance as its guide.
pub(super) fn reduce_color_noise(
    buffer: &mut Rgb32FImage,
    amount: f32,
    iso_weight: f32,
    sigma: f32,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))] metal: &mut super::metal::Filter,
) {
    let w = buffer.width() as usize;
    let h = buffer.height() as usize;
    let cols = w.div_ceil(CELL);
    let rows = h.div_ceil(CELL);
    let mut grid = vec![Cell::default(); cols * rows];
    let mut scratch = grid.clone();
    let src = buffer.as_raw();
    grid.par_chunks_mut(cols).enumerate().for_each(|(j, row)| {
        let y0 = j * CELL;
        let y1 = (y0 + CELL).min(h);
        for (i, cell) in row.iter_mut().enumerate() {
            let x0 = i * CELL;
            let x1 = (x0 + CELL).min(w);
            let mut color = [0.; 3];
            for y in y0..y1 {
                for p in src[(y * w + x0) * 3..(y * w + x1) * 3].chunks_exact(3) {
                    color[0] += p[0];
                    color[1] += p[1];
                    color[2] += p[2];
                }
            }
            let [r, g, b] = color.map(|c| c / ((x1 - x0) * (y1 - y0)) as f32);
            let (y, cb, cr) = rgb_to_yc_only(r, g, b);
            *cell = Cell::new(y, cb, cr);
        }
    });
    let range = (0.045 + 2.3 * sigma).min(0.16);
    let inv_range = 1. / (range * range);
    for stride in [1isize, 2, 4] {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if metal.grid(
            bytemuck::cast_slice(&grid),
            bytemuck::cast_slice_mut(&mut scratch),
            cols,
            stride as usize,
            inv_range,
        ) {
            std::mem::swap(&mut grid, &mut scratch);
            continue;
        }
        scratch
            .par_chunks_mut(cols)
            .enumerate()
            .for_each(|(j, row)| {
                for (i, out) in row.iter_mut().enumerate() {
                    let center = grid[j * cols + i];
                    let (mut cb, mut cr, mut total) = (0., 0., 1.);
                    for dy in -2isize..=2 {
                        let y = j.wrapping_add_signed(stride * dy);
                        if y >= rows {
                            continue;
                        }
                        for dx in -2isize..=2 {
                            let x = i.wrapping_add_signed(stride * dx);
                            if x >= cols || (dx == 0 && dy == 0) {
                                continue;
                            }
                            let n = grid[y * cols + x];
                            let weight = center.affinity(n, inv_range)
                                / (1. + 0.35 * (dx * dx + dy * dy) as f32);
                            cb += (n.cb - center.cb) * weight;
                            cr += (n.cr - center.cr) * weight;
                            total += weight;
                        }
                    }
                    *out = Cell {
                        y: center.y,
                        cb: center.cb + cb / total,
                        cr: center.cr + cr / total,
                    };
                }
            });
        std::mem::swap(&mut grid, &mut scratch);
    }
    // Joint bilateral upsampling. Do not renormalize a low total weight:
    // a fine colored line may have no matching sample in the coarse grid.
    let axis = |pos: usize, count: usize| {
        let p = ((pos as f32 + 0.5) / CELL as f32 - 0.5).max(0.);
        let i = p as usize;
        let t = p - i as f32;
        [(i, 1. - t), ((i + 1).min(count - 1), t)]
    };
    let mix = amount * (iso_weight * 1.55).min(1.) * 0.94;
    // CPU fallback starts at the first uncommitted full-resolution row.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let done = metal.upsample(
        bytemuck::cast_slice(&grid),
        buffer.as_mut(),
        w,
        mix,
        inv_range,
    );
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let done = 0;
    buffer
        .par_chunks_mut(w * 3)
        .enumerate()
        .skip(done)
        .for_each(|(y, row)| {
            let ys = axis(y, rows);
            for (x, p) in row.chunks_exact_mut(3).enumerate() {
                let (l, cb, cr) = rgb_to_yc_only(p[0], p[1], p[2]);
                if l <= 0. || l >= 0.9 {
                    continue;
                }
                let center = Cell::new(l, cb, cr);
                let mut db = 0.;
                let mut dr = 0.;
                for (i, wx) in axis(x, cols) {
                    for (j, wy) in ys {
                        let n = grid[j * cols + i];
                        let weight = wx * wy * center.affinity(n, inv_range);
                        db += weight * (n.cb - center.cb);
                        dr += weight * (n.cr - center.cr);
                    }
                }
                let k = mix * (l + 0.006) * ((0.9 - l) * 4.).min(1.);
                let (r, g, b) = yc_to_rgb(0., db * k, dr * k);
                p[0] += r;
                p[1] += g;
                p[2] += b;
            }
        });
}

// Distinguish a ridge, stroke or edge from a lone noisy pixel. Compare
// two diameters through the pixel, including both near and far samples.
// The caller restricts this to pixels with a complete 5x5 neighborhood.
#[inline]
pub(super) fn line_confidence(src: &[f32], i: usize, row: usize, noise: f32) -> f32 {
    let center = src[i];
    let energy = |step: usize| {
        let a = src[i - step] - center;
        let b = src[i + step] - center;
        let c = src[i - 2 * step] - center;
        let d = src[i + 2 * step] - center;
        (a * a + b * b + c * c + d * d) * 0.25
    };
    let coherence = |a: f32, b: f32| {
        let along = a.min(b);
        let across = a.max(b);
        ((across - 3. * along - 0.20 * noise) / (across + noise * 0.25)).clamp(0., 1.)
    };
    coherence(energy(3), energy(row)).max(coherence(energy(row - 3), energy(row + 3)))
}
