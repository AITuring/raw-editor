use crate::gpu_processing::WgpuDisplay;
use image::DynamicImage;
use std::borrow::Cow;
use std::sync::Arc;

use crate::AppState;
pub use crate::gpu_processing::{
    MaskLayerProvider, RenderRequest, get_or_init_gpu_context, process_and_get_dynamic_image,
    process_and_get_dynamic_image_with_analytics,
};
#[cfg(test)]
use half::f16;
#[cfg(test)]
use image::GenericImageView;
#[cfg(test)]
use image::Rgb32FImage;
#[cfg(test)]
use image::RgbImage;
#[cfg(test)]
use serde_json::Value;

pub trait IntoCowImage<'a> {
    fn into_cow(self) -> Cow<'a, DynamicImage>;
}

impl<'a> IntoCowImage<'a> for DynamicImage {
    fn into_cow(self) -> Cow<'a, DynamicImage> {
        Cow::Owned(self)
    }
}

impl<'a> IntoCowImage<'a> for &'a DynamicImage {
    fn into_cow(self) -> Cow<'a, DynamicImage> {
        Cow::Borrowed(self)
    }
}

impl<'a> IntoCowImage<'a> for Cow<'a, DynamicImage> {
    fn into_cow(self) -> Cow<'a, DynamicImage> {
        self
    }
}

impl<'a> IntoCowImage<'a> for &'a std::sync::Arc<DynamicImage> {
    fn into_cow(self) -> Cow<'a, DynamicImage> {
        Cow::Borrowed(self.as_ref())
    }
}

#[derive(Clone)]
pub struct GpuContext {
    pub device: Arc<wgpu::Device>,
    pub queue: Arc<wgpu::Queue>,
    pub limits: wgpu::Limits,
    pub display: Arc<std::sync::Mutex<Option<WgpuDisplay>>>,
}

mod sidecar;

pub use sidecar::{ImageMetadata, SIDECAR_SCHEMA_VERSION, is_image_edited};

mod geometry_params;

pub use geometry_params::{
    Crop, GeometryParams, get_geometry_params_from_json, is_geometry_identity,
};

mod downscale;

pub use downscale::downscale_f32_image;
pub(crate) use downscale::downscale_preview_image;

mod geometry_sampling;

use geometry_sampling::{
    GeometryPixelSource, GeometrySampleContext, GeometryWarpBufferPlan, interpolate_geometry_pixel,
    interpolate_pixel_with_tca,
};
#[cfg(test)]
use geometry_sampling::{GeometrySampleData, interpolate_pixel};

mod geometry_projection;

use geometry_projection::{
    build_transform_matrices, project_geometry_point, solve_generic_distortion_inv,
    unproject_geometry_point,
};

mod geometry_warp;

use geometry_warp::GeometryWarpContext;
pub use geometry_warp::{GeometryWarpSampler, warp_image_geometry};

mod geometry_warp_rows;

#[cfg(test)]
use geometry_warp_rows::GeometryOrthogonalTransform;
use geometry_warp_rows::resolve_geometry_crop_rect;
pub use geometry_warp_rows::{CompositeGeometryRows, GeometryWarpRows};

mod geometry_ops;

pub use geometry_ops::{
    apply_coarse_rotation, apply_crop, apply_flip, apply_geometry_warp, apply_orientation,
    apply_rotation, estimate_transformed_dimensions, inverse_transform_mask,
    inverse_transform_point,
};

mod color_transforms;

use color_transforms::calculate_agx_matrices;
pub use color_transforms::{
    apply_cpu_agx_tonemap, apply_cpu_default_raw_processing, apply_linear_to_srgb,
    apply_srgb_to_linear, raw_default_display_channel, resolve_tonemapper_override,
    resolve_tonemapper_override_from_handle,
};

mod adjustments;

pub use adjustments::{
    AllAdjustments, ColorCalibrationSettings, ColorGradeSettings, GlobalAdjustments, GpuMat3,
    HslColor, MAX_MASKS, MaskAdjustments, Point,
};

mod adjustment_parsing;

#[cfg(test)]
pub(crate) use adjustment_parsing::MAX_PROCESS_VERSION;
pub use adjustment_parsing::get_all_adjustments_from_json;
pub(crate) use adjustment_parsing::{
    DEFAULT_PROCESS_VERSION, WARM_SCALE, pin_process_version, process_version, sensor_version,
    white_balance_shift_from_edits,
};

mod raw_enhance;

pub use raw_enhance::remove_raw_artifacts_and_enhance;
pub(crate) use raw_enhance::{SensorNoisePrior, enhance_sensor_rgb_with_prior};
#[cfg(test)]
pub(crate) use raw_enhance::{
    V27Ablation, enhance_sensor_rgb, last_profile_diag, set_v27_ablation,
};

mod scopes;

pub use scopes::{calculate_histogram_from_image, calculate_waveform_from_image};

mod auto_adjust;

pub(crate) use auto_adjust::{auto_tone, white_balance_for_sample};
#[cfg(test)]
use auto_adjust::{estimate_auto_white_balance, white_balance_multipliers};

#[cfg(test)]
mod raw_enhancement_tests;

#[tauri::command]
pub async fn calculate_auto_adjustments(
    path: String,
    white_balance: Option<bool>,
    process_version: Option<u32>,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let (original_image, is_raw) = {
        let original = state.original_image.lock().unwrap();
        let loaded = original
            .as_ref()
            .filter(|loaded| loaded.path == path)
            .ok_or("The selected image is still loading")?;
        (Arc::clone(&loaded.image), loaded.is_raw)
    };

    tokio::task::spawn_blocking(move || {
        let version = process_version.unwrap_or(DEFAULT_PROCESS_VERSION);
        if white_balance.unwrap_or(false) {
            auto_adjust::auto_white_balance_for_image(&original_image, is_raw, version)
        } else {
            auto_tone(&original_image, is_raw, version)
        }
    })
    .await
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod geometry_transform_tests;

#[cfg(test)]
mod color_transfer_tests;

#[cfg(test)]
mod auto_white_balance_tests;
