//! RAW artifact removal and gentle detail enhancement.
//!
//! Luma/chroma processing of a demosaiced float buffer before editing.

use image::DynamicImage;
use image::Rgb32FImage;
use rayon::prelude::*;

mod adaptive;
mod fringe;
mod grain;
mod multiscale;
mod nonlocal;
mod spatial;
mod wavelet;

#[inline(always)]
pub(super) fn rgb_to_yc_only(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let cb = -0.168736 * r - 0.331264 * g + 0.5 * b;
    let cr = 0.5 * r - 0.418688 * g - 0.081312 * b;
    (y, cb, cr)
}

#[inline(always)]
pub(super) fn yc_to_rgb(y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
    let r = y + 1.402 * cr;
    let g = y - 0.344136 * cb - 0.714136 * cr;
    let b = y + 1.772 * cb;
    (r, g, b)
}

pub fn remove_raw_artifacts_and_enhance(
    image: &mut DynamicImage,
    color_nr_inv_sigma: f32,
    sharpening_amount: f32,
) {
    if let Some(buffer) = image.as_mut_rgb32f() {
        enhance_rgb32f_buffer(buffer, color_nr_inv_sigma, sharpening_amount);
        return;
    }

    let mut buffer = image.to_rgb32f();
    enhance_rgb32f_buffer(&mut buffer, color_nr_inv_sigma, sharpening_amount);
    *image = DynamicImage::ImageRgb32F(buffer);
}

pub(super) fn enhance_rgb32f_buffer(
    buffer: &mut Rgb32FImage,
    color_nr_inv_sigma: f32,
    sharpening_amount: f32,
) {
    enhance_buffer(buffer, color_nr_inv_sigma, sharpening_amount, None, 0);
}

pub(crate) fn enhance_sensor_rgb(
    buffer: &mut Rgb32FImage,
    amount: f32,
    sharpening: f32,
    iso: u32,
    version: u32,
) {
    enhance_buffer(
        buffer,
        amount.clamp(0.0, 1.0),
        sharpening,
        Some(iso),
        version,
    );
}

fn enhance_buffer(
    buffer: &mut Rgb32FImage,
    color_nr_inv_sigma: f32,
    sharpening_amount: f32,
    sensor_iso: Option<u32>,
    version: u32,
) {
    let w = buffer.width() as usize;
    let h = buffer.height() as usize;
    if w == 0 || h == 0 {
        return;
    }

    if sensor_iso.is_some_and(|iso| iso <= 400) {
        enhance_low_iso(buffer, color_nr_inv_sigma, sharpening_amount, version);
        return;
    }
    let mut ycbcr_buffer = vec![0.0f32; w * h * 3];
    fill_guide(&mut ycbcr_buffer, buffer.as_raw());

    if let Some(iso) = sensor_iso {
        if color_nr_inv_sigma > 0.0 {
            let noise = ((iso.max(400) as f32 / 400.0).log2() / 4.0).clamp(0.0, 1.0);
            let strength = (color_nr_inv_sigma * 2.0).min(1.0);
            let sigma = (0.009 + 0.027 * noise) * (0.5 + color_nr_inv_sigma);
            filter_sensor_chroma::<true>(
                buffer.as_mut(),
                w,
                0,
                &ycbcr_buffer,
                strength,
                sigma,
                1,
                version >= 14,
            );
            // At high ISO, demosaicing spreads chroma noise over several
            // pixels. Filter this residual on a wider grid, reusing the
            // original luma and the same allocation for the second pass.
            if noise > 0.0 {
                ycbcr_buffer
                    .par_chunks_mut(3)
                    .zip(buffer.as_raw().par_chunks(3))
                    .for_each(|(dst, p)| {
                        let (_, cb, cr) = rgb_to_yc_only(p[0], p[1], p[2]);
                        dst[1] = cb;
                        dst[2] = cr;
                    });
                filter_sensor_chroma::<true>(
                    buffer.as_mut(),
                    w,
                    0,
                    &ycbcr_buffer,
                    strength * noise.sqrt(),
                    sigma * 0.8,
                    3,
                    false,
                );
                if version >= 7 {
                    // Widen only the coarse chroma affinity at high ISO.
                    // Keep the two fine passes and the user's strength intact.
                    let coarse_sigma = if version >= 13 && iso > 1600 {
                        sigma * (1. + 0.09 * (noise * 4. - 2.).min(1.))
                    } else {
                        sigma
                    };
                    multiscale::reduce_color_noise(buffer, strength, noise, coarse_sigma);
                }
            }
        }
    } else if color_nr_inv_sigma > 0.0 {
        let base_inv_sigma = color_nr_inv_sigma;
        const OFFSETS: [isize; 3] = [-5, -1, 3];
        const OFFSET_SQUARES: [f32; 3] = [25.0, 1.0, 9.0];

        buffer
            .par_chunks_mut(w * 3)
            .enumerate()
            .for_each(|(y, row)| {
                let row_offset = y * w;
                let h_isize = h as isize;
                let w_isize = w as isize;
                let y_isize = y as isize;

                for x in 0..w {
                    let center_idx = (row_offset + x) * 3;

                    let cy = ycbcr_buffer[center_idx];
                    let ccb = ycbcr_buffer[center_idx + 1];
                    let ccr = ycbcr_buffer[center_idx + 2];

                    let mut cb_sum = 0.0;
                    let mut cr_sum = 0.0;
                    let mut w_sum = 0.0;

                    for (ki, &ky) in OFFSETS.iter().enumerate() {
                        let sy = y_isize + ky;
                        if sy < 0 || sy >= h_isize {
                            continue;
                        }

                        let neighbor_row_idx = (sy as usize) * w;
                        let ky_sq_div_50 = OFFSET_SQUARES[ki] * 0.02;

                        for (kj, &kx) in OFFSETS.iter().enumerate() {
                            let sx = (x as isize) + kx;
                            if sx < 0 || sx >= w_isize {
                                continue;
                            }

                            let neighbor_idx = (neighbor_row_idx + sx as usize) * 3;

                            let neighbor_y = ycbcr_buffer[neighbor_idx];
                            let y_diff = (cy - neighbor_y).abs();

                            let val = y_diff * base_inv_sigma;
                            let spatial_penalty = OFFSET_SQUARES[kj] * 0.02 + ky_sq_div_50;

                            let weight = 1.0 / (1.0 + val * val + spatial_penalty);

                            cb_sum += ycbcr_buffer[neighbor_idx + 1] * weight;
                            cr_sum += ycbcr_buffer[neighbor_idx + 2] * weight;
                            w_sum += weight;
                        }
                    }

                    let (out_cb, out_cr) = if w_sum > 1e-4 {
                        let inv_w_sum = 1.0 / w_sum;
                        let filtered_cb = cb_sum * inv_w_sum;
                        let filtered_cr = cr_sum * inv_w_sum;

                        let orig_mag_sq = ccb * ccb + ccr * ccr;
                        let filt_mag_sq = filtered_cb * filtered_cb + filtered_cr * filtered_cr;

                        if filt_mag_sq > orig_mag_sq && orig_mag_sq > 1e-12 {
                            let scale = (orig_mag_sq / filt_mag_sq).sqrt();
                            (filtered_cb * scale, filtered_cr * scale)
                        } else {
                            (filtered_cb, filtered_cr)
                        }
                    } else {
                        (ccb, ccr)
                    };

                    let (r, g, b) = yc_to_rgb(cy, out_cb, out_cr);

                    let o = x * 3;
                    row[o] = r.clamp(0.0, 1.0);
                    row[o + 1] = g.clamp(0.0, 1.0);
                    row[o + 2] = b.clamp(0.0, 1.0);
                }
            });
    }

    if version >= 6
        && let Some(iso) = sensor_iso.filter(|&iso| iso > 400)
    {
        filter_sensor_luma(buffer, &mut ycbcr_buffer, sharpening_amount, iso, version);
        if version >= 19 && iso > 1600 {
            spatial::refine(buffer, &mut ycbcr_buffer, iso, sharpening_amount, version);
            if version >= 23 {
                adaptive::chroma(buffer, &mut ycbcr_buffer, iso, color_nr_inv_sigma);
            }
        }
    } else if sharpening_amount > 0.0 {
        apply_gentle_detail_enhance(
            buffer.as_mut(),
            w,
            0,
            &ycbcr_buffer,
            sharpening_amount,
            sensor_iso.is_some(),
        );
    }
}

fn fill_guide(dst: &mut [f32], rgb: &[f32]) {
    dst.par_chunks_mut(3072)
        .zip(rgb.par_chunks(3072))
        .for_each(|(row, pixels)| {
            for (dest, p) in row.chunks_exact_mut(3).zip(pixels.chunks_exact(3)) {
                let (y, cb, cr) = rgb_to_yc_only(p[0], p[1], p[2]);
                dest.copy_from_slice(&[y, cb, cr]);
            }
        });
}

// At base ISO both operators read the original guide, with a maximum
// radius of three. Carry the overlap forward before overwriting RGB.
fn enhance_low_iso(buffer: &mut Rgb32FImage, nr: f32, sharp: f32, version: u32) {
    if nr <= 0. && sharp <= 0. {
        return;
    }
    const BAND: usize = 128;
    const HALO: usize = 3;
    let (w, h) = (buffer.width() as usize, buffer.height() as usize);
    let row = w * 3;
    let mut guide = vec![0.; row * h.min(BAND + 2 * HALO)];
    let mut filled = 0;
    for first in (0..h).step_by(BAND) {
        let last = (first + BAND).min(h);
        let start = first.saturating_sub(HALO);
        let end = (last + HALO).min(h);
        let guide = &mut guide[..(end - start) * row];
        // The final strip may be smaller than the previous strip.
        fill_guide(
            &mut guide[(filled - start) * row..],
            &buffer.as_raw()[filled * row..end * row],
        );
        let rows = &mut buffer.as_mut()[first * row..last * row];
        if nr > 0. {
            filter_sensor_chroma::<true>(
                rows,
                w,
                first - start,
                guide,
                (nr * 2.).min(1.),
                0.009 * (0.5 + nr),
                1,
                version >= 14,
            );
        }
        if sharp > 0. {
            apply_gentle_detail_enhance(rows, w, first - start, guide, sharp, true);
        }
        filled = end;
        if last < h {
            guide.copy_within((last - HALO - start) * row.., 0);
        }
    }
}

fn apply_gentle_detail_enhance(
    output: &mut [f32],
    w: usize,
    first: usize,
    ycbcr_source: &[f32],
    amount: f32,
    extended: bool,
) {
    let h = ycbcr_source.len() / (3 * w);
    let mut temp_blur = vec![0.0; w * h];
    let radius = 2i32;

    temp_blur
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let row_offset = y * w;
            for (x, row_val) in row.iter_mut().enumerate() {
                let mut sum = 0.0;
                let mut count = 0;
                for kx in -radius..=radius {
                    let sx = (x as i32 + kx).clamp(0, (w as i32) - 1) as usize;
                    sum += ycbcr_source[(row_offset + sx) * 3];
                    count += 1;
                }
                *row_val = sum / count as f32;
            }
        });

    output
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(y, rgb_row)| {
            let y = first + y;
            for x in 0..w {
                let mut blur_sum = 0.0;
                let mut count = 0;
                for ky in -radius..=radius {
                    let sy = (y as i32 + ky).clamp(0, (h as i32) - 1) as usize;
                    blur_sum += temp_blur[sy * w + x];
                    count += 1;
                }
                let blurred_val = blur_sum / count as f32;

                let original_luma = ycbcr_source[(y * w + x) * 3];

                let detail = original_luma - blurred_val;

                let edge_strength = detail.abs();
                let adaptive_amount = if edge_strength > 0.1 {
                    amount * 0.3
                } else {
                    amount
                };
                let boost = detail * adaptive_amount;

                let r_idx = x * 3;
                let g_idx = r_idx + 1;
                let b_idx = r_idx + 2;

                let r = rgb_row[r_idx];
                let g = rgb_row[g_idx];
                let b = rgb_row[b_idx];

                if extended {
                    // Limit sharpening near black without clipping scene headroom.
                    let delta = boost.max(-r.min(g).min(b).max(0.0));
                    rgb_row[r_idx] = r + delta;
                    rgb_row[g_idx] = g + delta;
                    rgb_row[b_idx] = b + delta;
                    continue;
                }

                let new_r = r + boost;
                let new_g = g + boost;
                let new_b = b + boost;

                let max_val = new_r.max(new_g).max(new_b);
                let min_val = new_r.min(new_g).min(new_b);

                let scale = if max_val > 1.0 || min_val < 0.0 {
                    if max_val > 1.0 && min_val < 0.0 {
                        0.0
                    } else if max_val > 1.0 {
                        (1.0 - r.max(g).max(b)) / boost.max(0.001)
                    } else {
                        r.min(g).min(b) / (-boost).max(0.001)
                    }
                } else {
                    1.0
                };

                let safe_boost = boost * scale.clamp(0.0, 1.0);

                rgb_row[r_idx] = (r + safe_boost).clamp(0.0, 1.0);
                rgb_row[g_idx] = (g + safe_boost).clamp(0.0, 1.0);
                rgb_row[b_idx] = (b + safe_boost).clamp(0.0, 1.0);
            }
        });
}

// V10: estimate a two-pixel band from the lines on either side, without
// using the center sample for the estimate. A point impulse has no support
// there. Compare parallel responses before reinforcing the center detail.
#[inline]
fn supported_texture(src: &[f32], i: usize, row: usize, noise: f32, detail: f32) -> f32 {
    let response = |along: usize, across: usize| {
        let band = |j: usize| src[j] - 0.5 * (src[j - across] + src[j + across]);
        let a = band(i - along);
        let b = band(i + along);
        let center = band(i);
        if a * b <= 0. || center * a <= 0. || center * detail <= 0. {
            return 0.;
        }
        let shared = a.abs().min(b.abs()).min(center.abs());
        let signal = shared * shared;
        let disagreement = (a - b) * (a - b) + (center - 0.5 * (a + b)).powi(2);
        let confidence = signal / (signal + 0.4 * noise + disagreement);
        shared.min(detail.abs()) * confidence
    };
    let support = response(row, 6).max(response(3, 2 * row));
    support.copysign(detail)
}

// V6: reuse the two chroma slots after filtering for horizontal 5-tap
// moments. The vertical pass reads only immutable data, including at borders.
// A single detail gain replaces sharpening: attenuate residuals consistent
// with noise, restore the original sharpener only on real structure.
fn filter_sensor_luma(
    buffer: &mut Rgb32FImage,
    src: &mut [f32],
    sharpening: f32,
    iso: u32,
    version: u32,
) {
    let w = buffer.width() as usize;
    let h = buffer.height() as usize;
    let stops = (iso as f32 / 400.).log2();
    let strength = (stops / 3.).min(1.);
    let variance_scale = (iso as f32 / 6400.).min(2.);
    // V12 starts above ISO 1600 and reaches full weight at ISO 3200.
    let grain_weight = if version >= 12 {
        (stops - 2.).clamp(0., 1.)
    } else {
        0.
    };
    // V17 already removed a fraction of the variance before interpolation.
    // The old estimate would classify the remaining weak detail as noise.
    let variance_scale = if version >= 17 {
        variance_scale * (1. - 0.24 * grain_weight)
    } else {
        variance_scale
    };
    // Compensate for the non-local filter only on supported broad slopes.
    let broad_gain = if version >= 13 { 4.0 } else { 2.7 };
    let fine_gain = 1.45 + 2.65 * variance_scale.min(1.).powi(2);
    let wavelet_weight = ((stops - 1.) * 0.5).clamp(0., 1.);
    src.par_chunks_mut(3 * w).for_each(|row| {
        for x in 0..w {
            let mut sum = 0.;
            let mut squares = 0.;
            for k in 0..5 {
                let v = row[3 * (x + k).saturating_sub(2).min(w - 1)];
                sum += v;
                squares += v * v;
            }
            row[x * 3 + 1] = sum;
            row[x * 3 + 2] = squares;
        }
    });
    buffer
        .par_chunks_mut(3 * w)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, p) in row.chunks_exact_mut(3).enumerate() {
                let mut sum = 0.;
                let mut squares = 0.;
                for k in 0..5 {
                    let i = 3 * ((y + k).saturating_sub(2).min(h - 1) * w + x);
                    sum += src[i + 1];
                    squares += src[i + 2];
                }
                let mean = sum * 0.04;
                let variance = (squares * 0.04 - mean * mean).max(0.);
                let detail = src[(y * w + x) * 3] - mean;
                // Approximate read + shot variance in linear, pre-tone RGB.
                let noise = variance_scale * (0.000004 + 0.00085 * mean.clamp(0., 1.));
                let ratio = variance / noise;
                let mut smooth = strength / (1. + 0.65 * ratio * ratio);
                let mut line = 0.;
                if version >= 7 && ratio > 0.1 && x >= 2 && y >= 2 && x + 2 < w && y + 2 < h {
                    let confidence =
                        multiscale::line_confidence(src, (y * w + x) * 3, w * 3, noise);
                    line = confidence;
                    smooth *= 1. - confidence;
                }
                let boost = sharpening.max(0.) * if detail.abs() > 0.1 { 0.3 } else { 1. };
                let gain = boost * (1. - smooth) - 0.32 * smooth;
                // Suppress correlated clumps separately from fine grain.
                // Subtract the difference between a 3x3 binomial low-pass
                // and the 5x5 mean, gated by the same texture confidence.
                let mut correction = detail * gain;
                if version >= 8 && x >= 2 && y >= 2 && x + 2 < w && y + 2 < h {
                    let i = (y * w + x) * 3;
                    let binomial = |j: usize| src[j - 3] + 2. * src[j] + src[j + 3];
                    let local =
                        (binomial(i - 3 * w) + 2. * binomial(i) + binomial(i + 3 * w)) / 16.;
                    // A two-pixel stencil attenuates alternating samples
                    // without smearing the intermediate frequencies.
                    let ring = (src[i - 6] + src[i + 6] + src[i - 6 * w] + src[i + 6 * w]) * 0.25;
                    correction += smooth * (0.18 * (local - ring) - 0.28 * (local - mean));
                    if version >= 9 {
                        // Reduce correlated grain while retaining intermediate
                        // frequencies. The center is excluded from the ring.
                        correction += 0.12 * smooth * (local - ring);
                        // Only reinforce a coherent line, with a bounded
                        // residual. Honor the user's zero-sharpening setting.
                        let edge_gate = 1. / (1. + ratio * 0.10);
                        // Suppress one-pixel fluctuations independently of
                        // the wider band. Avoid smoothing a continuous ridge.
                        let adjacent =
                            (src[i - 3] + src[i + 3] + src[i - 3 * w] + src[i + 3 * w]) * 0.25;
                        correction -=
                            0.11 * strength * (1. - line) * edge_gate * (src[i] - adjacent);
                        correction += 0.60 * boost * strength * line * edge_gate * detail;
                        if version >= 10 && boost > 0. && ratio > 0.1 {
                            let texture = supported_texture(src, i, 3 * w, noise, detail);
                            // Roll off on strong edges. Limit the increment
                            // even for large user-selected sharpening amounts.
                            correction += 1.35 * boost.min(0.5) * strength * edge_gate * texture;
                        }
                        if version >= 11
                            && wavelet_weight > 0.
                            && x >= 3
                            && y >= 3
                            && x + 3 < w
                            && y + 3 < h
                        {
                            correction += wavelet_weight
                                * wavelet::correction(
                                    src,
                                    i,
                                    3 * w,
                                    wavelet::Neighborhood {
                                        low: local,
                                        noise,
                                        variance,
                                        line,
                                        sharpening: boost,
                                        grain_weight,
                                        fine_gain,
                                        adaptive: version >= 14,
                                        preserve_texture: version >= 17,
                                    },
                                );
                        }
                        if version >= 13
                            && grain_weight > 0.
                            && x >= 10
                            && y >= 10
                            && x + 10 < w
                            && y + 10 < h
                        {
                            correction += grain_weight
                                * nonlocal::correction(src, i, 3 * w, noise, ratio, line, boost);
                        }
                        if x >= 6 && y >= 6 && x + 6 < w && y + 6 < h && ratio < 8. {
                            // Four overlapping 5x5 means at 4px distance.
                            // Read the immutable horizontal sums. A large
                            // difference in any direction protects edges.
                            let mut broad = 0.;
                            let mut contrast = 0.;
                            let mut offsets = [0.; 4];
                            for (index, center) in [i - 12, i + 12, i - 12 * w, i + 12 * w]
                                .into_iter()
                                .enumerate()
                            {
                                let mut total = 0.;
                                for k in 0..5 {
                                    total += src[center + k * 3 * w - 6 * w + 1];
                                }
                                let residual = mean - 0.04 * total;
                                offsets[index] = residual;
                                broad += residual;
                                contrast += residual * residual;
                            }
                            let flat = 1. / (1. + contrast / (1.5 * noise));
                            correction -= 0.32 * smooth * flat * (0.25 * broad);
                            if grain_weight > 0. {
                                // An isolated clump changes the center but not the
                                // opposite neighbors. A ramp gives a large slope
                                // but zero broad residual, so it stays unchanged.
                                let [left, right, up, down] = offsets;
                                if version >= 18 {
                                    correction += grain_weight
                                        * grain::correction(
                                            src,
                                            i,
                                            3 * w,
                                            grain::Band {
                                                offsets,
                                                mean,
                                                local,
                                                noise,
                                                ratio,
                                                sharpening: boost,
                                            },
                                        );
                                }
                                let slope = (left - right).powi(2) + (up - down).powi(2);
                                let support = (slope / (contrast + 0.08 * noise)).min(1.);
                                let spread = 1. / (1. + ratio * ratio);
                                if version >= 17 && boost > 0. {
                                    // Recover the wider band only on a supported slope.
                                    // Opposite samples agree for an isolated clump,
                                    // while the broad residual vanishes on a pure ramp.
                                    let signal = contrast / (contrast + 0.50 * noise);
                                    let falloff =
                                        (1. - ratio / 8.) / (1. + contrast / (9. * noise));
                                    let gain =
                                        boost.min(0.5) * grain_weight * support * signal * falloff;
                                    correction += gain * 0.50 * (0.25 * broad);
                                }
                                correction += grain_weight
                                    * flat
                                    * spread
                                    * 0.25
                                    * broad
                                    * (boost.min(0.5) * broad_gain * support
                                        - 0.35 * (1. - support));
                            }
                        }
                    }
                }
                let delta = correction.max(-p[0].min(p[1]).min(p[2]).max(0.));
                for c in p {
                    *c += delta;
                }
            }
        });
}

// Symmetric sampling avoids the legacy (-5, -1, +3) grid's directional
// shift. Use the immutable luminance/chroma buffer also used for sharpening.
#[allow(clippy::too_many_arguments)]
fn filter_sensor_chroma<const SIMD: bool>(
    buffer: &mut [f32],
    w: usize,
    first: usize,
    src: &[f32],
    strength: f32,
    sigma: f32,
    stride: isize,
    repair_fringe: bool,
) {
    let h = src.len() / (3 * w);
    let radius = 3 * stride as usize;
    buffer
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(row_index, row)| {
            let y = first + row_index;
            let mut x = 0;
            while x < w {
                if SIMD && y >= radius && y + radius < h && x >= radius && x + 3 + radius < w {
                    let start = (y * w + x) * 3;
                    chroma_four(
                        &mut row[x * 3..x * 3 + 12],
                        src,
                        start,
                        w,
                        strength,
                        sigma,
                        stride,
                    );
                    if repair_fringe {
                        for k in 0..4 {
                            fringe::repair(
                                &mut row[(x + k) * 3..(x + k + 1) * 3],
                                src,
                                start + k * 3,
                                w,
                                strength,
                            );
                        }
                    }
                    x += 4;
                    continue;
                }
                let out = &mut row[x * 3..x * 3 + 3];
                let start = (y * w + x) * 3;
                let (l, cb, cr) = (src[start], src[start + 1], src[start + 2]);
                // Permit greater absolute variation as shot noise grows with signal.
                let variance = sigma * sigma * (0.15 + 4.0 * l.clamp(0.0, 1.0));
                let inv = 1.0 / variance;
                let (mut sum_b, mut sum_r, mut total) = (0.0, 0.0, 1.0);
                for dy in [-3isize, -1, 0, 1, 3] {
                    let sy = y.wrapping_add_signed(dy * stride);
                    if sy >= h {
                        continue;
                    }
                    for dx in [-3isize, -1, 0, 1, 3] {
                        let sx = x.wrapping_add_signed(dx * stride);
                        if sx >= w || (dx == 0 && dy == 0) {
                            continue;
                        }
                        let i = (sy * w + sx) * 3;
                        let dl = src[i] - l;
                        let db = src[i + 1] - cb;
                        let dr = src[i + 2] - cr;
                        // Reject both luminance edges and equal-luma color boundaries.
                        let distance = (dl * dl * 0.5 + db * db + dr * dr) * inv;
                        let weight =
                            1.0 / (1.0 + distance * distance + 0.028 * (dx * dx + dy * dy) as f32);
                        sum_b += db * weight;
                        sum_r += dr * weight;
                        total += weight;
                    }
                }
                let mix = strength / total;
                let (r, g, b) = yc_to_rgb(0.0, sum_b * mix, sum_r * mix);
                out[0] += r;
                out[1] += g;
                out[2] += b;
                if repair_fringe {
                    fringe::repair(out, src, start, w, strength);
                }
                x += 1;
            }
        });
}

// One lane per pixel. Accumulate neighbours in scalar order, including the
// same division and distance penalty, so there is no approximation of weights.
fn chroma_four(
    out: &mut [f32],
    src: &[f32],
    start: usize,
    w: usize,
    strength: f32,
    sigma: f32,
    stride: isize,
) {
    use wide::f32x4 as V;
    #[inline(always)]
    fn load(p: &[f32]) -> [V; 3] {
        let p = &p[..12];
        [
            V::new([p[0], p[3], p[6], p[9]]),
            V::new([p[1], p[4], p[7], p[10]]),
            V::new([p[2], p[5], p[8], p[11]]),
        ]
    }
    let [l, cb, cr] = load(&src[start..]);
    let inv = V::ONE / ((sigma * sigma) * (0.15 + 4.0 * l.clamp(V::ZERO, V::ONE)));
    let (mut sum_b, mut sum_r, mut total) = (V::ZERO, V::ZERO, V::ONE);
    for dy in [-3isize, -1, 0, 1, 3] {
        for dx in [-3isize, -1, 0, 1, 3] {
            if dx == 0 && dy == 0 {
                continue;
            }
            let i = start.wrapping_add_signed((dy * w as isize + dx) * 3 * stride);
            let [y, b, r] = load(&src[i..]);
            let (dl, db, dr) = (y - l, b - cb, r - cr);
            let distance = (dl * dl * 0.5 + db * db + dr * dr) * inv;
            let weight =
                V::ONE / (V::ONE + distance * distance + 0.028 * (dx * dx + dy * dy) as f32);
            sum_b += db * weight;
            sum_r += dr * weight;
            total += weight;
        }
    }
    let mix = V::splat(strength) / total;
    let b = (sum_b * mix).to_array();
    let r = (sum_r * mix).to_array();
    for (k, p) in out.chunks_exact_mut(3).enumerate() {
        let (red, green, blue) = yc_to_rgb(0., b[k], r[k]);
        p[0] += red;
        p[1] += green;
        p[2] += blue;
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;
    #[test]
    fn banded_and_simd_match_full_scalar_guide_bit_for_bit() {
        for (w, h) in [(1, 1), (5, 129), (33, 128), (57, 257), (78, 261)] {
            let original = Rgb32FImage::from_fn(w, h, |x, y| {
                image::Rgb(std::array::from_fn(|c| {
                    ((x * 47 + y * 23 + c as u32 * 31) % 127) as f32 / 103.
                }))
            });
            let mut guide = vec![0.; original.as_raw().len()];
            fill_guide(&mut guide, original.as_raw());
            for stride in [1, 3] {
                let mut actual = original.clone();
                let mut expected = original.clone();
                filter_sensor_chroma::<false>(
                    expected.as_mut(),
                    w as usize,
                    0,
                    &guide,
                    1.,
                    0.009,
                    stride,
                    true,
                );
                if stride == 1 {
                    apply_gentle_detail_enhance(
                        expected.as_mut(),
                        w as usize,
                        0,
                        &guide,
                        0.35,
                        true,
                    );
                    enhance_low_iso(&mut actual, 0.5, 0.35, 26);
                } else {
                    filter_sensor_chroma::<true>(
                        actual.as_mut(),
                        w as usize,
                        0,
                        &guide,
                        1.,
                        0.009,
                        stride,
                        true,
                    );
                }
                for (i, (a, b)) in expected.iter().zip(actual.iter()).enumerate() {
                    assert_eq!(
                        a.to_bits(),
                        b.to_bits(),
                        "{w}x{h} stride {stride}, sample {i}"
                    );
                }
            }
        }
    }
}
