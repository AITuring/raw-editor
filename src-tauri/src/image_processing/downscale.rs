//! Float-preserving image downscaling.
//!
//! Area-averaging resize used for previews and analysis images.

use image::DynamicImage;
use image::GenericImageView;
use image::Rgb32FImage;
use image::Rgba32FImage;
use rayon::prelude::*;

enum DownscaleRgbSource<'a> {
    Rgb32F(&'a [f32]),
    Rgba32F(&'a [f32]),
    Rgb8(&'a [u8]),
    Rgba8(&'a [u8]),
    Rgb16(&'a [u16]),
    Rgba16(&'a [u16]),
    Luma8(&'a [u8]),
    LumaA8(&'a [u8]),
    Luma16(&'a [u16]),
    LumaA16(&'a [u16]),
    ConvertedRgb32F(Rgb32FImage),
}

impl<'a> DownscaleRgbSource<'a> {
    fn from_image(image: &'a DynamicImage) -> Self {
        match image {
            DynamicImage::ImageRgb32F(buf) => Self::Rgb32F(buf.as_raw()),
            DynamicImage::ImageRgba32F(buf) => Self::Rgba32F(buf.as_raw()),
            DynamicImage::ImageRgb8(buf) => Self::Rgb8(buf.as_raw()),
            DynamicImage::ImageRgba8(buf) => Self::Rgba8(buf.as_raw()),
            DynamicImage::ImageRgb16(buf) => Self::Rgb16(buf.as_raw()),
            DynamicImage::ImageRgba16(buf) => Self::Rgba16(buf.as_raw()),
            DynamicImage::ImageLuma8(buf) => Self::Luma8(buf.as_raw()),
            DynamicImage::ImageLumaA8(buf) => Self::LumaA8(buf.as_raw()),
            DynamicImage::ImageLuma16(buf) => Self::Luma16(buf.as_raw()),
            DynamicImage::ImageLumaA16(buf) => Self::LumaA16(buf.as_raw()),
            _ => Self::ConvertedRgb32F(image.to_rgb32f()),
        }
    }

    #[inline(always)]
    fn rgba_at(&self, index: usize) -> [f32; 4] {
        const INV_U8: f32 = 1.0 / 255.0;
        const INV_U16: f32 = 1.0 / 65535.0;
        match self {
            Self::Rgba32F(raw) => std::array::from_fn(|channel| raw[index * 4 + channel]),
            Self::Rgba8(raw) => {
                std::array::from_fn(|channel| raw[index * 4 + channel] as f32 * INV_U8)
            }
            Self::Rgba16(raw) => {
                std::array::from_fn(|channel| raw[index * 4 + channel] as f32 * INV_U16)
            }
            Self::LumaA8(raw) => {
                let value = raw[index * 2] as f32 * INV_U8;
                [value, value, value, raw[index * 2 + 1] as f32 * INV_U8]
            }
            Self::LumaA16(raw) => {
                let value = raw[index * 2] as f32 * INV_U16;
                [value, value, value, raw[index * 2 + 1] as f32 * INV_U16]
            }
            _ => unreachable!("alpha-aware downscale requires an image with alpha"),
        }
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn accumulate_span(
        &self,
        row_pixel_offset: usize,
        x_in_start: usize,
        x_in_end: usize,
        x_wts: &[f32],
        w_y: f32,
        r_sum: &mut f32,
        g_sum: &mut f32,
        b_sum: &mut f32,
    ) {
        const INV_U8: f32 = 1.0 / 255.0;
        const INV_U16: f32 = 1.0 / 65535.0;

        match self {
            Self::Rgb32F(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 3..(row_pixel_offset + x_in_end) * 3];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(3)) {
                    let w = w_x * w_y;
                    let r = chunk[0].max(0.0);
                    let g = chunk[1].max(0.0);
                    let b = chunk[2].max(0.0);
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::ConvertedRgb32F(buf) => {
                let raw = buf.as_raw();
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 3..(row_pixel_offset + x_in_end) * 3];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(3)) {
                    let w = w_x * w_y;
                    let r = chunk[0].max(0.0);
                    let g = chunk[1].max(0.0);
                    let b = chunk[2].max(0.0);
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Rgba32F(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 4..(row_pixel_offset + x_in_end) * 4];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(4)) {
                    let w = w_x * w_y;
                    let r = chunk[0].max(0.0);
                    let g = chunk[1].max(0.0);
                    let b = chunk[2].max(0.0);
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Rgb8(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 3..(row_pixel_offset + x_in_end) * 3];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(3)) {
                    let w = w_x * w_y;
                    let r = chunk[0] as f32 * INV_U8;
                    let g = chunk[1] as f32 * INV_U8;
                    let b = chunk[2] as f32 * INV_U8;
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Rgba8(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 4..(row_pixel_offset + x_in_end) * 4];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(4)) {
                    let w = w_x * w_y;
                    let r = chunk[0] as f32 * INV_U8;
                    let g = chunk[1] as f32 * INV_U8;
                    let b = chunk[2] as f32 * INV_U8;
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Rgb16(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 3..(row_pixel_offset + x_in_end) * 3];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(3)) {
                    let w = w_x * w_y;
                    let r = chunk[0] as f32 * INV_U16;
                    let g = chunk[1] as f32 * INV_U16;
                    let b = chunk[2] as f32 * INV_U16;
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Rgba16(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 4..(row_pixel_offset + x_in_end) * 4];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(4)) {
                    let w = w_x * w_y;
                    let r = chunk[0] as f32 * INV_U16;
                    let g = chunk[1] as f32 * INV_U16;
                    let b = chunk[2] as f32 * INV_U16;
                    *r_sum += r * r * w;
                    *g_sum += g * g * w;
                    *b_sum += b * b * w;
                }
            }
            Self::Luma8(raw) => {
                let slice = &raw[row_pixel_offset + x_in_start..row_pixel_offset + x_in_end];
                for (&w_x, &luma) in x_wts.iter().zip(slice.iter()) {
                    let v = luma as f32 * INV_U8;
                    let e = v * v * w_x * w_y;
                    *r_sum += e;
                    *g_sum += e;
                    *b_sum += e;
                }
            }
            Self::LumaA8(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 2..(row_pixel_offset + x_in_end) * 2];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(2)) {
                    let v = chunk[0] as f32 * INV_U8;
                    let e = v * v * w_x * w_y;
                    *r_sum += e;
                    *g_sum += e;
                    *b_sum += e;
                }
            }
            Self::Luma16(raw) => {
                let slice = &raw[row_pixel_offset + x_in_start..row_pixel_offset + x_in_end];
                for (&w_x, &luma) in x_wts.iter().zip(slice.iter()) {
                    let v = luma as f32 * INV_U16;
                    let e = v * v * w_x * w_y;
                    *r_sum += e;
                    *g_sum += e;
                    *b_sum += e;
                }
            }
            Self::LumaA16(raw) => {
                let slice =
                    &raw[(row_pixel_offset + x_in_start) * 2..(row_pixel_offset + x_in_end) * 2];
                for (&w_x, chunk) in x_wts.iter().zip(slice.chunks_exact(2)) {
                    let v = chunk[0] as f32 * INV_U16;
                    let e = v * v * w_x * w_y;
                    *r_sum += e;
                    *g_sum += e;
                    *b_sum += e;
                }
            }
        }
    }
}

pub fn downscale_f32_image(image: &DynamicImage, nwidth: u32, nheight: u32) -> DynamicImage {
    downscale_f32(image, nwidth, nheight, false)
}

pub(crate) fn downscale_preview_image(
    image: &DynamicImage,
    nwidth: u32,
    nheight: u32,
) -> DynamicImage {
    downscale_f32(image, nwidth, nheight, image.color().has_alpha())
}

fn downscale_f32(
    image: &DynamicImage,
    nwidth: u32,
    nheight: u32,
    preserve_alpha: bool,
) -> DynamicImage {
    let start = std::time::Instant::now();

    let (width, height) = image.dimensions();
    if nwidth == 0 || nheight == 0 || (nwidth >= width && nheight >= height) {
        return image.clone();
    }

    let ratio = (nwidth as f32 / width as f32).min(nheight as f32 / height as f32);
    let new_w = (width as f32 * ratio).round() as u32;
    let new_h = (height as f32 * ratio).round() as u32;

    if new_w == 0 || new_h == 0 {
        return image.clone();
    }

    let x_ratio = width as f32 / new_w as f32;
    let y_ratio = height as f32 / new_h as f32;
    let width_usize = width as usize;

    let mut x_bounds = Vec::with_capacity(new_w as usize);
    let mut x_weights = Vec::new();
    for x_out in 0..new_w as usize {
        let x_start = x_out as f32 * x_ratio;
        let x_end = (x_out + 1) as f32 * x_ratio;
        let x_in_start = x_start.floor() as usize;
        let x_in_end = (x_end.ceil() as usize).min(width as usize);

        let weight_start_idx = x_weights.len();
        let mut w_sum = 0.0;
        let mut tmp_w = Vec::with_capacity(x_in_end.saturating_sub(x_in_start));

        let mut actual_start = x_in_end;
        let mut actual_end = x_in_start;

        for x_in in x_in_start..x_in_end {
            let overlap_start = x_start.max(x_in as f32);
            let overlap_end = x_end.min((x_in + 1) as f32);
            let w = (overlap_end - overlap_start).max(0.0);
            if w > 0.0 {
                actual_start = actual_start.min(x_in);
                actual_end = actual_end.max(x_in + 1);
                tmp_w.push(w);
                w_sum += w;
            }
        }

        if w_sum > 0.0 {
            let inv_w = 1.0 / w_sum;
            for w in tmp_w {
                x_weights.push(w * inv_w);
            }
            x_bounds.push((actual_start, actual_end, weight_start_idx));
        } else {
            x_bounds.push((0, 0, weight_start_idx));
        }
    }

    let mut y_bounds = Vec::with_capacity(new_h as usize);
    let mut y_weights = Vec::new();
    for y_out in 0..new_h as usize {
        let y_start = y_out as f32 * y_ratio;
        let y_end = (y_out + 1) as f32 * y_ratio;
        let y_in_start = y_start.floor() as usize;
        let y_in_end = (y_end.ceil() as usize).min(height as usize);

        let weight_start_idx = y_weights.len();
        let mut w_sum = 0.0;
        let mut tmp_w = Vec::with_capacity(y_in_end.saturating_sub(y_in_start));

        let mut actual_start = y_in_end;
        let mut actual_end = y_in_start;

        for y_in in y_in_start..y_in_end {
            let overlap_start = y_start.max(y_in as f32);
            let overlap_end = y_end.min((y_in + 1) as f32);
            let w = (overlap_end - overlap_start).max(0.0);
            if w > 0.0 {
                actual_start = actual_start.min(y_in);
                actual_end = actual_end.max(y_in + 1);
                tmp_w.push(w);
                w_sum += w;
            }
        }

        if w_sum > 0.0 {
            let inv_w = 1.0 / w_sum;
            for w in tmp_w {
                y_weights.push(w * inv_w);
            }
            y_bounds.push((actual_start, actual_end, weight_start_idx));
        } else {
            y_bounds.push((0, 0, weight_start_idx));
        }
    }

    let source = DownscaleRgbSource::from_image(image);
    if preserve_alpha {
        let mut out = Rgba32FImage::new(new_w, new_h);
        out.as_mut()
            .par_chunks_exact_mut(new_w as usize * 4)
            .enumerate()
            .for_each(|(y_out, row)| {
                let (y_start, y_end, y_offset) = y_bounds[y_out];
                let y_wts = &y_weights[y_offset..y_offset + y_end - y_start];

                for (out_pixel, &(x_start, x_end, x_offset)) in
                    row.chunks_exact_mut(4).zip(&x_bounds)
                {
                    let x_wts = &x_weights[x_offset..x_offset + x_end - x_start];
                    let mut squared_rgb = [0.0; 3];
                    let mut coverage = 0.0;

                    for (dy, &wy) in y_wts.iter().enumerate() {
                        let offset = (y_start + dy) * width_usize + x_start;
                        for (dx, &wx) in x_wts.iter().enumerate() {
                            let pixel = source.rgba_at(offset + dx);
                            let weight = pixel[3].clamp(0.0, 1.0) * wx * wy;
                            coverage += weight;
                            for (sum, channel) in squared_rgb.iter_mut().zip(pixel) {
                                *sum += channel.max(0.0).powi(2) * weight;
                            }
                        }
                    }

                    // Unpremultiply before taking the square root. Transparent input
                    // cannot darken the photograph at the edge of a resized preview.
                    if coverage > 0.0 {
                        for (channel, square) in out_pixel.iter_mut().zip(squared_rgb) {
                            *channel = (square / coverage).sqrt();
                        }
                        out_pixel[3] = coverage.min(1.0);
                    }
                }
            });
        log::info!("downscale_preview_image took {:.2?}", start.elapsed());
        return DynamicImage::ImageRgba32F(out);
    }

    let mut out_buf = vec![0.0f32; (new_w * new_h * 3) as usize];

    out_buf
        .par_chunks_exact_mut(new_w as usize * 3)
        .enumerate()
        .for_each(|(y_out, row)| {
            let (y_in_start, y_in_end, y_wt_offset) = y_bounds[y_out];
            let y_len = y_in_end - y_in_start;
            let y_wts = &y_weights[y_wt_offset..y_wt_offset + y_len];

            for (x_out, &(x_in_start, x_in_end, x_wt_offset)) in x_bounds.iter().enumerate() {
                let mut r_sum = 0.0;
                let mut g_sum = 0.0;
                let mut b_sum = 0.0;

                let x_len = x_in_end - x_in_start;
                let x_wts = &x_weights[x_wt_offset..x_wt_offset + x_len];

                for (dy, &w_y) in y_wts.iter().enumerate() {
                    let y_in = y_in_start + dy;
                    let row_pixel_offset = y_in * width_usize;
                    source.accumulate_span(
                        row_pixel_offset,
                        x_in_start,
                        x_in_end,
                        x_wts,
                        w_y,
                        &mut r_sum,
                        &mut g_sum,
                        &mut b_sum,
                    );
                }

                let out_idx = x_out * 3;
                row[out_idx] = r_sum.sqrt();
                row[out_idx + 1] = g_sum.sqrt();
                row[out_idx + 2] = b_sum.sqrt();
            }
        });

    let out = Rgb32FImage::from_raw(new_w, new_h, out_buf).expect("buffer size mismatch");
    let result = DynamicImage::ImageRgb32F(out);

    log::info!("downscale_f32_image took {:.2?}", start.elapsed());

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn downscaling_a_preview_keeps_transparent_edges_and_covered_color() {
        let input = DynamicImage::ImageRgba32F(Rgba32FImage::from_fn(6, 2, |x, _| match x {
            0..=2 => Rgba([0.2, 1.0, 0.2, 0.0]),
            _ => Rgba([0.8, 0.6, 0.4, 1.0]),
        }));

        let preview = downscale_preview_image(&input, 3, 1).into_rgba32f();
        assert_eq!(preview.dimensions(), (3, 1));
        assert_eq!(preview.get_pixel(0, 0).0, [0.0; 4]);
        for (actual, expected) in preview
            .get_pixel(1, 0)
            .0
            .into_iter()
            .zip([0.8, 0.6, 0.4, 0.5])
        {
            assert!((actual - expected).abs() < 1e-6);
        }
        assert_eq!(preview.get_pixel(2, 0).0, [0.8, 0.6, 0.4, 1.0]);
    }
}
