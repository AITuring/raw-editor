use image::DynamicImage;
use image::Rgb32FImage;
use image::Rgba32FImage;
use rayon::prelude::*;

pub(super) enum LensBlurSource<'a> {
    Rgb32F(&'a [f32]),
    Rgba32F(&'a [f32]),
    ConvertedRgb32F(Rgb32FImage),
    ConvertedRgba32F(Rgba32FImage),
}

impl<'a> LensBlurSource<'a> {
    pub(super) fn from_image(image: &'a DynamicImage) -> Self {
        match image {
            DynamicImage::ImageRgb32F(buf) => Self::Rgb32F(buf.as_raw()),
            DynamicImage::ImageRgba32F(buf) => Self::Rgba32F(buf.as_raw()),
            _ if image.color().has_alpha() => Self::ConvertedRgba32F(image.to_rgba32f()),
            _ => Self::ConvertedRgb32F(image.to_rgb32f()),
        }
    }

    #[inline(always)]
    pub(super) fn raw(&self) -> &[f32] {
        match self {
            Self::Rgb32F(raw) | Self::Rgba32F(raw) => raw,
            Self::ConvertedRgb32F(buf) => buf.as_raw(),
            Self::ConvertedRgba32F(buf) => buf.as_raw(),
        }
    }

    #[inline(always)]
    pub(super) fn channels(&self) -> usize {
        match self {
            Self::Rgb32F(_) | Self::ConvertedRgb32F(_) => 3,
            Self::Rgba32F(_) | Self::ConvertedRgba32F(_) => 4,
        }
    }
}

#[inline(always)]
fn dof_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dof_box_filter(buf: &mut [f32], w: usize, h: usize, ch: usize, radius: usize) {
    if radius == 0 || w < 2 || h < 2 {
        return;
    }
    let r = radius as isize;
    let inv = 1.0 / (2 * radius + 1) as f32;
    let wi = w as isize;
    let hi = h as isize;
    let stride = w * ch;

    buf.par_chunks_exact_mut(stride).for_each(|row| {
        let src = row.to_vec();
        let mut sums = vec![0.0f32; ch];
        for i in -r..=r {
            let ix = i.clamp(0, wi - 1) as usize;
            for (c, s) in sums.iter_mut().enumerate() {
                *s += src[ix * ch + c];
            }
        }
        for x in 0..w {
            for (c, s) in sums.iter().enumerate() {
                row[x * ch + c] = *s * inv;
            }
            let add = ((x as isize + r + 1).clamp(0, wi - 1)) as usize;
            let sub = ((x as isize - r).clamp(0, wi - 1)) as usize;
            for (c, s) in sums.iter_mut().enumerate() {
                *s += src[add * ch + c] - src[sub * ch + c];
            }
        }
    });

    let threads = rayon::current_num_threads().max(1);
    let block_rows = h.div_ceil(threads).max(1);
    let block_count = h.div_ceil(block_rows);

    // Avoid cloning the entire plane (`buf.to_vec()`, 240.9 MB at 60MP) whenever
    // per-block vertical halos + rolling rings are strictly smaller than a full copy.
    if block_count.saturating_mul(radius.saturating_mul(3).saturating_add(1)) < h {
        let mut top_halos: Vec<Vec<f32>> = Vec::with_capacity(block_count);
        let mut bot_halos: Vec<Vec<f32>> = Vec::with_capacity(block_count);
        for bi in 0..block_count {
            let y_start = bi * block_rows;
            let y_end = (y_start + block_rows).min(h);
            let mut top = Vec::with_capacity(radius * stride);
            for k in 0..radius {
                let src_y = (y_start as isize - r + k as isize).clamp(0, hi - 1) as usize;
                top.extend_from_slice(&buf[src_y * stride..(src_y + 1) * stride]);
            }
            let mut bot = Vec::with_capacity(radius * stride);
            for k in 0..radius {
                let src_y = (y_end as isize + k as isize).clamp(0, hi - 1) as usize;
                bot.extend_from_slice(&buf[src_y * stride..(src_y + 1) * stride]);
            }
            top_halos.push(top);
            bot_halos.push(bot);
        }

        let ring_rows = radius + 1;
        buf.par_chunks_mut(block_rows * stride)
            .enumerate()
            .for_each(|(bi, block)| {
                let y_start = bi * block_rows;
                let rows_here = block.len() / stride;
                let y_end = y_start + rows_here;
                let top_halo = &top_halos[bi];
                let bot_halo = &bot_halos[bi];
                let mut sums = vec![0.0f32; stride];

                let read_halo_or_block = |iy: isize| -> &[f32] {
                    let clamped = iy.clamp(0, hi - 1);
                    if clamped < y_start as isize {
                        let k = (clamped - (y_start as isize - r)).clamp(0, r - 1) as usize;
                        &top_halo[k * stride..(k + 1) * stride]
                    } else if clamped >= y_end as isize {
                        let k = (clamped - y_end as isize).clamp(0, r - 1) as usize;
                        &bot_halo[k * stride..(k + 1) * stride]
                    } else {
                        let local = (clamped as usize) - y_start;
                        &block[local * stride..(local + 1) * stride]
                    }
                };

                for i in -r..=r {
                    let row_slice = read_halo_or_block(y_start as isize + i);
                    for (j, s) in sums.iter_mut().enumerate() {
                        *s += row_slice[j];
                    }
                }

                let mut ring = vec![0.0f32; ring_rows * stride];
                for yy in 0..rows_here {
                    let y = y_start + yy;
                    let base = yy * stride;
                    let ring_slot = (yy % ring_rows) * stride;
                    ring[ring_slot..ring_slot + stride]
                        .copy_from_slice(&block[base..base + stride]);

                    for (j, s) in sums.iter().enumerate() {
                        block[base + j] = *s * inv;
                    }

                    if yy + 1 < rows_here {
                        let add_y = (y as isize + r + 1).clamp(0, hi - 1);
                        let add_slice = if add_y >= y_end as isize {
                            let k = (add_y - y_end as isize) as usize;
                            &bot_halo[k * stride..(k + 1) * stride]
                        } else {
                            let local = (add_y as usize) - y_start;
                            &block[local * stride..(local + 1) * stride]
                        };

                        let sub_y = (y as isize - r).clamp(0, hi - 1);
                        let sub_slice = if sub_y < y_start as isize {
                            let k = (sub_y - (y_start as isize - r)) as usize;
                            &top_halo[k * stride..(k + 1) * stride]
                        } else {
                            let local = (sub_y as usize) - y_start;
                            let slot = (local % ring_rows) * stride;
                            &ring[slot..slot + stride]
                        };

                        for (j, s) in sums.iter_mut().enumerate() {
                            *s += add_slice[j] - sub_slice[j];
                        }
                    }
                }
            });
        return;
    }

    let src = buf.to_vec();
    buf.par_chunks_mut(block_rows * stride)
        .enumerate()
        .for_each(|(bi, block)| {
            let y_start = bi * block_rows;
            let rows_here = block.len() / stride;
            let mut sums = vec![0.0f32; stride];

            for i in -r..=r {
                let iy = (y_start as isize + i).clamp(0, hi - 1) as usize * stride;
                for (j, s) in sums.iter_mut().enumerate() {
                    *s += src[iy + j];
                }
            }

            for yy in 0..rows_here {
                let y = y_start + yy;
                let base = yy * stride;
                for (j, s) in sums.iter().enumerate() {
                    block[base + j] = *s * inv;
                }
                let add = ((y as isize + r + 1).clamp(0, hi - 1)) as usize * stride;
                let sub = ((y as isize - r).clamp(0, hi - 1)) as usize * stride;
                for (j, s) in sums.iter_mut().enumerate() {
                    *s += src[add + j] - src[sub + j];
                }
            }
        });
}

mod render;

pub use render::apply_lens_blur;

mod coc_field;

use coc_field::build_coc_field;

mod bokeh;

use bokeh::{blur_layer_bokeh, build_bokeh_kernel};

mod streaming;

pub use streaming::LensBlurRows;

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use image::{GrayImage, ImageFormat, Luma, Rgb, Rgba};
    use std::borrow::Cow;
    use std::io::Cursor;

    fn reference_box_filter(buf: &mut [f32], w: usize, h: usize, ch: usize, radius: usize) {
        let r = radius as isize;
        let inv = 1.0 / (2 * radius + 1) as f32;
        let stride = w * ch;
        let mut h_out = vec![0.0f32; buf.len()];
        for y in 0..h {
            for x in 0..w {
                for c in 0..ch {
                    let mut sum = 0.0f32;
                    for dx in -r..=r {
                        let ix = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                        sum += buf[y * stride + ix * ch + c];
                    }
                    h_out[y * stride + x * ch + c] = sum * inv;
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                for c in 0..ch {
                    let mut sum = 0.0f32;
                    for dy in -r..=r {
                        let iy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                        sum += h_out[iy * stride + x * ch + c];
                    }
                    buf[y * stride + x * ch + c] = sum * inv;
                }
            }
        }
    }

    #[test]
    fn dof_box_filter_halo_ring_matches_reference() {
        // Height 257 with radius 2 triggers the halo + rolling-ring path on <= 32 threads.
        let (w, h) = (37, 257);
        for ch in [1usize, 4usize] {
            for radius in [1usize, 2usize, 3usize] {
                let input: Vec<f32> = (0..w * h * ch)
                    .map(|i| ((i * 37 + 11) % 251) as f32 / 250.0)
                    .collect();
                let mut actual = input.clone();
                let mut expected = input;
                dof_box_filter(&mut actual, w, h, ch, radius);
                reference_box_filter(&mut expected, w, h, ch, radius);
                for (idx, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
                    assert!(
                        (a - e).abs() <= 1e-4,
                        "box filter mismatch ch={ch} r={radius} idx={idx}: actual={a} expected={e}"
                    );
                }
            }
        }
    }

    #[test]
    fn select_dof_working_downsample_eliminates_60mp_ds1_cliff() {
        // 60MP with small blur amount (1.5 -> max_radius ~1.71px) previously fell into ds=1 (8.52 GiB).
        let ds_small_60mp = render::select_dof_working_downsample(9504, 6336, 1.71);
        assert!(
            ds_small_60mp >= 4,
            "60MP working downsample must stay >= 4 (<= 4 MP), got ds={ds_small_60mp}"
        );
        // Normal preview (<= 4 MP) keeps ds=1 for crisp small-radius blur.
        assert_eq!(render::select_dof_working_downsample(1200, 800, 1.71), 1);
    }

    #[test]
    fn apply_lens_blur_preserves_alpha_and_borrows_float_inputs() {
        let mut depth = GrayImage::new(32, 24);
        for y in 0..24 {
            for x in 0..32 {
                depth.put_pixel(x, y, Luma([(x * 8).min(255) as u8]));
            }
        }
        let mut png_bytes = Vec::new();
        depth
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();
        let depth_b64 = format!("data:image/png;base64,{}", BASE64.encode(png_bytes));

        let adjustments = serde_json::json!({
            "lensBlurEnabled": true,
            "lensBlurAmount": 45.0,
            "lensBlurMinDepth": 40.0,
            "lensBlurMaxDepth": 60.0,
            "lensBlurDiffusion": 20.0,
            "lensBlurDepthMap": depth_b64,
        });

        let rgba_input = DynamicImage::ImageRgba32F(Rgba32FImage::from_fn(32, 24, |x, y| {
            Rgba([
                x as f32 / 31.0,
                y as f32 / 23.0,
                0.5,
                if x < 5 { 0.0 } else { 0.75 },
            ])
        }));
        let rgba_out = apply_lens_blur(Cow::Borrowed(&rgba_input), &adjustments);
        let out_buf = rgba_out
            .as_rgba32f()
            .expect("RGBA32F input must output RGBA32F directly");
        for y in 0..24 {
            for x in 0..32 {
                let expected_a = if x < 5 { 0.0 } else { 0.75 };
                assert_eq!(out_buf.get_pixel(x, y)[3], expected_a);
            }
        }

        let rgb_input = DynamicImage::ImageRgb32F(Rgb32FImage::from_fn(32, 24, |x, y| {
            Rgb([x as f32 / 31.0, y as f32 / 23.0, 0.5])
        }));
        let rgb_out = apply_lens_blur(Cow::Borrowed(&rgb_input), &adjustments);
        assert!(rgb_out.as_rgb32f().is_some());
    }
}
