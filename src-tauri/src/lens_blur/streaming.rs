//! Streaming row-wise lens blur (`RM.2` P3) for full-resolution GPU export.
//!
//! Eliminates the full-resolution `luma_full` (4 B/px), `coc` (4 B/px), and `out`
//! (12–16 B/px) CPU planes (> 1.4 GiB at 60MP) by:
//! 1. Streaming a 5-row sliding window of source luma directly into the <= 1024px
//!    guided-filter model (`packed`, <= 11.2 MiB).
//! 2. Streaming a 7-row sliding window of despeckled CoC directly into the compact
//!    working-resolution bokeh layers (`<= 4 MP`).
//! 3. Implementing `GpuInputSource` so `GpuProcessor` pulls final upsampled RGBA
//!    f16 bands directly into GPU upload staging without ever materializing a
//!    full-resolution output image on CPU.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use half::f16;
use image::{DynamicImage, GenericImageView};
use rayon::prelude::*;

use crate::cache_utils::is_section_visible_with_legacy;
use crate::gpu_processing::GpuInputSource;

use super::coc_field::{build_guided_model, depth_to_signed_coc, dof_depth_to_f32, dof_med3};
use super::render::{dof_composite_stack, dof_tent, dof_to_energy, select_dof_working_downsample};
use super::{LensBlurSource, dof_box_filter, dof_smoothstep};

/// Streaming depth-of-field source that produces upsampled RGBA rows on demand
/// directly for GPU upload bands.
pub struct LensBlurRows<'a> {
    src: LensBlurSource<'a>,
    w: usize,
    h: usize,
    gw: usize,
    gh: usize,
    packed_guide: Vec<f32>,
    ww: usize,
    wh: usize,
    far_lin: Vec<f32>,
    near_lin: Vec<f32>,
    bloom: Vec<f32>,
    radii: [f32; 5],
    min_depth: f32,
    max_depth: f32,
    min_fade: f32,
    max_fade: f32,
    max_radius: f32,
    diffusion: f32,
    diffusion_on: bool,
}

impl<'a> LensBlurRows<'a> {
    /// Attempt to prepare a streaming lens-blur source for `image`.
    ///
    /// Returns `None` when lens blur is disabled, has invalid/empty parameters,
    /// or is a no-op (`blurred_px * 400 < w * h && diffusion <= 0.0`).
    pub fn try_new(image: &'a DynamicImage, adjustments: &serde_json::Value) -> Option<Self> {
        let lens_blur_visible = is_section_visible_with_legacy(adjustments, "lensBlur", "effects");
        if !adjustments["lensBlurEnabled"].as_bool().unwrap_or(false) || !lens_blur_visible {
            return None;
        }

        let depth_b64 = adjustments["lensBlurDepthMap"].as_str().unwrap_or("");
        if depth_b64.is_empty() {
            return None;
        }

        let amount = adjustments["lensBlurAmount"].as_f64().unwrap_or(50.0) as f32;
        if amount <= 0.0 {
            return None;
        }

        let b64_data = match depth_b64.find(',') {
            Some(idx) => &depth_b64[idx + 1..],
            None => depth_b64,
        };
        let decoded = BASE64.decode(b64_data).ok()?;
        let depth_map = image::load_from_memory(&decoded).ok()?.into_luma8();
        if depth_map.width() < 2 || depth_map.height() < 2 {
            return None;
        }

        let (w_u32, h_u32) = GenericImageView::dimensions(image);
        let (w, h) = (w_u32 as usize, h_u32 as usize);
        if w < 8 || h < 8 {
            return None;
        }

        let max_radius = (amount / 100.0) * (w.max(h) as f32) * 0.012;
        if max_radius < 0.35 {
            return None;
        }

        let shape = adjustments["lensBlurShape"].as_str().unwrap_or("circle");
        let min_depth = adjustments["lensBlurMinDepth"].as_f64().unwrap_or(20.0) as f32 / 100.0;
        let max_depth = adjustments["lensBlurMaxDepth"].as_f64().unwrap_or(100.0) as f32 / 100.0;
        let min_fade = adjustments["lensBlurMinFade"].as_f64().unwrap_or(15.0) as f32 / 100.0;
        let max_fade = adjustments["lensBlurMaxFade"].as_f64().unwrap_or(15.0) as f32 / 100.0;
        let diffusion = (adjustments["lensBlurDiffusion"].as_f64().unwrap_or(0.0) as f32 / 100.0)
            .clamp(0.0, 1.0);
        let cat_eye =
            (adjustments["lensBlurCatEye"].as_f64().unwrap_or(50.0) as f32 / 100.0).clamp(0.0, 1.0);
        let bokeh_boost =
            (adjustments["lensBlurBoost"].as_f64().unwrap_or(0.0) as f32 / 100.0).clamp(0.0, 1.0);

        let start = std::time::Instant::now();
        let src = LensBlurSource::from_image(image);
        let raw = src.raw();
        let ch = src.channels();

        // Step 1: Stream 5-row sliding luma box filter directly into <= 1024px guide plane
        // (avoids 240.9 MB full-resolution `luma_full` at 60MP).
        let scale = (1024.0 / w.max(h) as f32).min(1.0);
        let gw = ((w as f32 * scale).round() as usize).clamp(4, w);
        let gh = ((h as f32 * scale).round() as usize).clamp(4, h);
        let guide = build_streamed_guide(raw, ch, w, h, gw, gh);

        let depth_small = dof_depth_to_f32(&depth_map, gw, gh);
        let radius = ((gw.max(gh) as f32) * 0.015).round().max(2.0) as usize;
        let packed_guide = build_guided_model(&guide, &depth_small, gw, gh, radius);
        drop(guide);
        drop(depth_small);

        // Step 2: Stream 7-row sliding despeckled CoC directly into compact working-res
        // `base` + `coc_small` (<= 4 MP) while counting `blurred_px` (avoids 240.9 MB `coc`).
        let ds = select_dof_working_downsample(w, h, max_radius);
        let ww = (w / ds).max(4);
        let wh = (h / ds).max(4);

        let (base, coc_small, blurred_px) = downsample_fused_streamed(
            raw,
            ch,
            w,
            h,
            ww,
            wh,
            &packed_guide,
            gw,
            gh,
            min_depth,
            max_depth,
            min_fade,
            max_fade,
            max_radius,
        );

        if blurred_px * 400 < w * h && diffusion <= 0.0 {
            return None;
        }

        // Step 3: Build compact working-resolution far/near/bloom layers (same math as render.rs).
        let mut radii = [0.0f32; 5];
        for (k, r) in radii.iter_mut().enumerate() {
            *r = max_radius * (k as f32 / 4.0).powf(1.7);
        }

        let (far_rgb, far_a) = dof_composite_stack(
            &base,
            &coc_small,
            ww,
            wh,
            &radii,
            ds,
            shape,
            diffusion,
            cat_eye,
            bokeh_boost,
            false,
        );
        let (near_rgb, near_a) = dof_composite_stack(
            &base,
            &coc_small,
            ww,
            wh,
            &radii,
            ds,
            shape,
            diffusion,
            cat_eye,
            bokeh_boost,
            true,
        );

        let diffusion_on = diffusion > 1.0e-3;
        let bloom = if diffusion_on {
            let mut bl = vec![0.0f32; ww * wh * 4];
            bl.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
                px[0] = base[i * 3];
                px[1] = base[i * 3 + 1];
                px[2] = base[i * 3 + 2];
                px[3] = 1.0 - dof_tent(coc_small[i].abs(), &radii, 0);
            });
            let cap = (ww.min(wh) / 2).max(2);
            let br1 = (((max_radius / ds as f32) * 0.8).max(6.0) as usize).min(cap);
            let br2 = ((br1 * 2) / 3).max(3).min(cap);
            dof_box_filter(&mut bl, ww, wh, 4, br1);
            dof_box_filter(&mut bl, ww, wh, 4, br2);
            bl.par_chunks_exact_mut(4).for_each(|px| {
                px[0] = px[0].max(0.0).sqrt();
                px[1] = px[1].max(0.0).sqrt();
                px[2] = px[2].max(0.0).sqrt();
                px[3] = px[3].clamp(0.0, 1.0);
            });
            bl
        } else {
            Vec::new()
        };

        let mut far_lin = vec![0.0f32; ww * wh * 4];
        far_lin
            .par_chunks_exact_mut(4)
            .enumerate()
            .for_each(|(i, px)| {
                let a = far_a[i].clamp(0.0, 1.0);
                if a > 1.0e-4 {
                    let inv_a = 1.0 / a;
                    for c in 0..3 {
                        px[c] = (far_rgb[i * 3 + c] * inv_a).max(0.0).sqrt();
                    }
                } else {
                    for c in 0..3 {
                        px[c] = base[i * 3 + c].max(0.0).sqrt();
                    }
                }
                px[3] = dof_tent(coc_small[i].abs(), &radii, 0);
            });
        drop(far_rgb);
        drop(far_a);
        drop(base);
        drop(coc_small);

        let mut near_lin = vec![0.0f32; ww * wh * 4];
        near_lin
            .par_chunks_exact_mut(4)
            .enumerate()
            .for_each(|(i, px)| {
                let a = near_a[i].clamp(0.0, 1.0);
                if a > 1.0e-4 {
                    let inv_a = 1.0 / a;
                    for c in 0..3 {
                        px[c] = (near_rgb[i * 3 + c] * inv_a).max(0.0).sqrt() * a;
                    }
                }
                px[3] = a;
            });
        drop(near_rgb);
        drop(near_a);

        log::info!(
            "streamed lens blur prep ({}x{}, work {}x{}, ds={}, r_max {:.1}px) took {:.2?}",
            w,
            h,
            ww,
            wh,
            ds,
            max_radius,
            start.elapsed()
        );

        Some(Self {
            src,
            w,
            h,
            gw,
            gh,
            packed_guide,
            ww,
            wh,
            far_lin,
            near_lin,
            bloom,
            radii,
            min_depth,
            max_depth,
            min_fade,
            max_fade,
            max_radius,
            diffusion,
            diffusion_on,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    /// Bytes avoided by streaming instead of materializing `luma_full`, `coc`, and `out`.
    pub fn avoided_full_frame_bytes(&self) -> usize {
        let px = self.w.saturating_mul(self.h);
        // luma_full (4 B/px) + coc (4 B/px) + out (ch * 4 B/px)
        px.saturating_mul((2 + self.src.channels()).saturating_mul(4))
    }

    /// Compact working-layer bytes retained across GPU band streaming.
    pub fn retained_working_bytes(&self) -> usize {
        (self.packed_guide.len() + self.far_lin.len() + self.near_lin.len() + self.bloom.len())
            * std::mem::size_of::<f32>()
    }

    #[inline]
    fn eval_despeckled_coc_row(&self, y: usize, out: &mut [f32]) {
        let raw = self.src.raw();
        let ch = self.src.channels();
        // Horizontal-median CoC needs up to 3 rows (y-1, y, y+1); each raw CoC row needs
        // 5 horizontal-blurred luma rows (r-2..=r+2), so 7 source rows total: [y-3..=y+3].
        let y_min = y.saturating_sub(3);
        let y_max = (y + 3).min(self.h - 1);
        let span = y_max - y_min + 1;
        let mut hblur = vec![0.0f32; span * self.w];
        for (i, sy) in (y_min..=y_max).enumerate() {
            compute_hblur_luma_row(
                raw,
                ch,
                self.w,
                sy,
                &mut hblur[i * self.w..(i + 1) * self.w],
            );
        }

        let eval_hmed = |row_y: usize, dst: &mut [f32]| {
            let mut luma_row = vec![0.0f32; self.w];
            combine_vblur_5(&hblur, y_min, self.h, self.w, row_y, &mut luma_row);
            let mut coc_raw = vec![0.0f32; self.w];
            eval_guided_coc_row(
                &luma_row,
                &self.packed_guide,
                self.gw,
                self.gh,
                self.w,
                self.h,
                row_y,
                self.min_depth,
                self.max_depth,
                self.min_fade,
                self.max_fade,
                self.max_radius,
                &mut coc_raw,
            );
            despeckle_horiz_row(&coc_raw, dst);
        };

        if y == 0 || y == self.h - 1 {
            eval_hmed(y, out);
            return;
        }
        let mut up = vec![0.0f32; self.w];
        let mut cc = vec![0.0f32; self.w];
        let mut dn = vec![0.0f32; self.w];
        eval_hmed(y - 1, &mut up);
        eval_hmed(y, &mut cc);
        eval_hmed(y + 1, &mut dn);
        for (x, dst) in out.iter_mut().enumerate().take(self.w) {
            *dst = dof_med3(up[x], cc[x], dn[x]);
        }
    }

    fn composite_row_rgba_f32(&self, y: usize, coc_row: &[f32], output: &mut [f32]) {
        let raw = self.src.raw();
        let ch = self.src.channels();
        let sx = self.ww as f32 / self.w as f32;
        let sy = self.wh as f32 / self.h as f32;
        let veil = 0.75 * self.diffusion;

        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (self.wh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(self.wh - 1);
        let wy = fy - y0 as f32;
        let r0 = y0 * self.ww;
        let r1 = y1 * self.ww;
        let src_row = y * self.w * ch;

        for (x, &coc_val) in coc_row.iter().enumerate().take(self.w) {
            let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (self.ww - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(self.ww - 1);
            let wx = fx - x0 as f32;

            let i00 = (r0 + x0) * 4;
            let i10 = (r0 + x1) * 4;
            let i01 = (r1 + x0) * 4;
            let i11 = (r1 + x1) * 4;

            let mut fs = [0.0f32; 4];
            let mut ns = [0.0f32; 4];
            for c in 0..4 {
                let ft =
                    self.far_lin[i00 + c] + (self.far_lin[i10 + c] - self.far_lin[i00 + c]) * wx;
                let fb =
                    self.far_lin[i01 + c] + (self.far_lin[i11 + c] - self.far_lin[i01 + c]) * wx;
                fs[c] = ft + (fb - ft) * wy;

                let nt =
                    self.near_lin[i00 + c] + (self.near_lin[i10 + c] - self.near_lin[i00 + c]) * wx;
                let nb =
                    self.near_lin[i01 + c] + (self.near_lin[i11 + c] - self.near_lin[i01 + c]) * wx;
                ns[c] = nt + (nb - nt) * wy;
            }

            let fa = dof_tent(coc_val.abs(), &self.radii, 0).min(fs[3]);
            let na = ns[3].clamp(0.0, 1.0);
            let inv_na = 1.0 - na;

            let src_px = src_row + x * ch;
            let dst_px = x * 4;
            if self.diffusion_on {
                let mut bv = [0.0f32; 3];
                for (c, bv_c) in bv.iter_mut().enumerate() {
                    let bt = self.bloom[i00 + c] + (self.bloom[i10 + c] - self.bloom[i00 + c]) * wx;
                    let bb = self.bloom[i01 + c] + (self.bloom[i11 + c] - self.bloom[i01 + c]) * wx;
                    *bv_c = bt + (bb - bt) * wy;
                }
                let bt = self.bloom[i00 + 3] + (self.bloom[i10 + 3] - self.bloom[i00 + 3]) * wx;
                let bb = self.bloom[i01 + 3] + (self.bloom[i11 + 3] - self.bloom[i01 + 3]) * wx;
                let b_mask = bt + (bb - bt) * wy;
                let final_mask = dof_smoothstep(0.0, 1.0, b_mask.clamp(0.0, 1.0));
                let local_veil = veil * final_mask;
                let local_keep = 1.0 - (0.55 * self.diffusion * final_mask);
                for c in 0..3 {
                    let sharp = raw[src_px + c];
                    let mid = sharp * fa + fs[c] * (1.0 - fa);
                    let base_px = ns[c] + mid * inv_na;
                    output[dst_px + c] = (base_px * local_keep + bv[c] * local_veil).max(0.0);
                }
            } else {
                for c in 0..3 {
                    let sharp = raw[src_px + c];
                    let mid = sharp * fa + fs[c] * (1.0 - fa);
                    output[dst_px + c] = (ns[c] + mid * inv_na).max(0.0);
                }
            }
            output[dst_px + 3] = if ch == 4 { raw[src_px + 3] } else { 1.0 };
        }
    }
}

impl GpuInputSource for LensBlurRows<'_> {
    fn dimensions(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    fn write_rgba_f32_row(&self, y: u32, output: &mut [f32]) -> Result<(), String> {
        let row_y = y as usize;
        if row_y >= self.h {
            return Err(format!("lens blur row {row_y} out of bounds {}", self.h));
        }
        let needed = self.w * 4;
        if output.len() < needed {
            return Err("lens blur f32 row buffer too small".into());
        }
        let mut coc_row = vec![0.0f32; self.w];
        self.eval_despeckled_coc_row(row_y, &mut coc_row);
        self.composite_row_rgba_f32(row_y, &coc_row, &mut output[..needed]);
        Ok(())
    }

    fn write_rgba_f16_row(&self, y: u32, output: &mut [f16]) -> Result<(), String> {
        let needed = self.w * 4;
        if output.len() < needed {
            return Err("lens blur f16 row buffer too small".into());
        }
        let mut f32_row = vec![0.0f32; needed];
        self.write_rgba_f32_row(y, &mut f32_row)?;
        for (dst, &src) in output[..needed].iter_mut().zip(&f32_row) {
            *dst = f16::from_f32(src);
        }
        Ok(())
    }

    fn write_rgba_f16_band(
        &self,
        y: u32,
        rows: u32,
        row_stride_samples: usize,
        output: &mut [f16],
    ) -> Result<(), String> {
        if rows == 0 {
            return Ok(());
        }
        let y_start = y as usize;
        let row_count = rows as usize;
        if y_start >= self.h || row_count > self.h - y_start {
            return Err(format!(
                "lens blur band y={y_start} rows={row_count} outside height {}",
                self.h
            ));
        }
        let row_samples = self.w * 4;
        if row_stride_samples < row_samples {
            return Err("lens blur band stride smaller than one RGBA row".into());
        }
        let required = (row_count - 1) * row_stride_samples + row_samples;
        if output.len() < required {
            return Err("lens blur band output buffer too small".into());
        }

        // Precompute horizontal-blurred luma and horizontal-median CoC once for the
        // entire band + 3-row top/bottom halo (7-row window per output row).
        let raw = self.src.raw();
        let ch = self.src.channels();
        let h_min = y_start.saturating_sub(3);
        let h_max = (y_start + row_count - 1 + 3).min(self.h - 1);
        let h_span = h_max - h_min + 1;
        let mut hblur = vec![0.0f32; h_span * self.w];
        hblur
            .par_chunks_exact_mut(self.w)
            .enumerate()
            .for_each(|(i, dst)| {
                compute_hblur_luma_row(raw, ch, self.w, h_min + i, dst);
            });

        let c_min = y_start.saturating_sub(1);
        let c_max = (y_start + row_count - 1 + 1).min(self.h - 1);
        let c_span = c_max - c_min + 1;
        let mut coc_hmed = vec![0.0f32; c_span * self.w];
        coc_hmed
            .par_chunks_exact_mut(self.w)
            .enumerate()
            .for_each(|(i, dst)| {
                let row_y = c_min + i;
                let mut luma_row = vec![0.0f32; self.w];
                combine_vblur_5(&hblur, h_min, self.h, self.w, row_y, &mut luma_row);
                let mut coc_raw = vec![0.0f32; self.w];
                eval_guided_coc_row(
                    &luma_row,
                    &self.packed_guide,
                    self.gw,
                    self.gh,
                    self.w,
                    self.h,
                    row_y,
                    self.min_depth,
                    self.max_depth,
                    self.min_fade,
                    self.max_fade,
                    self.max_radius,
                    &mut coc_raw,
                );
                despeckle_horiz_row(&coc_raw, dst);
            });
        drop(hblur);

        output
            .par_chunks_mut(row_stride_samples)
            .take(row_count)
            .enumerate()
            .for_each(|(local_y, out_row)| {
                let row_y = y_start + local_y;
                let mut coc_row = vec![0.0f32; self.w];
                if row_y == 0 || row_y == self.h - 1 {
                    let idx = row_y - c_min;
                    coc_row.copy_from_slice(&coc_hmed[idx * self.w..(idx + 1) * self.w]);
                } else {
                    let up = (row_y - 1 - c_min) * self.w;
                    let cc = (row_y - c_min) * self.w;
                    let dn = (row_y + 1 - c_min) * self.w;
                    for (x, dst) in coc_row.iter_mut().enumerate().take(self.w) {
                        *dst = dof_med3(coc_hmed[up + x], coc_hmed[cc + x], coc_hmed[dn + x]);
                    }
                }
                let mut f32_row = vec![0.0f32; row_samples];
                self.composite_row_rgba_f32(row_y, &coc_row, &mut f32_row);
                for (dst, &src) in out_row[..row_samples].iter_mut().zip(&f32_row) {
                    *dst = f16::from_f32(src);
                }
            });

        Ok(())
    }
}

/// Horizontal 5-tap box filter (`radius = 2`) of `sqrt(max(luma, 0))` for a single source row.
#[inline]
fn compute_hblur_luma_row(raw: &[f32], ch: usize, w: usize, y: usize, out: &mut [f32]) {
    let base = y * w * ch;
    let mut luma = vec![0.0f32; w];
    for (x, dst) in luma.iter_mut().enumerate() {
        let i = base + x * ch;
        *dst = (0.2126 * raw[i] + 0.7152 * raw[i + 1] + 0.0722 * raw[i + 2])
            .max(0.0)
            .sqrt();
    }
    let wi = w as isize;
    let inv = 0.2f32;
    let mut sum = 0.0f32;
    for dx in -2isize..=2 {
        sum += luma[dx.clamp(0, wi - 1) as usize];
    }
    for (x, dst) in out.iter_mut().enumerate() {
        *dst = sum * inv;
        let add = (x as isize + 3).clamp(0, wi - 1) as usize;
        let sub = (x as isize - 2).clamp(0, wi - 1) as usize;
        sum += luma[add] - luma[sub];
    }
}

/// Vertical 5-tap box filter (`radius = 2`) from a contiguous `hblur` slice starting at `h_min`.
#[inline]
fn combine_vblur_5(hblur: &[f32], h_min: usize, h: usize, w: usize, y: usize, out: &mut [f32]) {
    let hi = h as isize;
    let mut rows = [0usize; 5];
    for (k, dy) in (-2isize..=2).enumerate() {
        let sy = (y as isize + dy).clamp(0, hi - 1) as usize;
        rows[k] = (sy - h_min) * w;
    }
    let inv = 0.2f32;
    for x in 0..w {
        let sum = hblur[rows[0] + x]
            + hblur[rows[1] + x]
            + hblur[rows[2] + x]
            + hblur[rows[3] + x]
            + hblur[rows[4] + x];
        out[x] = sum * inv;
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn eval_guided_coc_row(
    luma_row: &[f32],
    packed: &[f32],
    gw: usize,
    gh: usize,
    w: usize,
    h: usize,
    y: usize,
    min_depth: f32,
    max_depth: f32,
    min_fade: f32,
    max_fade: f32,
    max_radius: f32,
    out: &mut [f32],
) {
    let gx_scale = gw as f32 / w as f32;
    let gy_scale = gh as f32 / h as f32;
    let fy = ((y as f32 + 0.5) * gy_scale - 0.5).clamp(0.0, (gh - 1) as f32);
    let gy0 = fy.floor() as usize;
    let gy1 = (gy0 + 1).min(gh - 1);
    let wy = fy - gy0 as f32;
    let r0 = gy0 * gw;
    let r1 = gy1 * gw;

    for (x, dst) in out.iter_mut().enumerate() {
        let fx = ((x as f32 + 0.5) * gx_scale - 0.5).clamp(0.0, (gw - 1) as f32);
        let gx0 = fx.floor() as usize;
        let gx1 = (gx0 + 1).min(gw - 1);
        let wx = fx - gx0 as f32;

        let i00 = (r0 + gx0) * 4;
        let i10 = (r0 + gx1) * 4;
        let i01 = (r1 + gx0) * 4;
        let i11 = (r1 + gx1) * 4;

        let mut m = [0.0f32; 4];
        for (c, mc) in m.iter_mut().enumerate() {
            let top = packed[i00 + c] + (packed[i10 + c] - packed[i00 + c]) * wx;
            let bot = packed[i01 + c] + (packed[i11 + c] - packed[i01 + c]) * wx;
            *mc = top + (bot - top) * wy;
        }

        let d = (m[0] * luma_row[x] + m[1])
            .clamp(m[2], m[3])
            .clamp(0.0, 1.0);
        *dst = depth_to_signed_coc(d, min_depth, max_depth, min_fade, max_fade, max_radius);
    }
}

#[inline]
fn despeckle_horiz_row(src: &[f32], dst: &mut [f32]) {
    let w = src.len();
    if w < 3 {
        dst.copy_from_slice(src);
        return;
    }
    dst[0] = src[0];
    for x in 1..w - 1 {
        dst[x] = dof_med3(src[x - 1], src[x], src[x + 1]);
    }
    dst[w - 1] = src[w - 1];
}

/// Build the <= 1024px `guide` plane via row-band streaming without allocating full-res `luma_full`.
fn build_streamed_guide(
    raw: &[f32],
    ch: usize,
    w: usize,
    h: usize,
    gw: usize,
    gh: usize,
) -> Vec<f32> {
    let x_ratio = w as f32 / gw as f32;
    let y_ratio = h as f32 / gh as f32;
    let mut guide = vec![0.0f32; gw * gh];

    // Process guide rows in bounded vertical strips so temporary `hblur` stays <= a few MiB.
    const GUIDE_STRIP_ROWS: usize = 64;
    for gy_start in (0..gh).step_by(GUIDE_STRIP_ROWS) {
        let gy_end = (gy_start + GUIDE_STRIP_ROWS).min(gh);
        let sy_first = (gy_start as f32 * y_ratio).floor() as usize;
        let sy_last = (((gy_end as f32) * y_ratio).ceil() as usize)
            .min(h)
            .max(sy_first + 1)
            - 1;
        let h_min = sy_first.saturating_sub(2);
        let h_max = (sy_last + 2).min(h - 1);
        let h_span = h_max - h_min + 1;

        let mut hblur = vec![0.0f32; h_span * w];
        hblur
            .par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(i, dst)| {
                compute_hblur_luma_row(raw, ch, w, h_min + i, dst);
            });

        guide[gy_start * gw..gy_end * gw]
            .par_chunks_exact_mut(gw)
            .enumerate()
            .for_each(|(local_gy, row)| {
                let gy = gy_start + local_gy;
                let sy0 = (gy as f32 * y_ratio).floor() as usize;
                let sy1 = ((((gy + 1) as f32) * y_ratio).ceil() as usize)
                    .min(h)
                    .max(sy0 + 1);
                let mut luma_row = vec![0.0f32; w];
                let mut counts = vec![0.0f32; gw];
                row.fill(0.0);
                for sy in sy0..sy1 {
                    combine_vblur_5(&hblur, h_min, h, w, sy, &mut luma_row);
                    for (gx, (acc, cnt)) in row.iter_mut().zip(counts.iter_mut()).enumerate() {
                        let sx0 = (gx as f32 * x_ratio).floor() as usize;
                        let sx1 = ((((gx + 1) as f32) * x_ratio).ceil() as usize)
                            .min(w)
                            .max(sx0 + 1);
                        for &lv in &luma_row[sx0..sx1] {
                            *acc += lv;
                            *cnt += 1.0;
                        }
                    }
                }
                for (acc, cnt) in row.iter_mut().zip(counts.iter()) {
                    *acc /= cnt.max(1.0);
                }
            });
    }

    guide
}

/// Fused streaming downsample into working-resolution `base` + `coc_small` while counting
/// `blurred_px`, avoiding full-resolution `luma_full` and `coc`.
#[allow(clippy::too_many_arguments)]
fn downsample_fused_streamed(
    raw: &[f32],
    ch: usize,
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    packed: &[f32],
    gw: usize,
    gh: usize,
    min_depth: f32,
    max_depth: f32,
    min_fade: f32,
    max_fade: f32,
    max_radius: f32,
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut base = vec![0.0f32; dw * dh * 3];
    let mut coc_small = vec![0.0f32; dw * dh];
    let x_ratio = sw as f32 / dw as f32;
    let y_ratio = sh as f32 / dh as f32;
    let mut total_blurred = 0usize;

    const WORK_STRIP_ROWS: usize = 64;
    for dy_start in (0..dh).step_by(WORK_STRIP_ROWS) {
        let dy_end = (dy_start + WORK_STRIP_ROWS).min(dh);
        let sy_first = (dy_start as f32 * y_ratio).floor() as usize;
        let sy_last = (((dy_end as f32) * y_ratio).ceil() as usize)
            .min(sh)
            .max(sy_first + 1)
            - 1;

        let h_min = sy_first.saturating_sub(3);
        let h_max = (sy_last + 3).min(sh - 1);
        let h_span = h_max - h_min + 1;
        let mut hblur = vec![0.0f32; h_span * sw];
        hblur
            .par_chunks_exact_mut(sw)
            .enumerate()
            .for_each(|(i, dst)| {
                compute_hblur_luma_row(raw, ch, sw, h_min + i, dst);
            });

        let c_min = sy_first.saturating_sub(1);
        let c_max = (sy_last + 1).min(sh - 1);
        let c_span = c_max - c_min + 1;
        let mut coc_hmed = vec![0.0f32; c_span * sw];
        coc_hmed
            .par_chunks_exact_mut(sw)
            .enumerate()
            .for_each(|(i, dst)| {
                let row_y = c_min + i;
                let mut luma_row = vec![0.0f32; sw];
                combine_vblur_5(&hblur, h_min, sh, sw, row_y, &mut luma_row);
                let mut coc_raw = vec![0.0f32; sw];
                eval_guided_coc_row(
                    &luma_row,
                    packed,
                    gw,
                    gh,
                    sw,
                    sh,
                    row_y,
                    min_depth,
                    max_depth,
                    min_fade,
                    max_fade,
                    max_radius,
                    &mut coc_raw,
                );
                despeckle_horiz_row(&coc_raw, dst);
            });
        drop(hblur);

        // Count blurred pixels across unique source rows in this strip [sy_first..=sy_last]
        // (avoiding double-counting overlap between adjacent strips).
        let unique_start = if dy_start == 0 {
            0
        } else {
            (((dy_start as f32) * y_ratio).ceil() as usize).min(sh)
        };
        let unique_end = if dy_end == dh {
            sh
        } else {
            (((dy_end as f32) * y_ratio).ceil() as usize).min(sh)
        };
        if unique_start < unique_end {
            let strip_blurred: usize = (unique_start..unique_end)
                .into_par_iter()
                .map(|row_y| {
                    if row_y == 0 || row_y == sh - 1 {
                        let off = (row_y - c_min) * sw;
                        coc_hmed[off..off + sw]
                            .iter()
                            .filter(|c| c.abs() > 0.4)
                            .count()
                    } else {
                        let up = (row_y - 1 - c_min) * sw;
                        let cc = (row_y - c_min) * sw;
                        let dn = (row_y + 1 - c_min) * sw;
                        let mut count = 0usize;
                        for x in 0..sw {
                            if dof_med3(coc_hmed[up + x], coc_hmed[cc + x], coc_hmed[dn + x]).abs()
                                > 0.4
                            {
                                count += 1;
                            }
                        }
                        count
                    }
                })
                .sum();
            total_blurred += strip_blurred;
        }

        base[dy_start * dw * 3..dy_end * dw * 3]
            .par_chunks_exact_mut(dw * 3)
            .zip(coc_small[dy_start * dw..dy_end * dw].par_chunks_exact_mut(dw))
            .enumerate()
            .for_each(|(local_dy, (brow, crow))| {
                let dy = dy_start + local_dy;
                let sy0 = (dy as f32 * y_ratio).floor() as usize;
                let sy1 = ((((dy + 1) as f32) * y_ratio).ceil() as usize)
                    .min(sh)
                    .max(sy0 + 1);

                for dx in 0..dw {
                    let sx0 = (dx as f32 * x_ratio).floor() as usize;
                    let sx1 = ((((dx + 1) as f32) * x_ratio).ceil() as usize)
                        .min(sw)
                        .max(sx0 + 1);
                    let mut r = 0.0f32;
                    let mut g = 0.0f32;
                    let mut b = 0.0f32;
                    let mut cv = 0.0f32;
                    let mut cnt = 0.0f32;

                    for sy in sy0..sy1 {
                        let row_off = sy * sw;
                        for sx in sx0..sx1 {
                            let i = (row_off + sx) * ch;
                            r += dof_to_energy(raw[i]);
                            g += dof_to_energy(raw[i + 1]);
                            b += dof_to_energy(raw[i + 2]);
                            let coc_val = if sy == 0 || sy == sh - 1 {
                                coc_hmed[(sy - c_min) * sw + sx]
                            } else {
                                let up = (sy - 1 - c_min) * sw + sx;
                                let cc = (sy - c_min) * sw + sx;
                                let dn = (sy + 1 - c_min) * sw + sx;
                                dof_med3(coc_hmed[up], coc_hmed[cc], coc_hmed[dn])
                            };
                            cv += coc_val;
                            cnt += 1.0;
                        }
                    }

                    let inv = 1.0 / cnt.max(1.0);
                    brow[dx * 3] = r * inv;
                    brow[dx * 3 + 1] = g * inv;
                    brow[dx * 3 + 2] = b * inv;
                    crow[dx] = cv * inv;
                }
            });
    }

    (base, coc_small, total_blurred)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens_blur::apply_lens_blur;
    use image::{GrayImage, Luma, Rgb, Rgb32FImage, Rgba, Rgba32FImage};
    use std::borrow::Cow;
    use std::io::Cursor;

    fn encode_depth_png(depth: &GrayImage) -> String {
        let mut png_bytes = Vec::new();
        DynamicImage::ImageLuma8(depth.clone())
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode depth PNG");
        format!("data:image/png;base64,{}", BASE64.encode(&png_bytes))
    }

    fn synthetic_depth(w: u32, h: u32) -> GrayImage {
        GrayImage::from_fn(w, h, |x, y| {
            let v = ((x as f32 / w.max(1) as f32) * 0.7 + (y as f32 / h.max(1) as f32) * 0.3)
                .clamp(0.0, 1.0);
            Luma([(v * 255.0).round() as u8])
        })
    }

    #[test]
    fn streamed_lens_blur_matches_materialized_reference_for_rgb_and_rgba() {
        let (w, h) = (96u32, 64u32);
        let depth_b64 = encode_depth_png(&synthetic_depth(w, h));
        let rgb_input = DynamicImage::ImageRgb32F(Rgb32FImage::from_fn(w, h, |x, y| {
            let r = (x as f32 / w as f32) * 0.9 + 0.05;
            let g = (y as f32 / h as f32) * 0.85 + 0.05;
            let b = (((x + y) % 19) as f32 / 19.0) * 0.8 + 0.1;
            Rgb([r, g, b])
        }));
        let rgba_input = DynamicImage::ImageRgba32F(Rgba32FImage::from_fn(w, h, |x, y| {
            let r = (x as f32 / w as f32) * 0.9 + 0.05;
            let g = (y as f32 / h as f32) * 0.85 + 0.05;
            let b = (((x + y) % 19) as f32 / 19.0) * 0.8 + 0.1;
            let a = if x < w / 2 { 0.75 } else { 1.0 };
            Rgba([r, g, b, a])
        }));

        for (label, diffusion) in [("no-diffusion", 0.0), ("with-diffusion", 55.0)] {
            let adj = serde_json::json!({
                "lensBlurEnabled": true,
                "lensBlurAmount": 75.0,
                "lensBlurDiffusion": diffusion,
                "lensBlurShape": "hexagon",
                "lensBlurMinDepth": 35.0,
                "lensBlurMaxDepth": 65.0,
                "lensBlurMinFade": 15.0,
                "lensBlurMaxFade": 15.0,
                "lensBlurCatEye": 40.0,
                "lensBlurBoost": 30.0,
                "lensBlurDepthMap": depth_b64,
            });

            // 1. RGB32F parity (row API + band f16 API)
            let ref_rgb = apply_lens_blur(Cow::Borrowed(&rgb_input), &adj);
            let ref_rgb_buf = ref_rgb.as_rgb32f().expect("reference RGB32F");
            let streamed = LensBlurRows::try_new(&rgb_input, &adj).expect("streamed RGB");
            assert_eq!(streamed.dimensions(), (w, h));
            assert!(streamed.avoided_full_frame_bytes() > 0);

            let mut row_f32 = vec![0.0f32; (w * 4) as usize];
            let mut max_diff = 0.0f32;
            for y in 0..h {
                streamed.write_rgba_f32_row(y, &mut row_f32).unwrap();
                for x in 0..w {
                    let expected = ref_rgb_buf.get_pixel(x, y).0;
                    for c in 0..3 {
                        max_diff =
                            max_diff.max((row_f32[(x * 4) as usize + c] - expected[c]).abs());
                    }
                    assert_eq!(row_f32[(x * 4) as usize + 3], 1.0);
                }
            }
            assert!(
                max_diff < 1e-4,
                "RGB32F streamed vs reference mismatch ({label}): max_diff={max_diff}"
            );

            // Band f16 API parity across two 32-row bands
            let stride = (w * 4) as usize;
            let mut band = vec![f16::ZERO; 32 * stride];
            let mut max_band_diff = 0.0f32;
            for band_start in (0..h).step_by(32) {
                streamed
                    .write_rgba_f16_band(band_start, 32, stride, &mut band)
                    .unwrap();
                for dy in 0..32u32 {
                    let y = band_start + dy;
                    for x in 0..w {
                        let expected = ref_rgb_buf.get_pixel(x, y).0;
                        let off = dy as usize * stride + (x * 4) as usize;
                        for c in 0..3 {
                            max_band_diff =
                                max_band_diff.max((band[off + c].to_f32() - expected[c]).abs());
                        }
                    }
                }
            }
            assert!(
                max_band_diff < 2e-3,
                "RGB32F f16 band mismatch ({label}): max_band_diff={max_band_diff}"
            );

            // 2. RGBA32F alpha preservation parity
            let ref_rgba = apply_lens_blur(Cow::Borrowed(&rgba_input), &adj);
            let ref_rgba_buf = ref_rgba.as_rgba32f().expect("reference RGBA32F");
            let streamed_rgba = LensBlurRows::try_new(&rgba_input, &adj).expect("streamed RGBA");
            let mut max_rgba_diff = 0.0f32;
            for y in 0..h {
                streamed_rgba.write_rgba_f32_row(y, &mut row_f32).unwrap();
                for x in 0..w {
                    let expected = ref_rgba_buf.get_pixel(x, y).0;
                    for c in 0..4 {
                        max_rgba_diff =
                            max_rgba_diff.max((row_f32[(x * 4) as usize + c] - expected[c]).abs());
                    }
                }
            }
            assert!(
                max_rgba_diff < 1e-4,
                "RGBA32F streamed vs reference mismatch ({label}): max_rgba_diff={max_rgba_diff}"
            );
        }
    }
}
