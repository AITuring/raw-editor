//! Adjustments JSON to GPU uniforms.
//!
//! Slider scales, HSL/colour-grade/curve parsing and the global, per-mask and
//! combined adjustment builders.

use crate::mask_generation::MaskDefinition;

use super::adjustments::{MAX_POINT_COLORS, PointColorSwatch};
use super::{
    AllAdjustments, ColorCalibrationSettings, ColorGradeSettings, GlobalAdjustments, HslColor,
    MAX_MASKS, MaskAdjustments, Point, calculate_agx_matrices,
};

pub(super) struct AdjustmentScales {
    pub(super) exposure: f32,
    pub(super) brightness: f32,
    pub(super) contrast: f32,
    pub(super) highlights: f32,
    pub(super) shadows: f32,
    pub(super) whites: f32,
    pub(super) blacks: f32,
    pub(super) saturation: f32,
    pub(super) temperature: f32,
    pub(super) tint: f32,
    pub(super) vibrance: f32,

    pub(super) sharpness: f32,
    pub(super) sharpness_threshold: f32,
    pub(super) luma_noise_reduction: f32,
    pub(super) color_noise_reduction: f32,
    pub(super) clarity: f32,
    pub(super) dehaze: f32,
    pub(super) structure: f32,
    centré: f32,

    pub(super) vignette_amount: f32,
    pub(super) vignette_midpoint: f32,
    pub(super) vignette_roundness: f32,
    pub(super) vignette_feather: f32,
    pub(super) grain_amount: f32,
    pub(super) grain_size: f32,
    pub(super) grain_roughness: f32,

    pub(super) chromatic_aberration: f32,

    pub(super) hsl_hue_multiplier: f32,
    pub(super) hsl_saturation: f32,
    pub(super) hsl_luminance: f32,

    pub(super) color_grading_saturation: f32,
    pub(super) color_grading_luminance: f32,
    pub(super) color_grading_blending: f32,
    pub(super) color_grading_balance: f32,

    pub(super) color_calibration_hue: f32,
    pub(super) color_calibration_saturation: f32,

    pub(super) glow: f32,
    pub(super) halation: f32,
    pub(super) flares: f32,
}

pub(super) const SCALES: AdjustmentScales = AdjustmentScales {
    exposure: 0.8,
    brightness: 0.8,
    contrast: 100.0,
    highlights: 120.0,
    shadows: 120.0,
    whites: 30.0,
    blacks: 40.0,
    saturation: 100.0,
    temperature: 25.0,
    tint: 100.0,
    vibrance: 100.0,

    sharpness: 50.0,
    sharpness_threshold: 100.0,
    luma_noise_reduction: 100.0,
    color_noise_reduction: 100.0,
    clarity: 125.0,
    dehaze: 750.0,
    structure: 125.0,
    centré: 250.0,

    vignette_amount: 100.0,
    vignette_midpoint: 100.0,
    vignette_roundness: 100.0,
    vignette_feather: 100.0,
    grain_amount: 200.0,
    grain_size: 50.0,
    grain_roughness: 100.0,

    chromatic_aberration: 10000.0,

    hsl_hue_multiplier: 0.3,
    hsl_saturation: 100.0,
    hsl_luminance: 100.0,

    color_grading_saturation: 500.0,
    color_grading_luminance: 500.0,
    color_grading_blending: 100.0,
    color_grading_balance: 200.0,

    color_calibration_hue: 400.0,
    color_calibration_saturation: 120.0,

    glow: 100.0,
    halation: 100.0,
    flares: 100.0,
};

pub(super) fn parse_hsl_adjustments(js_hsl: &serde_json::Value) -> [HslColor; 8] {
    let mut hsl_array = [HslColor::default(); 8];
    if let Some(hsl_map) = js_hsl.as_object() {
        let color_map = [
            ("reds", 0),
            ("oranges", 1),
            ("yellows", 2),
            ("greens", 3),
            ("aquas", 4),
            ("blues", 5),
            ("purples", 6),
            ("magentas", 7),
        ];
        for (name, index) in color_map.iter() {
            if let Some(color_data) = hsl_map.get(*name) {
                hsl_array[*index] = HslColor {
                    hue: color_data["hue"].as_f64().unwrap_or(0.0) as f32
                        * SCALES.hsl_hue_multiplier,
                    saturation: color_data["saturation"].as_f64().unwrap_or(0.0) as f32
                        / SCALES.hsl_saturation,
                    luminance: color_data["luminance"].as_f64().unwrap_or(0.0) as f32
                        / SCALES.hsl_luminance,
                    _pad: 0.0,
                };
            }
        }
    }
    hsl_array
}

pub(super) fn parse_color_grade_settings(js_cg: &serde_json::Value) -> ColorGradeSettings {
    if js_cg.is_null() {
        return ColorGradeSettings::default();
    }
    ColorGradeSettings {
        hue: js_cg["hue"].as_f64().unwrap_or(0.0) as f32,
        saturation: js_cg["saturation"].as_f64().unwrap_or(0.0) as f32
            / SCALES.color_grading_saturation,
        luminance: js_cg["luminance"].as_f64().unwrap_or(0.0) as f32
            / SCALES.color_grading_luminance,
        _pad: 0.0,
    }
}

pub(super) fn convert_points_to_aligned(frontend_points: Vec<serde_json::Value>) -> [Point; 16] {
    let mut aligned_points = [Point::default(); 16];
    for (i, point) in frontend_points.iter().enumerate().take(16) {
        if let (Some(x), Some(y)) = (point["x"].as_f64(), point["y"].as_f64()) {
            aligned_points[i] = Point {
                x: x as f32,
                y: y as f32,
                _pad1: 0.0,
                _pad2: 0.0,
            };
        }
    }
    aligned_points
}

pub(crate) const DEFAULT_PROCESS_VERSION: u32 = 26;
// New sensor pipelines can be offered explicitly before becoming the default.
pub(crate) const MAX_PROCESS_VERSION: u32 = 27;

// Keep in sync with normalizeLoadedAdjustments. A missing sidecar is a new
// render, but unversioned edits predate the versioned RAW baseline.
pub(crate) fn process_version(adjustments: &serde_json::Value) -> u32 {
    if adjustments.is_null()
        || adjustments.as_object().is_some_and(|obj| {
            obj.keys()
                .all(|k| matches!(k.as_str(), "showClipping" | "clippingWarnings" | "rating"))
        })
    {
        return DEFAULT_PROCESS_VERSION;
    }
    adjustments["processVersion"]
        .as_u64()
        .filter(|version| (1..=u64::from(MAX_PROCESS_VERSION)).contains(version))
        .unwrap_or(2) as u32
}

/// Distinct decoded RAW buffers. Older process versions share one decoder.
pub(crate) fn sensor_version(adjustments: &serde_json::Value) -> u32 {
    match process_version(adjustments) {
        21 => 19, // V21 changes editing units only. V20 denoising remains opt-in.
        v @ 5..=MAX_PROCESS_VERSION => v,
        _ => 0,
    }
}

// Pin the version before partial batch edits turn an empty sidecar into an
// unversioned (and therefore legacy) recipe. Preserve explicit versions.
pub(crate) fn pin_process_version(adjustments: &mut serde_json::Value) {
    let version = process_version(adjustments);
    if adjustments.is_null() {
        *adjustments = serde_json::json!({});
    }
    if let Some(obj) = adjustments.as_object_mut() {
        obj.entry("processVersion").or_insert(version.into());
    }
}

// Pre-V21 sliders store 0.8 units per stop. Keep their arithmetic intact.
fn exposure_scale(version: u32) -> f32 {
    if version >= 21 { 1. } else { SCALES.exposure }
}

// Map +100 onto the Bradford shader's 25,000 K endpoint (40 mired).
// The negative half already fits, down to 373.75154 mired at -100.
pub(crate) const WARM_SCALE: f64 = (153.75154 - 40.) / 220.;
fn temperature_for_shader(value: f32, version: u32) -> f32 {
    let legacy = value / SCALES.temperature;
    if version >= 21 && value > 0. {
        legacy * WARM_SCALE as f32
    } else {
        legacy
    }
}

pub(crate) fn white_balance_shift_from_edits(
    js_adjustments: &serde_json::Value,
) -> crate::dcp_profile::WhiteBalanceShift {
    let color_visible = js_adjustments
        .get("sectionVisibility")
        .and_then(|v| v.get("color"))
        .and_then(|s| s.as_bool())
        .unwrap_or(true);
    if !color_visible {
        return crate::dcp_profile::WhiteBalanceShift::default();
    }
    let version = process_version(js_adjustments);
    let temp = js_adjustments["temperature"].as_f64().unwrap_or(0.0) as f32;
    let tint = js_adjustments["tint"].as_f64().unwrap_or(0.0) as f32;
    crate::dcp_profile::WhiteBalanceShift::new(
        temperature_for_shader(temp, version),
        tint / SCALES.tint,
    )
}

pub(super) fn get_global_adjustments_from_json(
    js_adjustments: &serde_json::Value,
    is_raw: bool,
    tonemapper_override: Option<u32>,
) -> GlobalAdjustments {
    let version = process_version(js_adjustments);
    let visibility = js_adjustments.get("sectionVisibility");
    let is_visible = |section: &str| -> bool {
        visibility
            .and_then(|v| v.get(section))
            .and_then(|s| s.as_bool())
            .unwrap_or(true)
    };
    let is_visible_with_legacy = |section: &str, legacy: &str| -> bool {
        visibility
            .and_then(|v| v.get(section))
            .and_then(|s| s.as_bool())
            .unwrap_or_else(|| is_visible(legacy))
    };
    let uses_camera_raw_sections = visibility
        .and_then(|v| v.get("colorMixer"))
        .and_then(|s| s.as_bool())
        .is_some();
    let is_reorganized_visible = |section: &str, legacy: &str| -> bool {
        if uses_camera_raw_sections {
            is_visible(section)
        } else {
            is_visible(legacy)
        }
    };

    let get_val = |section: &str, key: &str, scale: f32, default: Option<f64>| -> f32 {
        if is_visible(section) {
            js_adjustments[key]
                .as_f64()
                .unwrap_or(default.unwrap_or(0.0)) as f32
                / scale
        } else {
            if let Some(d) = default {
                d as f32 / scale
            } else {
                0.0
            }
        }
    };

    let default_curve = serde_json::json!([{"x": 0.0, "y": 0.0}, {"x": 255.0, "y": 255.0}]);
    let curves_obj = js_adjustments.get("curves").cloned().unwrap_or_default();

    let luma_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj
            .get("luma")
            .unwrap_or(&default_curve)
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let red_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj
            .get("red")
            .unwrap_or(&default_curve)
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let green_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj
            .get("green")
            .unwrap_or(&default_curve)
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let blue_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj
            .get("blue")
            .unwrap_or(&default_curve)
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let cg_obj = js_adjustments
        .get("colorGrading")
        .cloned()
        .unwrap_or_default();

    let cal_obj = js_adjustments
        .get("colorCalibration")
        .cloned()
        .unwrap_or_default();

    let color_cal_settings = if is_visible_with_legacy("calibration", "color") {
        ColorCalibrationSettings {
            shadows_tint: cal_obj["shadowsTint"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_hue,
            red_hue: cal_obj["redHue"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_hue,
            red_saturation: cal_obj["redSaturation"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_saturation,
            green_hue: cal_obj["greenHue"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_hue,
            green_saturation: cal_obj["greenSaturation"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_saturation,
            blue_hue: cal_obj["blueHue"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_hue,
            blue_saturation: cal_obj["blueSaturation"].as_f64().unwrap_or(0.0) as f32
                / SCALES.color_calibration_saturation,
            _pad1: 0.0,
        }
    } else {
        ColorCalibrationSettings::default()
    };

    let tone_mapper = if is_visible("basic") {
        js_adjustments["toneMapper"].as_str().unwrap_or("basic")
    } else {
        "basic"
    };
    let (pipe_to_rendering, rendering_to_pipe) = calculate_agx_matrices();

    let has_active_lut_layers = js_adjustments["lutLayers"]
        .as_array()
        .map(|arr| {
            arr.iter().take(3).any(|item| {
                item["enabled"].as_bool().unwrap_or(true)
                    && item["intensity"].as_f64().unwrap_or(100.0) > 0.01
                    && item["path"].as_str().is_some_and(|p| !p.is_empty())
            })
        })
        .unwrap_or(false);

    let (has_lut, lut_intensity) = if is_visible("effects") {
        if has_active_lut_layers {
            (1, 1.0)
        } else {
            (
                if js_adjustments["lutPath"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty())
                {
                    1
                } else {
                    0
                },
                js_adjustments["lutIntensity"].as_f64().unwrap_or(100.0) as f32 / 100.0,
            )
        }
    } else {
        (0, 1.0)
    };

    GlobalAdjustments {
        exposure: get_val("basic", "exposure", exposure_scale(version), None),
        brightness: get_val("basic", "brightness", SCALES.brightness, None),
        contrast: get_val("basic", "contrast", SCALES.contrast, None),
        highlights: get_val("basic", "highlights", SCALES.highlights, None),
        shadows: get_val("basic", "shadows", SCALES.shadows, None),
        whites: get_val("basic", "whites", SCALES.whites, None),
        blacks: get_val("basic", "blacks", SCALES.blacks, None),

        saturation: if is_visible("color") {
            js_adjustments["saturation"].as_f64().unwrap_or(0.0) as f32 / SCALES.saturation
        } else {
            0.0
        },
        temperature: if is_visible("color") {
            temperature_for_shader(
                js_adjustments["temperature"].as_f64().unwrap_or(0.0) as f32,
                version,
            )
        } else {
            0.0
        },
        tint: if is_visible("color") {
            js_adjustments["tint"].as_f64().unwrap_or(0.0) as f32 / SCALES.tint
        } else {
            0.0
        },
        vibrance: if is_visible("color") {
            js_adjustments["vibrance"].as_f64().unwrap_or(0.0) as f32 / SCALES.vibrance
        } else {
            0.0
        },
        hue: if is_visible_with_legacy("colorMixer", "color") {
            js_adjustments["hue"].as_f64().unwrap_or(0.0) as f32
        } else {
            0.0
        },
        dehaze_airlight_r: 0.0,
        dehaze_airlight_g: 0.0,
        dehaze_airlight_b: 0.0,

        sharpness: get_val("details", "sharpness", SCALES.sharpness, None),
        luma_noise_reduction: get_val(
            "details",
            "lumaNoiseReduction",
            SCALES.luma_noise_reduction,
            None,
        ),
        color_noise_reduction: get_val(
            "details",
            "colorNoiseReduction",
            SCALES.color_noise_reduction,
            None,
        ),

        clarity: if is_reorganized_visible("effects", "details") {
            js_adjustments["clarity"].as_f64().unwrap_or(0.0) as f32 / SCALES.clarity
        } else {
            0.0
        },
        dehaze: if is_reorganized_visible("effects", "details") {
            js_adjustments["dehaze"].as_f64().unwrap_or(0.0) as f32 / SCALES.dehaze
        } else {
            0.0
        },
        structure: if is_reorganized_visible("effects", "details") {
            js_adjustments["structure"].as_f64().unwrap_or(0.0) as f32 / SCALES.structure
        } else {
            0.0
        },
        centré: if is_reorganized_visible("effects", "details") {
            js_adjustments["centré"].as_f64().unwrap_or(0.0) as f32 / SCALES.centré
        } else {
            0.0
        },
        vignette_amount: get_val("effects", "vignetteAmount", SCALES.vignette_amount, None),
        vignette_midpoint: get_val(
            "effects",
            "vignetteMidpoint",
            SCALES.vignette_midpoint,
            Some(50.0),
        ),
        vignette_roundness: get_val(
            "effects",
            "vignetteRoundness",
            SCALES.vignette_roundness,
            Some(0.0),
        ),
        vignette_feather: get_val(
            "effects",
            "vignetteFeather",
            SCALES.vignette_feather,
            Some(50.0),
        ),
        grain_amount: get_val("effects", "grainAmount", SCALES.grain_amount, None),
        grain_size: get_val("effects", "grainSize", SCALES.grain_size, Some(25.0)),
        grain_roughness: get_val(
            "effects",
            "grainRoughness",
            SCALES.grain_roughness,
            Some(50.0),
        ),

        chromatic_aberration_red_cyan: if is_visible_with_legacy("optics", "details") {
            js_adjustments["chromaticAberrationRedCyan"]
                .as_f64()
                .unwrap_or(0.0) as f32
                / SCALES.chromatic_aberration
        } else {
            0.0
        },
        chromatic_aberration_blue_yellow: if is_visible_with_legacy("optics", "details") {
            js_adjustments["chromaticAberrationBlueYellow"]
                .as_f64()
                .unwrap_or(0.0) as f32
                / SCALES.chromatic_aberration
        } else {
            0.0
        },
        show_clipping: if js_adjustments["showClipping"].as_bool().unwrap_or(false) {
            3
        } else {
            let warnings = &js_adjustments["clippingWarnings"];
            let shadows = u32::from(warnings["shadows"].as_bool() == Some(true));
            let highlights = u32::from(warnings["highlights"].as_bool() == Some(true));
            shadows | (highlights << 1)
        },
        is_raw_image: if is_raw { 1 } else { 0 },
        _pad_ca1: 0.0,

        has_lut,
        lut_intensity,

        tonemapper_mode: tonemapper_override
            .unwrap_or_else(|| if tone_mapper == "agx" { 1 } else { 0 }),
        _pad_lut2: 0.0,
        _pad_lut3: 0.0,
        _pad_lut4: 0.0,
        _pad_lut5: 0.0,

        _pad_agx1: 0.0,
        _pad_agx2: 0.0,
        _pad_agx3: 0.0,
        agx_pipe_to_rendering_matrix: pipe_to_rendering,
        agx_rendering_to_pipe_matrix: rendering_to_pipe,

        _pad_cg1: 0.0,
        _pad_cg2: 0.0,
        _pad_cg3: 0.0,
        _pad_cg4: 0.0,
        color_grading_shadows: if is_visible_with_legacy("colorGrading", "color") {
            parse_color_grade_settings(&cg_obj["shadows"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_midtones: if is_visible_with_legacy("colorGrading", "color") {
            parse_color_grade_settings(&cg_obj["midtones"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_highlights: if is_visible_with_legacy("colorGrading", "color") {
            parse_color_grade_settings(&cg_obj["highlights"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_global: if is_visible_with_legacy("colorGrading", "color") {
            parse_color_grade_settings(&cg_obj["global"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_blending: if is_visible_with_legacy("colorGrading", "color") {
            cg_obj["blending"].as_f64().unwrap_or(50.0) as f32 / SCALES.color_grading_blending
        } else {
            0.5
        },
        color_grading_balance: if is_visible_with_legacy("colorGrading", "color") {
            cg_obj["balance"].as_f64().unwrap_or(0.0) as f32 / SCALES.color_grading_balance
        } else {
            0.0
        },
        _pad2: 0.0,
        _pad3: 0.0,

        color_calibration: color_cal_settings,

        hsl: if is_visible_with_legacy("colorMixer", "color") {
            parse_hsl_adjustments(&js_adjustments.get("hsl").cloned().unwrap_or_default())
        } else {
            [HslColor::default(); 8]
        },
        luma_curve: convert_points_to_aligned(luma_points.clone()),
        red_curve: convert_points_to_aligned(red_points.clone()),
        green_curve: convert_points_to_aligned(green_points.clone()),
        blue_curve: convert_points_to_aligned(blue_points.clone()),
        luma_curve_count: luma_points.len() as u32,
        red_curve_count: red_points.len() as u32,
        green_curve_count: green_points.len() as u32,
        blue_curve_count: blue_points.len() as u32,
        defringe_purple: get_val("details", "defringePurple", 100.0, None).clamp(0.0, 1.0),
        defringe_green: get_val("details", "defringeGreen", 100.0, None).clamp(0.0, 1.0),
        show_sharpness_mask: u32::from(
            js_adjustments["showSharpnessMask"]
                .as_bool()
                .unwrap_or(false),
        ),
        _pad_end4: 0.0,

        glow_amount: get_val("effects", "glowAmount", SCALES.glow, None),
        halation_amount: get_val("effects", "halationAmount", SCALES.halation, None),
        flare_amount: get_val("effects", "flareAmount", SCALES.flares, None),
        sharpness_threshold: get_val(
            "details",
            "sharpnessThreshold",
            SCALES.sharpness_threshold,
            Some(15.0),
        ),

        point_color: {
            let mut swatches = [PointColorSwatch::default(); MAX_POINT_COLORS];
            if is_visible_with_legacy("colorMixer", "color")
                && let Some(arr) = js_adjustments["pointColor"].as_array()
            {
                for (slot, item) in swatches.iter_mut().zip(arr.iter().take(MAX_POINT_COLORS)) {
                    let enabled = item["enabled"].as_bool().unwrap_or(true);
                    *slot = PointColorSwatch {
                        src_hue: (item["srcHue"].as_f64().unwrap_or(0.0) as f32).rem_euclid(360.0),
                        src_sat: (item["srcSat"].as_f64().unwrap_or(0.5) as f32).clamp(0.0, 1.0),
                        src_lum: (item["srcLum"].as_f64().unwrap_or(0.5) as f32).clamp(0.0, 1.0),
                        range: ((item["range"].as_f64().unwrap_or(50.0) as f32) / 100.0)
                            .clamp(0.05, 1.0),
                        hue_shift: ((item["hueShift"].as_f64().unwrap_or(0.0) as f32) * 1.8)
                            .clamp(-180.0, 180.0),
                        sat_shift: ((item["satShift"].as_f64().unwrap_or(0.0) as f32) / 100.0)
                            .clamp(-1.0, 1.0),
                        lum_shift: ((item["lumShift"].as_f64().unwrap_or(0.0) as f32) / 100.0)
                            .clamp(-1.0, 1.0),
                        enabled: if enabled { 1.0 } else { 0.0 },
                    };
                }
            }
            swatches
        },
        point_color_count: if is_visible_with_legacy("colorMixer", "color") {
            js_adjustments["pointColor"]
                .as_array()
                .map(|arr| arr.len().min(MAX_POINT_COLORS) as u32)
                .unwrap_or(0)
        } else {
            0
        },
        point_color_preview_index: js_adjustments["pointColorPreviewIndex"]
            .as_i64()
            .map(|idx| idx.clamp(-1, (MAX_POINT_COLORS as i64) - 1) as i32)
            .unwrap_or(-1),
        black_and_white: u32::from(js_adjustments["blackAndWhite"].as_bool().unwrap_or(false)),
        process_version: version,

        sharpening_radius: (js_adjustments["sharpeningRadius"].as_f64().unwrap_or(1.0) as f32)
            .clamp(0.5, 3.0),
        sharpening_detail: (js_adjustments["sharpeningDetail"].as_f64().unwrap_or(25.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        luma_nr_detail: (js_adjustments["lumaNoiseReductionDetail"]
            .as_f64()
            .unwrap_or(50.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        luma_nr_contrast: (js_adjustments["lumaNoiseReductionContrast"]
            .as_f64()
            .unwrap_or(0.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),

        color_nr_detail: (js_adjustments["colorNoiseReductionDetail"]
            .as_f64()
            .unwrap_or(50.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        color_nr_smoothness: (js_adjustments["colorNoiseReductionSmoothness"]
            .as_f64()
            .unwrap_or(50.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        raw_details: u32::from(js_adjustments["rawDetails"].as_bool().unwrap_or(false)),
        camera_profile_mode: match js_adjustments["cameraProfile"]
            .as_str()
            .unwrap_or("standard")
        {
            "neutral" => 1,
            "vivid" => 2,
            "landscape" => 3,
            "portrait" => 4,
            "monochrome" => 5,
            _ => 0,
        },

        defringe_purple_hue_lo: (js_adjustments["defringePurpleHueLo"]
            .as_f64()
            .unwrap_or(30.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        defringe_purple_hue_hi: (js_adjustments["defringePurpleHueHi"]
            .as_f64()
            .unwrap_or(70.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        defringe_green_hue_lo: (js_adjustments["defringeGreenHueLo"]
            .as_f64()
            .unwrap_or(40.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        defringe_green_hue_hi: (js_adjustments["defringeGreenHueHi"]
            .as_f64()
            .unwrap_or(60.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),

        camera_profile_amount: (js_adjustments["cameraProfileAmount"]
            .as_f64()
            .unwrap_or(100.0) as f32
            / 100.0)
            .clamp(0.0, 2.0),
        vignette_style: match js_adjustments["vignetteStyle"]
            .as_str()
            .unwrap_or("highlight_priority")
        {
            "color_priority" => 1,
            "paint_overlay" => 2,
            _ => 0,
        },
        vignette_highlights: (js_adjustments["vignetteHighlights"].as_f64().unwrap_or(0.0) as f32
            / 100.0)
            .clamp(0.0, 1.0),
        glow_style: match js_adjustments["glowStyle"].as_str().unwrap_or("classic") {
            "orton" => 1,
            "dreamy" => 2,
            "mist" => 3,
            "soft_focus" => 4,
            _ => 0,
        },
        hdr_mode: u32::from(js_adjustments["hdrMode"].as_bool().unwrap_or(false)),
        hdr_sdr_preview: u32::from(js_adjustments["hdrSdrPreview"].as_bool().unwrap_or(false)),
        hdr_visualize_ranges: u32::from(
            js_adjustments["hdrVisualizeRanges"]
                .as_bool()
                .unwrap_or(false),
        ),
        hdr_sdr_rendition_gain: (js_adjustments["hdrSdrRenditionGain"]
            .as_f64()
            .unwrap_or(0.0) as f32)
            .clamp(-2.0, 2.0),
    }
}

pub(super) fn get_mask_adjustments_from_json(
    adj: &serde_json::Value,
    version: u32,
) -> MaskAdjustments {
    if adj.is_null() {
        return MaskAdjustments::default();
    }

    let visibility = adj.get("sectionVisibility");
    let is_visible = |section: &str| -> bool {
        visibility
            .and_then(|v| v.get(section))
            .and_then(|s| s.as_bool())
            .unwrap_or(true)
    };

    let get_val = |section: &str, key: &str, scale: f32| -> f32 {
        if is_visible(section) {
            adj[key].as_f64().unwrap_or(0.0) as f32 / scale
        } else {
            0.0
        }
    };

    let curves_obj = adj.get("curves").cloned().unwrap_or_default();
    let luma_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj["luma"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let red_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj["red"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let green_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj["green"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let blue_points: Vec<serde_json::Value> = if is_visible("curves") {
        curves_obj["blue"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let cg_obj = adj.get("colorGrading").cloned().unwrap_or_default();

    MaskAdjustments {
        exposure: get_val("basic", "exposure", exposure_scale(version)),
        brightness: get_val("basic", "brightness", SCALES.brightness),
        contrast: get_val("basic", "contrast", SCALES.contrast),
        highlights: get_val("basic", "highlights", SCALES.highlights),
        shadows: get_val("basic", "shadows", SCALES.shadows),
        whites: get_val("basic", "whites", SCALES.whites),
        blacks: get_val("basic", "blacks", SCALES.blacks),

        saturation: get_val("color", "saturation", SCALES.saturation),
        temperature: temperature_for_shader(get_val("color", "temperature", 1.), version),
        tint: get_val("color", "tint", SCALES.tint),
        vibrance: get_val("color", "vibrance", SCALES.vibrance),

        sharpness: get_val("details", "sharpness", SCALES.sharpness),
        luma_noise_reduction: get_val("details", "lumaNoiseReduction", SCALES.luma_noise_reduction),
        color_noise_reduction: get_val(
            "details",
            "colorNoiseReduction",
            SCALES.color_noise_reduction,
        ),

        clarity: get_val("details", "clarity", SCALES.clarity),
        dehaze: get_val("details", "dehaze", SCALES.dehaze),
        structure: get_val("details", "structure", SCALES.structure),

        glow_amount: get_val("effects", "glowAmount", SCALES.glow),
        halation_amount: get_val("effects", "halationAmount", SCALES.halation),
        flare_amount: get_val("effects", "flareAmount", SCALES.flares),
        sharpness_threshold: get_val("details", "sharpnessThreshold", SCALES.sharpness_threshold),

        hue: get_val("color", "hue", 1.0),
        _pad_cg1: 0.0,
        _pad_cg2: 0.0,
        color_grading_shadows: if is_visible("color") {
            parse_color_grade_settings(&cg_obj["shadows"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_midtones: if is_visible("color") {
            parse_color_grade_settings(&cg_obj["midtones"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_highlights: if is_visible("color") {
            parse_color_grade_settings(&cg_obj["highlights"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_global: if is_visible("color") {
            parse_color_grade_settings(&cg_obj["global"])
        } else {
            ColorGradeSettings::default()
        },
        color_grading_blending: if is_visible("color") {
            cg_obj["blending"].as_f64().unwrap_or(50.0) as f32 / SCALES.color_grading_blending
        } else {
            0.5
        },
        color_grading_balance: if is_visible("color") {
            cg_obj["balance"].as_f64().unwrap_or(0.0) as f32 / SCALES.color_grading_balance
        } else {
            0.0
        },
        _pad5: 0.0,
        _pad6: 0.0,

        hsl: if is_visible("color") {
            parse_hsl_adjustments(&adj.get("hsl").cloned().unwrap_or_default())
        } else {
            [HslColor::default(); 8]
        },
        luma_curve: convert_points_to_aligned(luma_points.clone()),
        red_curve: convert_points_to_aligned(red_points.clone()),
        green_curve: convert_points_to_aligned(green_points.clone()),
        blue_curve: convert_points_to_aligned(blue_points.clone()),
        luma_curve_count: luma_points.len() as u32,
        red_curve_count: red_points.len() as u32,
        green_curve_count: green_points.len() as u32,
        blue_curve_count: blue_points.len() as u32,
        _pad_end4: 0.0,
        _pad_end5: 0.0,
        _pad_end6: 0.0,
        _pad_end7: 0.0,
    }
}

pub fn get_all_adjustments_from_json(
    js_adjustments: &serde_json::Value,
    is_raw: bool,
    tonemapper_override: Option<u32>,
) -> AllAdjustments {
    let global = get_global_adjustments_from_json(js_adjustments, is_raw, tonemapper_override);
    let mut mask_adjustments = [MaskAdjustments::default(); MAX_MASKS];
    let mut mask_count = 0;

    let mask_definitions: Vec<MaskDefinition> = js_adjustments
        .get("masks")
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .unwrap_or_default();

    for (i, mask_def) in mask_definitions
        .iter()
        .filter(|m| m.visible)
        .enumerate()
        .take(MAX_MASKS)
    {
        mask_adjustments[i] =
            get_mask_adjustments_from_json(&mask_def.adjustments, global.process_version);
        mask_count += 1;
    }

    AllAdjustments {
        global,
        mask_adjustments,
        mask_count,
        tile_offset_x: 0,
        tile_offset_y: 0,
        mask_atlas_cols: 1,
    }
}

#[test]
fn new_raw_defaults_and_legacy_adjustments_are_distinct() {
    use serde_json::json;
    for input in [json!(null), json!({}), json!({"showClipping": true})] {
        let global = get_all_adjustments_from_json(&input, true, None).global;
        assert_eq!(global.process_version, 26);
        assert_eq!(sensor_version(&input), 26);
        assert_eq!(global.exposure, 0.0);
        assert_eq!(global.tonemapper_mode, 0);
    }
    for (mut input, version) in [
        (json!(null), DEFAULT_PROCESS_VERSION),
        (json!({}), DEFAULT_PROCESS_VERSION),
        (json!({"rating": 3}), DEFAULT_PROCESS_VERSION),
        (json!({"exposure": 0.5}), 2),
        (json!({"processVersion": 3}), 3),
        (json!({"processVersion": 18}), 18),
        (json!({"processVersion": 19}), 19),
        (json!({"processVersion": 20}), 20),
        (json!({"processVersion": 21, "exposure": 1.25}), 21),
        (json!({"processVersion": 25}), 25),
    ] {
        pin_process_version(&mut input);
        input["contrast"] = json!(12);
        assert_eq!(process_version(&input), version);
    }
    for v in 1..=MAX_PROCESS_VERSION {
        let input = json!({"processVersion": v});
        assert_eq!(process_version(&input), v);
        assert_eq!(
            sensor_version(&input),
            if v == 21 {
                19
            } else if v >= 5 {
                v
            } else {
                0
            }
        );
    }
    for input in [
        json!({"exposure": 0.5}),
        json!({"processVersion": 0}),
        json!({"processVersion": MAX_PROCESS_VERSION + 1}),
        json!({"processVersion": "20"}),
        json!({"processVersion": 19.5}),
    ] {
        assert_eq!(process_version(&input), 2);
    }
}

#[cfg(test)]
mod point_color_tests {
    use super::*;
    use serde_json::json;
    use std::mem::size_of;

    #[test]
    fn point_color_swatch_layout_and_json_parsing_are_aligned() {
        assert_eq!(size_of::<PointColorSwatch>(), 32);
        assert_eq!(size_of::<GlobalAdjustments>() % 16, 0);

        let payload = json!({
            "pointColor": [
                {
                    "srcHue": 210.0,
                    "srcSat": 0.65,
                    "srcLum": 0.55,
                    "range": 40.0,
                    "hueShift": 20.0,
                    "satShift": 25.0,
                    "lumShift": -15.0,
                    "enabled": true
                }
            ],
            "pointColorPreviewIndex": 0
        });
        let parsed = get_all_adjustments_from_json(&payload, true, None);
        assert_eq!(parsed.global.point_color_count, 1);
        assert_eq!(parsed.global.point_color_preview_index, 0);
        let swatch = parsed.global.point_color[0];
        assert!((swatch.src_hue - 210.0).abs() < 1.0e-4);
        assert!((swatch.range - 0.40).abs() < 1.0e-4);
        assert!((swatch.hue_shift - 36.0).abs() < 1.0e-4);
        assert!((swatch.sat_shift - 0.25).abs() < 1.0e-4);
        assert!((swatch.lum_shift + 0.15).abs() < 1.0e-4);
        assert!((swatch.enabled - 1.0).abs() < 1.0e-4);
    }
}

#[cfg(test)]
mod clipping_warning_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clipping_warnings_support_legacy_both_and_independent_channels() {
        for (payload, expected) in [
            (json!({}), 0),
            (json!({"showClipping": true}), 3),
            (json!({"clippingWarnings": {"shadows": true}}), 1),
            (json!({"clippingWarnings": {"highlights": true}}), 2),
            (
                json!({"showClipping": true, "clippingWarnings": {"shadows": false}}),
                3,
            ),
        ] {
            assert_eq!(
                get_all_adjustments_from_json(&payload, true, None)
                    .global
                    .show_clipping,
                expected
            );
            assert!(!crate::image_processing::is_image_edited(
                &payload, true, None
            ));
        }
    }
}

#[test]
fn v21_exposure_stops_and_warm_endpoint_apply_to_masks_too() {
    use serde_json::json;
    for v in [2, 19, 20, 21, 26] {
        for ev in -2..=2 {
            let values = json!({"exposure":ev,"temperature":80});
            let recipe = json!({"processVersion":v,"exposure":ev,"temperature":80,"masks":[{"id":"local","name":"local","visible":true,"invert":false,"subMasks":[],"adjustments":values}]});
            let parsed = get_all_adjustments_from_json(&recipe, true, None);
            assert_eq!(parsed.mask_count, 1);
            let stops = if v >= 21 { ev as f32 } else { ev as f32 / 0.8 };
            assert_eq!(parsed.global.exposure, stops);
            assert_eq!(parsed.mask_adjustments[0].exposure, stops);
            assert_eq!(
                parsed.mask_adjustments[0].temperature,
                parsed.global.temperature
            );
            if v < 21 {
                assert_eq!(parsed.global.temperature, 3.2);
            }
        }
    }
    let mut last = f32::INFINITY;
    for t in -100..=100 {
        let mired = (153.75154 - 55. * temperature_for_shader(t as f32, 21)).clamp(40., 450.);
        assert!(mired < last);
        last = mired;
    }
    assert!((last - 40.).abs() < 0.0001);
}
