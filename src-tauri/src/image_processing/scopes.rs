//! Histogram and waveform scopes.
//!
//! RGB and luma distributions at output levels, and the waveform/parade data
//! the editor scopes display.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::DynamicImage;
use image::GenericImageView;
use rayon::prelude::*;
use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct HistogramData {
    pub(super) red: Vec<f32>,
    pub(super) green: Vec<f32>,
    pub(super) blue: Vec<f32>,
    pub(super) luma: Vec<f32>,
}

pub fn calculate_histogram_from_image(image: &DynamicImage) -> Result<HistogramData, String> {
    let rgb = |pixel: &[u8]| Some([pixel[0], pixel[1], pixel[2]]);
    // An uncovered crop pixel does not contribute any samples, regardless of
    // the color stored in its RGB channels.
    let rgba = |pixel: &[u8]| (pixel[3] != 0).then(|| [pixel[0], pixel[1], pixel[2]]);
    let rgb_float = |pixel: &[f32]| {
        [pixel[0], pixel[1], pixel[2]].map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    let to_u8 = |value: u16| ((u32::from(value) + 128) / 257) as u8;

    let [red, green, blue, luma] = match image {
        DynamicImage::ImageRgb8(image) => histogram_counts::<3, _>(image.as_raw(), rgb),
        DynamicImage::ImageRgba8(image) => histogram_counts::<4, _>(image.as_raw(), rgba),
        DynamicImage::ImageRgb32F(image) => {
            histogram_counts::<3, _>(image.as_raw(), |pixel| Some(rgb_float(pixel)))
        }
        DynamicImage::ImageRgba32F(image) => histogram_counts::<4, _>(image.as_raw(), |pixel| {
            (pixel[3] > 0.0).then(|| rgb_float(pixel))
        }),
        DynamicImage::ImageRgba16(image) => histogram_counts::<4, _>(image.as_raw(), |pixel| {
            (pixel[3] != 0).then(|| [pixel[0], pixel[1], pixel[2]].map(to_u8))
        }),
        DynamicImage::ImageLumaA16(image) => histogram_counts::<2, _>(image.as_raw(), |pixel| {
            (pixel[1] != 0).then(|| [to_u8(pixel[0]); 3])
        }),
        _ => histogram_counts::<4, _>(image.to_rgba8().as_raw(), rgba),
    };

    // Keep relative RGB heights and leave empty bins at zero, including the
    // clipping endpoints. The tone curve displays luma on its own scale.
    let rgb_peak = red
        .iter()
        .chain(&green)
        .chain(&blue)
        .copied()
        .max()
        .unwrap_or(0);
    let luma_peak = luma.iter().copied().max().unwrap_or(0);
    let normalize = |bins: [u32; 256], peak: u32| {
        bins.into_iter()
            .map(|count| count as f32 / peak.max(1) as f32)
            .collect()
    };

    Ok(HistogramData {
        red: normalize(red, rgb_peak),
        green: normalize(green, rgb_peak),
        blue: normalize(blue, rgb_peak),
        luma: normalize(luma, luma_peak),
    })
}

fn histogram_counts<const CHANNELS: usize, T: Sync>(
    raw: &[T],
    sample: impl Fn(&[T]) -> Option<[u8; 3]> + Sync,
) -> [[u32; 256]; 4] {
    raw.par_chunks(CHANNELS * 4096)
        .fold(
            || [[0; 256]; 4],
            |mut counts, chunk| {
                let [red, green, blue, luma] = &mut counts;
                for pixel in chunk.chunks_exact(CHANNELS).filter_map(&sample) {
                    let [r, g, b] = pixel.map(usize::from);
                    red[r] += 1;
                    green[g] += 1;
                    blue[b] += 1;
                    luma[(r * 218 + g * 732 + b * 74) >> 10] += 1;
                }
                counts
            },
        )
        .reduce(
            || [[0; 256]; 4],
            |mut a, b| {
                for (a, b) in a.iter_mut().flatten().zip(b.into_iter().flatten()) {
                    *a += b;
                }
                a
            },
        )
}

#[cfg(test)]
mod histogram_tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    #[test]
    fn all_columns_contribute_to_one_rgb_scale() {
        let image = ImageBuffer::<Rgb<u8>, _>::from_raw(
            2,
            2,
            vec![128, 64, 32, 128, 96, 32, 128, 64, 32, 128, 32, 255],
        )
        .unwrap();

        let histogram = calculate_histogram_from_image(&DynamicImage::ImageRgb8(image)).unwrap();

        assert_eq!(histogram.red[128], 1.0);
        assert_eq!(histogram.green[64], 0.5);
        assert_eq!(histogram.green[96], 0.25);
        assert_eq!(histogram.blue[32], 0.75);
        assert_eq!(histogram.blue[254], 0.0);
        assert_eq!(histogram.blue[255], 0.25);
    }

    #[test]
    fn empty_crop_pixels_do_not_count_but_covered_black_does() {
        let image = ImageBuffer::<Rgba<u8>, _>::from_raw(
            4,
            1,
            vec![0, 0, 0, 0, 255, 128, 255, 0, 0, 0, 0, 255, 0, 64, 128, 1],
        )
        .unwrap();

        let histogram = calculate_histogram_from_image(&DynamicImage::ImageRgba8(image)).unwrap();

        assert_eq!(histogram.red[0], 1.0);
        assert_eq!(histogram.red[255], 0.0);
        assert_eq!(histogram.green[0], 0.5);
        assert_eq!(histogram.green[64], 0.5);
        assert_eq!(histogram.green[128], 0.0);
        assert_eq!(histogram.blue[128], 0.5);
        assert_eq!(histogram.luma[0], 1.0);
        assert_eq!(histogram.luma[1], 0.0);
    }

    #[test]
    fn fully_transparent_image_has_no_histogram_samples() {
        let image = DynamicImage::new_rgba8(1, 1);

        let histogram = calculate_histogram_from_image(&image).unwrap();

        for bins in [
            histogram.red,
            histogram.green,
            histogram.blue,
            histogram.luma,
        ] {
            assert_eq!(bins, vec![0.0; 256]);
        }
    }

    #[test]
    fn float_levels_are_rounded_and_clamped_to_output_bins() {
        let image = ImageBuffer::<Rgb<f32>, _>::from_pixel(1, 1, Rgb([0.5, 1.1, -0.1]));

        let histogram = calculate_histogram_from_image(&DynamicImage::ImageRgb32F(image)).unwrap();

        assert_eq!(histogram.red[127], 0.0);
        assert_eq!(histogram.red[128], 1.0);
        assert_eq!(histogram.green[255], 1.0);
        assert_eq!(histogram.blue[0], 1.0);
    }
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WaveformData {
    pub rgb: String,
    pub luma: String,
    pub parade: String,
    pub vectorscope: String,
    pub width: u32,
    pub height: u32,
}

pub fn calculate_waveform_from_image(
    image: &DynamicImage,
    active_channel: Option<&str>,
) -> Result<WaveformData, String> {
    const W: usize = 256;
    const H: usize = 256;

    let (orig_w, orig_h) = image.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Err("Image has zero dimensions.".to_string());
    }

    let do_rgb = active_channel.is_none() || active_channel == Some("rgb");
    let do_luma =
        active_channel.is_none() || active_channel == Some("luma") || active_channel == Some("rgb");
    let do_parade = active_channel.is_none() || active_channel == Some("parade");
    let do_vectorscope = active_channel.is_none() || active_channel == Some("vectorscope");

    let mut red_bins = if do_rgb { vec![0u32; W * H] } else { vec![] };
    let mut green_bins = if do_rgb { vec![0u32; W * H] } else { vec![] };
    let mut blue_bins = if do_rgb { vec![0u32; W * H] } else { vec![] };
    let mut luma_bins = if do_luma { vec![0u32; W * H] } else { vec![] };
    let mut parade_bins = if do_parade { vec![0u32; W * H] } else { vec![] };
    let mut vector_bins = if do_vectorscope {
        vec![0u32; W * H]
    } else {
        vec![]
    };

    let x_scale = W as f32 / orig_w as f32;
    let mut x_buckets = vec![0usize; orig_w as usize];

    let mut x_buckets_parade_r = vec![0usize; orig_w as usize];
    let mut x_buckets_parade_g = vec![0usize; orig_w as usize];
    let mut x_buckets_parade_b = vec![0usize; orig_w as usize];

    for x in 0..(orig_w as usize) {
        x_buckets[x] = ((x as f32 * x_scale) as usize).min(W - 1);
        if do_parade {
            let relative_x = x as f32 / orig_w as f32;
            x_buckets_parade_r[x] = (relative_x * 82.0) as usize % 82;
            x_buckets_parade_g[x] = 87 + (relative_x * 82.0) as usize % 82;
            x_buckets_parade_b[x] = 174 + (relative_x * 82.0) as usize % 82;
        }
    }

    let mut process_pixel = |r: u8, g: u8, b: u8, out_x: usize, orig_x: usize| {
        if do_rgb {
            red_bins[(255 - r as usize) * W + out_x] += 1;
            green_bins[(255 - g as usize) * W + out_x] += 1;
            blue_bins[(255 - b as usize) * W + out_x] += 1;
        }
        if do_luma {
            let l = ((r as u32 * 218 + g as u32 * 732 + b as u32 * 74) >> 10).min(255) as usize;
            luma_bins[(255 - l) * W + out_x] += 1;
        }
        if do_parade {
            parade_bins[(255 - r as usize) * W + x_buckets_parade_r[orig_x]] += 1;
            parade_bins[(255 - g as usize) * W + x_buckets_parade_g[orig_x]] += 1;
            parade_bins[(255 - b as usize) * W + x_buckets_parade_b[orig_x]] += 1;
        }
        if do_vectorscope {
            let r_f = r as f32;
            let g_f = g as f32;
            let b_f = b as f32;

            let mut cb = (-0.1146 * r_f - 0.3854 * g_f + 0.5 * b_f) * 0.836;
            let mut cr = (0.5 * r_f - 0.4542 * g_f - 0.0458 * b_f) * 0.836;

            let dist_sq = cb * cb + cr * cr;
            if dist_sq > 16129.0 {
                let scale = 127.0 / dist_sq.sqrt();
                cb *= scale;
                cr *= scale;
            }

            let vx = (cb + 128.0).clamp(0.0, 255.0) as usize;
            let vy = (128.0 - cr).clamp(0.0, 255.0) as usize;
            vector_bins[vy * W + vx] += 1;
        }
    };

    match image {
        DynamicImage::ImageRgb32F(f32_img) => {
            let raw = f32_img.as_raw();
            let stride = orig_w as usize * 3;
            for y in 0..(orig_h as usize) {
                let row = y * stride;
                for (x, &x_bucket) in x_buckets.iter().enumerate() {
                    let i = row + x * 3;
                    process_pixel(
                        (raw[i].clamp(0.0, 1.0) * 255.0) as u8,
                        (raw[i + 1].clamp(0.0, 1.0) * 255.0) as u8,
                        (raw[i + 2].clamp(0.0, 1.0) * 255.0) as u8,
                        x_bucket,
                        x,
                    );
                }
            }
        }
        _ => {
            let rgb = image.to_rgb8();
            let raw = rgb.as_raw();
            let stride = orig_w as usize * 3;
            for y in 0..(orig_h as usize) {
                let row = y * stride;
                for (x, &x_bucket) in x_buckets.iter().enumerate() {
                    let i = row + x * 3;
                    process_pixel(raw[i], raw[i + 1], raw[i + 2], x_bucket, x);
                }
            }
        }
    }

    let build_lut = |bins: &[u32], do_calc: bool| -> (Vec<u8>, u32) {
        if !do_calc {
            return (vec![0; 1], 0);
        }
        let max_val = *bins.iter().max().unwrap_or(&0);
        if max_val == 0 {
            return (vec![0; 1], 0);
        }
        let scale = 255.0 / (1.0 + max_val as f32).ln();
        let lut = (0..=max_val)
            .map(|v| {
                if v == 0 {
                    0
                } else {
                    ((1.0 + v as f32).ln() * scale) as u8
                }
            })
            .collect();
        (lut, max_val)
    };

    let (lut_r, max_r) = build_lut(&red_bins, do_rgb);
    let (lut_g, max_g) = build_lut(&green_bins, do_rgb);
    let (lut_b, max_b) = build_lut(&blue_bins, do_rgb);
    let (lut_l, max_l) = build_lut(&luma_bins, do_luma);
    let (lut_p, max_p) = build_lut(&parade_bins, do_parade);
    let (lut_v, max_v) = build_lut(&vector_bins, do_vectorscope);

    let pixel_count = W * H;
    let byte_count = pixel_count * 4;

    let mut rgba_rgb = if do_rgb {
        vec![0u8; byte_count]
    } else {
        vec![]
    };
    let mut rgba_luma = if do_luma {
        vec![0u8; byte_count]
    } else {
        vec![]
    };
    let mut rgba_parade = if do_parade {
        vec![0u8; byte_count]
    } else {
        vec![]
    };
    let mut rgba_vector = if do_vectorscope {
        vec![0u8; byte_count]
    } else {
        vec![]
    };

    for i in 0..pixel_count {
        let x = i % W;
        let y = i / W;
        let off = i * 4;

        if do_rgb {
            let r = if red_bins[i] <= max_r {
                lut_r[red_bins[i] as usize]
            } else {
                0
            };
            let g = if green_bins[i] <= max_g {
                lut_g[green_bins[i] as usize]
            } else {
                0
            };
            let b = if blue_bins[i] <= max_b {
                lut_b[blue_bins[i] as usize]
            } else {
                0
            };
            if r > 0 || g > 0 || b > 0 {
                rgba_rgb[off] = r;
                rgba_rgb[off + 1] = g;
                rgba_rgb[off + 2] = b;
                rgba_rgb[off + 3] = r.max(g).max(b);
            }
        }

        if do_luma && luma_bins[i] > 0 && luma_bins[i] <= max_l {
            let l = lut_l[luma_bins[i] as usize];
            rgba_luma[off] = 255;
            rgba_luma[off + 1] = 255;
            rgba_luma[off + 2] = 255;
            rgba_luma[off + 3] = l;
        }

        if do_parade && parade_bins[i] > 0 && parade_bins[i] <= max_p {
            let bright = lut_p[parade_bins[i] as usize];
            if x < 82 {
                rgba_parade[off] = 255;
                rgba_parade[off + 3] = bright;
            } else if (87..169).contains(&x) {
                rgba_parade[off + 1] = 255;
                rgba_parade[off + 3] = bright;
            } else if x >= 174 {
                rgba_parade[off + 2] = 255;
                rgba_parade[off + 3] = bright;
            }
        }

        if do_vectorscope {
            let val = vector_bins[i];

            let dx = x as f32 - 128.0;
            let dy = 128.0 - y as f32;
            let min_d = dx.abs().min(dy.abs());
            let dist = (dx * dx + dy * dy).sqrt();

            if val > 0 && val <= max_v {
                let bright = lut_v[val as usize];

                let y_mid = 128.0;
                rgba_vector[off] = (y_mid + 1.402 * (dy / 0.836)).clamp(0.0, 255.0) as u8;
                rgba_vector[off + 1] = (y_mid - 0.344136 * (dx / 0.836) - 0.714136 * (dy / 0.836))
                    .clamp(0.0, 255.0) as u8;
                rgba_vector[off + 2] = (y_mid + 1.772 * (dx / 0.836)).clamp(0.0, 255.0) as u8;
                rgba_vector[off + 3] = bright;
            } else if min_d <= 1.0 {
                let alpha = (40.0 - min_d * 30.0).clamp(0.0, 255.0) as u8;
                rgba_vector[off] = 255;
                rgba_vector[off + 1] = 255;
                rgba_vector[off + 2] = 255;
                rgba_vector[off + 3] = alpha;
            } else if (dist - 127.0).abs() < 0.8 || (dist - 64.0).abs() < 0.8 {
                rgba_vector[off] = 255;
                rgba_vector[off + 1] = 255;
                rgba_vector[off + 2] = 255;
                rgba_vector[off + 3] = 15;
            } else if dx < 0.0 && dy > 0.0 && (dy + 1.53 * dx).abs() < 1.0 {
                rgba_vector[off] = 255;
                rgba_vector[off + 1] = 200;
                rgba_vector[off + 2] = 150;
                rgba_vector[off + 3] = 120;
            }
        }
    }

    Ok(WaveformData {
        rgb: if do_rgb {
            BASE64.encode(&rgba_rgb)
        } else {
            String::new()
        },
        luma: if do_luma {
            BASE64.encode(&rgba_luma)
        } else {
            String::new()
        },
        parade: if do_parade {
            BASE64.encode(&rgba_parade)
        } else {
            String::new()
        },
        vectorscope: if do_vectorscope {
            BASE64.encode(&rgba_vector)
        } else {
            String::new()
        },
        width: W as u32,
        height: H as u32,
    })
}
