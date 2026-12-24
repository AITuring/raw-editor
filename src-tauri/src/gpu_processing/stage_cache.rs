//! Four-stage dirty-bit GPU pipeline planner and cache state (`UX.7`).
//!
//! Partitions `AllAdjustments` into 4 logical pipeline stages:
//! 1. `InputOptical`  — CA, defringe, white balance, color calibration, RAW flag
//! 2. `LinearTonal`   — exposure, brightness, contrast, highlights/shadows/whites/blacks,
//!    dehaze, clarity, structure, sharpness, NR, glow, halation, flare
//! 3. `LocalMasks`    — mask count and per-mask adjustment payloads
//! 4. `DisplayOutput` — curves, HSL, Point Color, hue/sat/vibrance, color grading,
//!    LUT, vignette, grain, tonemapper mode, clipping overlays
//!
//! When a user drags a Stage 4 slider (e.g. LUT intensity, curves, grain, HSL,
//! vignette, Point Color), `plan_and_update` identifies that Stages 1–3 are clean
//! so downstream passes can reuse cached intermediate results and avoid redundant
//! blur/flare precomputation.

use crate::image_processing::{AllAdjustments, GlobalAdjustments};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PipelineStage {
    InputOptical = 0,
    LinearTonal = 1,
    LocalMasks = 2,
    DisplayOutput = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StagePlan {
    pub first_dirty: Option<PipelineStage>,
    pub reuse_up_to: Option<PipelineStage>,
    pub needs_blur_and_flare: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StageFingerprints {
    width: u32,
    height: u32,
    roi: [u32; 4],
    stage1_optical: u64,
    stage2_tonal: u64,
    stage3_masks: u64,
    stage4_display: u64,
}

#[derive(Debug, Default)]
pub struct PipelineStageCache {
    last: Option<StageFingerprints>,
    last_input_view: Option<wgpu::TextureView>,
    pub stage4_fast_hits: u64,
    pub stage3_full_builds: u64,
}

struct Fnv1a64(u64);

impl Fnv1a64 {
    const OFFSET: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;

    fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_f32(&mut self, v: f32) {
        let bits = if v == 0.0 {
            0.0f32.to_bits()
        } else {
            v.to_bits()
        };
        self.write_u32(bits);
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn hash_stage1_optical(g: &GlobalAdjustments) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_u32(g.is_raw_image);
    h.write_f32(g.chromatic_aberration_red_cyan);
    h.write_f32(g.chromatic_aberration_blue_yellow);
    h.write_f32(g.defringe_purple);
    h.write_f32(g.defringe_green);
    h.write_f32(g.defringe_purple_hue_lo);
    h.write_f32(g.defringe_purple_hue_hi);
    h.write_f32(g.defringe_green_hue_lo);
    h.write_f32(g.defringe_green_hue_hi);
    h.write_f32(g.temperature);
    h.write_f32(g.tint);
    h.write_bytes(bytemuck::bytes_of(&g.color_calibration));
    h.finish()
}

fn hash_stage2_tonal(g: &GlobalAdjustments) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_f32(g.exposure);
    h.write_f32(g.brightness);
    h.write_f32(g.contrast);
    h.write_f32(g.highlights);
    h.write_f32(g.shadows);
    h.write_f32(g.whites);
    h.write_f32(g.blacks);
    h.write_f32(g.dehaze);
    h.write_f32(g.dehaze_airlight_r);
    h.write_f32(g.dehaze_airlight_g);
    h.write_f32(g.dehaze_airlight_b);
    h.write_f32(g.clarity);
    h.write_f32(g.structure);
    h.write_f32(g.centré);
    h.write_f32(g.sharpness);
    h.write_f32(g.sharpness_threshold);
    h.write_f32(g.sharpening_radius);
    h.write_f32(g.sharpening_detail);
    h.write_u32(g.raw_details);
    h.write_u32(g.show_sharpness_mask);
    h.write_f32(g.luma_noise_reduction);
    h.write_f32(g.luma_nr_detail);
    h.write_f32(g.luma_nr_contrast);
    h.write_f32(g.color_noise_reduction);
    h.write_f32(g.color_nr_detail);
    h.write_f32(g.color_nr_smoothness);
    h.write_f32(g.glow_amount);
    h.write_u32(g.glow_style);
    h.write_f32(g.halation_amount);
    h.write_f32(g.flare_amount);
    h.finish()
}

fn hash_stage3_masks(adj: &AllAdjustments, mask_count: u32, mask_bitmaps_hash: u64) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_u32(adj.mask_count);
    h.write_u32(mask_count);
    h.write_bytes(&mask_bitmaps_hash.to_le_bytes());
    let active = (adj.mask_count.max(mask_count) as usize).min(adj.mask_adjustments.len());
    for mask in &adj.mask_adjustments[..active] {
        h.write_bytes(bytemuck::bytes_of(mask));
    }
    h.finish()
}

fn hash_stage4_display(g: &GlobalAdjustments, lut_identity: u64) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_f32(g.hue);
    h.write_f32(g.saturation);
    h.write_f32(g.vibrance);
    h.write_u32(g.black_and_white);
    h.write_u32(g.tonemapper_mode);
    h.write_u32(g.process_version);
    h.write_bytes(bytemuck::bytes_of(&g.agx_pipe_to_rendering_matrix));
    h.write_bytes(bytemuck::bytes_of(&g.agx_rendering_to_pipe_matrix));
    h.write_u32(g.camera_profile_mode);
    h.write_f32(g.camera_profile_amount);
    h.write_u32(g.hdr_mode);
    h.write_u32(g.hdr_sdr_preview);
    h.write_u32(g.hdr_visualize_ranges);
    h.write_f32(g.hdr_sdr_rendition_gain);
    h.write_u32(g.show_clipping);
    h.write_u32(g.has_lut);
    h.write_bytes(&lut_identity.to_le_bytes());
    h.write_f32(g.lut_intensity);
    h.write_f32(g.vignette_amount);
    h.write_f32(g.vignette_midpoint);
    h.write_f32(g.vignette_roundness);
    h.write_f32(g.vignette_feather);
    h.write_u32(g.vignette_style);
    h.write_f32(g.vignette_highlights);
    h.write_f32(g.grain_amount);
    h.write_f32(g.grain_size);
    h.write_f32(g.grain_roughness);
    h.write_f32(g.color_grading_blending);
    h.write_f32(g.color_grading_balance);
    h.write_bytes(bytemuck::bytes_of(&g.color_grading_shadows));
    h.write_bytes(bytemuck::bytes_of(&g.color_grading_midtones));
    h.write_bytes(bytemuck::bytes_of(&g.color_grading_highlights));
    h.write_bytes(bytemuck::bytes_of(&g.color_grading_global));
    h.write_bytes(bytemuck::bytes_of(&g.hsl));
    h.write_u32(g.luma_curve_count);
    h.write_u32(g.red_curve_count);
    h.write_u32(g.green_curve_count);
    h.write_u32(g.blue_curve_count);
    h.write_bytes(bytemuck::bytes_of(&g.luma_curve));
    h.write_bytes(bytemuck::bytes_of(&g.red_curve));
    h.write_bytes(bytemuck::bytes_of(&g.green_curve));
    h.write_bytes(bytemuck::bytes_of(&g.blue_curve));
    h.write_u32(g.point_color_count);
    h.write_i32(g.point_color_preview_index);
    h.write_bytes(bytemuck::bytes_of(&g.point_color));
    h.finish()
}

impl PipelineStageCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate(&mut self) {
        self.last = None;
        self.last_input_view = None;
    }

    pub fn plan_and_update(
        &mut self,
        width: u32,
        height: u32,
        mask_count: u32,
        adjustments: &AllAdjustments,
    ) -> StagePlan {
        self.plan_and_update_with_resources(
            None,
            width,
            height,
            [0, 0, width, height],
            mask_count,
            0,
            0,
            adjustments,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn plan_and_update_with_resources(
        &mut self,
        input_view: Option<&wgpu::TextureView>,
        width: u32,
        height: u32,
        roi: [u32; 4],
        mask_count: u32,
        mask_bitmaps_hash: u64,
        lut_identity: u64,
        adjustments: &AllAdjustments,
    ) -> StagePlan {
        if let Some(view) = input_view {
            let input_changed = self
                .last_input_view
                .as_ref()
                .is_none_or(|prev| prev != view);
            if input_changed {
                self.last = None;
                self.last_input_view = Some(view.clone());
            }
        }

        let next = StageFingerprints {
            width,
            height,
            roi,
            stage1_optical: hash_stage1_optical(&adjustments.global),
            stage2_tonal: hash_stage2_tonal(&adjustments.global),
            stage3_masks: hash_stage3_masks(adjustments, mask_count, mask_bitmaps_hash),
            stage4_display: hash_stage4_display(&adjustments.global, lut_identity),
        };

        let plan = match self.last {
            None => StagePlan {
                first_dirty: Some(PipelineStage::InputOptical),
                reuse_up_to: None,
                needs_blur_and_flare: true,
            },
            Some(prev)
                if prev.width != next.width
                    || prev.height != next.height
                    || prev.roi != next.roi =>
            {
                StagePlan {
                    first_dirty: Some(PipelineStage::InputOptical),
                    reuse_up_to: None,
                    needs_blur_and_flare: true,
                }
            }
            Some(prev) if prev.stage1_optical != next.stage1_optical => StagePlan {
                first_dirty: Some(PipelineStage::InputOptical),
                reuse_up_to: None,
                needs_blur_and_flare: true,
            },
            Some(prev) if prev.stage2_tonal != next.stage2_tonal => StagePlan {
                first_dirty: Some(PipelineStage::LinearTonal),
                reuse_up_to: Some(PipelineStage::InputOptical),
                needs_blur_and_flare: true,
            },
            Some(prev) if prev.stage3_masks != next.stage3_masks => StagePlan {
                first_dirty: Some(PipelineStage::LocalMasks),
                reuse_up_to: Some(PipelineStage::LinearTonal),
                needs_blur_and_flare: true,
            },
            Some(prev) if prev.stage4_display != next.stage4_display => StagePlan {
                first_dirty: Some(PipelineStage::DisplayOutput),
                reuse_up_to: Some(PipelineStage::LocalMasks),
                needs_blur_and_flare: false,
            },
            Some(_) => StagePlan {
                first_dirty: None,
                reuse_up_to: Some(PipelineStage::DisplayOutput),
                needs_blur_and_flare: false,
            },
        };

        self.last = Some(next);
        plan
    }
}

#[cfg(test)]
mod stage_cache_tests {
    use super::*;

    #[test]
    fn dirty_stage4_reuses_stages_1_to_3_and_skips_blur_flare() {
        let mut cache = PipelineStageCache::new();
        let mut adj = AllAdjustments::default();

        let p0 = cache.plan_and_update(1920, 1080, 0, &adj);
        assert_eq!(p0.first_dirty, Some(PipelineStage::InputOptical));
        assert!(p0.needs_blur_and_flare);

        let p_same = cache.plan_and_update(1920, 1080, 0, &adj);
        assert_eq!(p_same.first_dirty, None);
        assert!(!p_same.needs_blur_and_flare);

        // Dragging Stage 4 sliders (LUT / grain / saturation) preserves Stages 1..3.
        adj.global.grain_amount = 0.35;
        adj.global.lut_intensity = 0.8;
        let p4 = cache.plan_and_update(1920, 1080, 0, &adj);
        assert_eq!(p4.first_dirty, Some(PipelineStage::DisplayOutput));
        assert_eq!(p4.reuse_up_to, Some(PipelineStage::LocalMasks));
        assert!(!p4.needs_blur_and_flare);

        // Dragging Stage 2 slider (clarity) invalidates Stage 2..4.
        adj.global.clarity = 0.4;
        let p2 = cache.plan_and_update(1920, 1080, 0, &adj);
        assert_eq!(p2.first_dirty, Some(PipelineStage::LinearTonal));
        assert_eq!(p2.reuse_up_to, Some(PipelineStage::InputOptical));
        assert!(p2.needs_blur_and_flare);

        // Dimension change invalidates everything.
        let p_resize = cache.plan_and_update(2560, 1440, 0, &adj);
        assert_eq!(p_resize.first_dirty, Some(PipelineStage::InputOptical));
        assert_eq!(p_resize.reuse_up_to, None);
    }
}
