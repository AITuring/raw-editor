//! Adobe DNG Camera Profile (`.dcp`) parser and dual-illuminant color evaluator.
//!
//! Supports standard little-endian (`II`) and big-endian (`MM`) DCP TIFF containers
//! (magic `0x4352`), including `ColorMatrix1/2`, `ForwardMatrix1/2`,
//! `CalibrationIlluminant1/2`, `ProfileHueSatMapDims/Data1/Data2`,
//! `ProfileLookTableDims/Data`, both table encodings, `BaselineExposureOffset`
//! and `ProfileToneCurve`. V15 rendering is separate to preserve older edits.

mod v15;
pub use v15::DcpTransform;

use nalgebra::Matrix3;
use rayon::prelude::*;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::Path;

const MAX_DCP_FILE_BYTES: usize = 16 * 1024 * 1024;
const MAX_HUE_SAT_MAP_ENTRIES: usize = 2_000_000;

const TAG_UNIQUE_CAMERA_MODEL: u16 = 50708;
const TAG_COLOR_MATRIX_1: u16 = 50721;
const TAG_COLOR_MATRIX_2: u16 = 50722;
const TAG_CAMERA_CALIBRATION_1: u16 = 50723;
const TAG_CAMERA_CALIBRATION_2: u16 = 50724;
const TAG_ANALOG_BALANCE: u16 = 50727;
const TAG_CALIBRATION_ILLUMINANT_1: u16 = 50778;
const TAG_CALIBRATION_ILLUMINANT_2: u16 = 50779;
const TAG_CAMERA_CALIBRATION_SIGNATURE: u16 = 50931;
const TAG_PROFILE_CALIBRATION_SIGNATURE: u16 = 50932;
const TAG_PROFILE_NAME: u16 = 50936;
const TAG_HUE_SAT_MAP_DIMS: u16 = 50937;
const TAG_HUE_SAT_MAP_DATA_1: u16 = 50938;
const TAG_HUE_SAT_MAP_DATA_2: u16 = 50939;
const TAG_PROFILE_TONE_CURVE: u16 = 50940;
const TAG_FORWARD_MATRIX_1: u16 = 50964;
const TAG_FORWARD_MATRIX_2: u16 = 50965;
const TAG_LOOK_TABLE_DIMS: u16 = 50981;
const TAG_LOOK_TABLE_DATA: u16 = 50982;
const TAG_HUE_SAT_MAP_ENCODING: u16 = 51107;
const TAG_LOOK_TABLE_ENCODING: u16 = 51108;
const TAG_BASELINE_EXPOSURE_OFFSET: u16 = 51109;

/// The matrix and HueSatMap always belong to calibration. A look can
/// be used without also applying the profile's exposure and tone curve.
#[derive(serde::Deserialize, Serialize, Debug, Default, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum DcpStyle {
    #[default]
    Calibration,
    Look,
    Full,
}

impl DcpStyle {
    pub(crate) fn from_edit(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Bool(true) => Self::Full,
            serde_json::Value::String(mode) if mode == "full" => Self::Full,
            serde_json::Value::String(mode) if mode == "look" => Self::Look,
            _ => Self::Calibration,
        }
    }
}

/// Summary metadata returned to the frontend when inspecting a `.dcp` file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DcpProfileSummary {
    pub profile_name: String,
    pub unique_camera_model: String,
    pub illuminant_1_kelvin: Option<f32>,
    pub illuminant_2_kelvin: Option<f32>,
    pub has_forward_matrix: bool,
    pub has_camera_calibration: bool,
    pub has_analog_balance: bool,
    pub has_hue_sat_map: bool,
    pub has_look_table: bool,
    pub has_tone_curve: bool,
    pub baseline_exposure_offset: f32,
}

/// Per-body calibration metadata read from a DNG/TIFF RAW container (IFD0).
/// Applied alongside a `.dcp` profile according to DNG Specification chapter 6.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CameraCalibrationContext {
    pub camera_calibration_1: Option<[f32; 9]>,
    pub camera_calibration_2: Option<[f32; 9]>,
    pub analog_balance: Option<[f32; 3]>,
    pub camera_calibration_signature: String,
}

/// User white-balance adjustment in shader coordinates (`temperature`, `tint`),
/// unified into the DCP camera-space pipeline when a DCP input profile is active.
#[derive(Debug, Clone, Copy, Default)]
pub struct WhiteBalanceShift {
    pub temperature_shader: f32,
    pub tint_shader: f32,
}

impl WhiteBalanceShift {
    pub fn new(temperature_shader: f32, tint_shader: f32) -> Self {
        let temperature_shader =
            if temperature_shader.is_finite() && temperature_shader.abs() >= 1.0e-6 {
                temperature_shader
            } else {
                0.0
            };
        let tint_shader = if tint_shader.is_finite() && tint_shader.abs() >= 1.0e-6 {
            tint_shader
        } else {
            0.0
        };
        Self {
            temperature_shader,
            tint_shader,
        }
    }

    pub fn is_neutral(self) -> bool {
        self.temperature_shader == 0.0 && self.tint_shader == 0.0
    }
}

impl PartialEq for WhiteBalanceShift {
    fn eq(&self, other: &Self) -> bool {
        self.temperature_shader.to_bits() == other.temperature_shader.to_bits()
            && self.tint_shader.to_bits() == other.tint_shader.to_bits()
    }
}

impl Eq for WhiteBalanceShift {}

#[derive(Debug, Clone)]
pub struct DcpProfile {
    pub profile_name: String,
    pub unique_camera_model: String,
    pub illuminant_1_kelvin: Option<f32>,
    pub illuminant_2_kelvin: Option<f32>,
    pub color_matrix_1: Option<[f32; 9]>,
    pub color_matrix_2: Option<[f32; 9]>,
    pub camera_calibration_1: Option<[f32; 9]>,
    pub camera_calibration_2: Option<[f32; 9]>,
    pub analog_balance: Option<[f32; 3]>,
    pub camera_calibration_signature: String,
    pub profile_calibration_signature: String,
    pub forward_matrix_1: Option<[f32; 9]>,
    pub forward_matrix_2: Option<[f32; 9]>,
    pub hue_sat_map_dims: Option<[usize; 3]>,
    pub hue_sat_map_data_1: Option<Vec<[f32; 3]>>,
    pub hue_sat_map_data_2: Option<Vec<[f32; 3]>>,
    pub hue_sat_map_encoding: u32,
    pub look_table_dims: Option<[usize; 3]>,
    pub look_table_data: Option<Vec<[f32; 3]>>,
    pub look_table_encoding: u32,
    pub tone_curve: Vec<(f32, f32)>,
    pub baseline_exposure_offset: f32,
    tone_lut: Vec<f32>,
    style_gain: f32,
}

impl DcpProfile {
    pub fn summary(&self) -> DcpProfileSummary {
        DcpProfileSummary {
            profile_name: self.profile_name.clone(),
            unique_camera_model: self.unique_camera_model.clone(),
            illuminant_1_kelvin: self.illuminant_1_kelvin,
            illuminant_2_kelvin: self.illuminant_2_kelvin,
            has_forward_matrix: self.forward_matrix_1.is_some(),
            has_camera_calibration: self.camera_calibration_1.is_some()
                || self.camera_calibration_2.is_some(),
            has_analog_balance: self.analog_balance.is_some(),
            has_hue_sat_map: self.has_hue_sat_v15(),
            has_look_table: self.has_look_table_v15(),
            has_tone_curve: self.tone_curve.len() >= 2,
            baseline_exposure_offset: self.baseline_exposure_offset,
        }
    }

    /// Computes interpolation weight `t in [0, 1]` in mired space between
    /// illuminant 1 (`t = 0`) and illuminant 2 (`t = 1`).
    pub fn dual_illuminant_weight(&self, temp_kelvin: f32) -> f32 {
        let (Some(k1), Some(k2)) = (self.illuminant_1_kelvin, self.illuminant_2_kelvin) else {
            return 0.0;
        };
        if (k1 - k2).abs() < 1.0 || !temp_kelvin.is_finite() || temp_kelvin <= 0.0 {
            return 0.0;
        }
        let m1 = 1.0e6 / k1;
        let m2 = 1.0e6 / k2;
        let m = 1.0e6 / temp_kelvin.clamp(1500.0, 50_000.0);
        ((m - m1) / (m2 - m1)).clamp(0.0, 1.0)
    }

    /// Interpolates a dual-illuminant 3x3 matrix in mired space.
    pub fn interpolate_matrix(
        &self,
        m1: Option<[f32; 9]>,
        m2: Option<[f32; 9]>,
        temp_kelvin: f32,
    ) -> Option<Matrix3<f32>> {
        match (m1, m2) {
            (Some(a), Some(b)) => {
                let t = self.dual_illuminant_weight(temp_kelvin);
                let mut out = [0.0_f32; 9];
                for ((slot, &va), &vb) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
                    *slot = va + (vb - va) * t;
                }
                Some(Matrix3::from_row_slice(&out))
            }
            (Some(a), None) => Some(Matrix3::from_row_slice(&a)),
            (None, Some(b)) => Some(Matrix3::from_row_slice(&b)),
            (None, None) => None,
        }
    }

    /// Derives a camera-RGB to linear-sRGB (D65) 3x3 matrix at `temp_kelvin`.
    ///
    /// Prefers `ForwardMatrix` (D50 PCS -> Bradford D50-to-D65 -> linear sRGB)
    /// and falls back to inverting `ColorMatrix` (XYZ -> camera).
    pub fn camera_to_linear_srgb_matrix(&self, temp_kelvin: f32) -> Option<Matrix3<f32>> {
        // Bradford chromatic adaptation from CIE D50 PCS to CIE D65.
        let bradford_d50_to_d65 = Matrix3::from_row_slice(&[
            0.955_576_6,
            -0.023_039_3,
            0.063_163_6,
            -0.028_289_5,
            1.009_941_6,
            0.021_007_7,
            0.012_298_2,
            -0.020_483_0,
            1.329_909_8,
        ]);
        let xyz_d65_to_srgb = Matrix3::from_row_slice(&[
            3.240_454_2,
            -1.537_138_5,
            -0.498_531_4,
            -0.969_266,
            1.876_010_8,
            0.041_556_0,
            0.055_643_4,
            -0.204_025_9,
            1.057_225_2,
        ]);

        if let Some(fm) =
            self.interpolate_matrix(self.forward_matrix_1, self.forward_matrix_2, temp_kelvin)
        {
            return Some(xyz_d65_to_srgb * bradford_d50_to_d65 * fm);
        }

        let cm = self.interpolate_matrix(self.color_matrix_1, self.color_matrix_2, temp_kelvin)?;
        let cam_to_xyz_d50 = cm.try_inverse()?;
        Some(xyz_d65_to_srgb * bradford_d50_to_d65 * cam_to_xyz_d50)
    }

    /// Evaluates the profile's piecewise tone curve on `[0, 1]` (identity if absent).
    pub fn evaluate_tone_curve(&self, x: f32) -> f32 {
        if self.tone_curve.len() < 2 {
            return x;
        }
        let clamped = x.clamp(0.0, 1.0);
        if clamped <= self.tone_curve[0].0 {
            return self.tone_curve[0].1;
        }
        let last = self.tone_curve[self.tone_curve.len() - 1];
        if clamped >= last.0 {
            return last.1;
        }
        let idx = self
            .tone_curve
            .partition_point(|&(px, _)| px < clamped)
            .saturating_sub(1);
        let (x0, y0) = self.tone_curve[idx];
        let (x1, y1) = self.tone_curve[idx + 1];
        let span = (x1 - x0).max(1.0e-6);
        let t = ((clamped - x0) / span).clamp(0.0, 1.0);
        y0 + (y1 - y0) * t
    }

    /// Applies the profile's trilinear HSV HueSatMap (if present) to a linear RGB pixel.
    pub fn apply_hue_sat_map(&self, rgb: [f32; 3], temp_kelvin: f32) -> [f32; 3] {
        let (Some([h_divs, s_divs, v_divs]), Some(data1)) =
            (self.hue_sat_map_dims, self.hue_sat_map_data_1.as_ref())
        else {
            return rgb;
        };
        if h_divs == 0 || s_divs == 0 || v_divs == 0 {
            return rgb;
        }
        let expected = h_divs.saturating_mul(s_divs).saturating_mul(v_divs);
        if data1.len() < expected {
            return rgb;
        }
        let data2 = self
            .hue_sat_map_data_2
            .as_ref()
            .filter(|d| d.len() >= expected);
        let blend = if data2.is_some() {
            self.dual_illuminant_weight(temp_kelvin)
        } else {
            0.0
        };

        let (h_deg, s, v) = rgb_to_hsv(rgb);
        let h_pos = (h_deg / 360.0).rem_euclid(1.0) * (h_divs as f32);
        let h0 = (h_pos.floor() as usize) % h_divs;
        let h1 = (h0 + 1) % h_divs;
        let hf = h_pos - h_pos.floor();

        let (s0, s1, sf) = grid_coord(s.clamp(0.0, 1.0), s_divs);
        let (v0, v1, vf) = grid_coord(v.clamp(0.0, 1.0), v_divs);

        let sample = |hi: usize, si: usize, vi: usize| -> [f32; 3] {
            let idx = (vi * h_divs + hi) * s_divs + si;
            let a = data1[idx];
            if let Some(d2) = data2 {
                let b = d2[idx];
                [
                    a[0] + (b[0] - a[0]) * blend,
                    a[1] + (b[1] - a[1]) * blend,
                    a[2] + (b[2] - a[2]) * blend,
                ]
            } else {
                a
            }
        };

        let mut delta = [0.0_f32; 3];
        for (vi, vw) in [(v0, 1.0 - vf), (v1, vf)] {
            for (hi, hw) in [(h0, 1.0 - hf), (h1, hf)] {
                for (si, sw) in [(s0, 1.0 - sf), (s1, sf)] {
                    let w = vw * hw * sw;
                    let entry = sample(hi, si, vi);
                    delta[0] += entry[0] * w;
                    delta[1] += entry[1] * w;
                    delta[2] += entry[2] * w;
                }
            }
        }

        let new_h = (h_deg + delta[0]).rem_euclid(360.0);
        let new_s = (s * delta[1]).clamp(0.0, 1.0);
        let new_v = (v * delta[2]).max(0.0);
        hsv_to_rgb(new_h, new_s, new_v)
    }

    /// Applies HueSatMap and optional ProfileToneCurve to a linear RGB32F frame in parallel.
    pub fn apply_look_to_rgb32f(&self, pixels: &mut [[f32; 3]], temp_kelvin: f32) {
        let has_map = self.hue_sat_map_dims.is_some() && self.hue_sat_map_data_1.is_some();
        let has_curve = self.tone_curve.len() >= 2;
        if !has_map && !has_curve {
            return;
        }
        pixels.par_iter_mut().for_each(|p| {
            let mut rgb = *p;
            if has_map {
                rgb = self.apply_hue_sat_map(rgb, temp_kelvin);
            }
            if has_curve {
                // Apply luminance-preserving tone curve inside [0, 1] while keeping >1.0 headroom.
                let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
                if (1.0e-5..=1.0).contains(&max_c) {
                    let mapped = self.evaluate_tone_curve(max_c);
                    let scale = mapped / max_c;
                    rgb = [rgb[0] * scale, rgb[1] * scale, rgb[2] * scale];
                }
            }
            *p = rgb;
        });
    }
}

pub fn load_dcp_file(path: &Path) -> Result<DcpProfile, String> {
    let file_type = fs::metadata(path)
        .map_err(|error| format!("Failed to inspect DCP '{}': {error}", path.display()))?;
    if !file_type.is_file() || file_type.len() > MAX_DCP_FILE_BYTES as u64 {
        return Err(format!(
            "DCP must be a regular file of at most {MAX_DCP_FILE_BYTES} bytes."
        ));
    }
    let mut bytes = Vec::with_capacity(file_type.len() as usize);
    fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_DCP_FILE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| format!("Failed to read DCP '{}': {error}", path.display()))?;
    parse_dcp_bytes(&bytes)
}

pub fn parse_dcp_bytes(bytes: &[u8]) -> Result<DcpProfile, String> {
    if bytes.len() < 8 {
        return Err("DCP file is too short".to_string());
    }
    if bytes.len() > MAX_DCP_FILE_BYTES {
        return Err(format!(
            "DCP file exceeds {} byte limit",
            MAX_DCP_FILE_BYTES
        ));
    }

    let little_endian = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err("Invalid DCP byte-order marker".to_string()),
    };

    let rd16 = |off: usize| -> Option<u16> {
        let slice: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
        Some(if little_endian {
            u16::from_le_bytes(slice)
        } else {
            u16::from_be_bytes(slice)
        })
    };
    let rd32 = |off: usize| -> Option<u32> {
        let slice: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
        Some(if little_endian {
            u32::from_le_bytes(slice)
        } else {
            u32::from_be_bytes(slice)
        })
    };
    let rdi32 = |off: usize| -> Option<i32> { rd32(off).map(|v| v as i32) };
    let rdf32 = |off: usize| -> Option<f32> { rd32(off).map(f32::from_bits) };

    let magic = rd16(2).ok_or("Missing DCP magic number")?;
    if magic != 0x4352 && magic != 42 {
        return Err(format!("Unsupported DCP TIFF magic 0x{magic:04X}"));
    }

    let ifd_offset = rd32(4).ok_or("Missing DCP IFD offset")? as usize;
    let entry_count = rd16(ifd_offset).ok_or("Truncated DCP IFD header")? as usize;

    let ifd_end = entry_count * 12 + 2;
    if ifd_offset.saturating_add(ifd_end) > bytes.len() {
        return Err("Truncated DCP tag directory".into());
    }
    let mut profile = DcpProfile {
        profile_name: String::new(),
        unique_camera_model: String::new(),
        illuminant_1_kelvin: None,
        illuminant_2_kelvin: None,
        color_matrix_1: None,
        color_matrix_2: None,
        camera_calibration_1: None,
        camera_calibration_2: None,
        analog_balance: None,
        camera_calibration_signature: String::new(),
        profile_calibration_signature: String::new(),
        forward_matrix_1: None,
        forward_matrix_2: None,
        hue_sat_map_dims: None,
        hue_sat_map_data_1: None,
        hue_sat_map_data_2: None,
        hue_sat_map_encoding: 0,
        look_table_dims: None,
        look_table_data: None,
        look_table_encoding: 0,
        tone_curve: Vec::new(),
        baseline_exposure_offset: 0.,
        tone_lut: Vec::new(),
        style_gain: 1.,
    };

    let mut tags = std::collections::HashSet::new();
    for idx in 0..entry_count {
        let entry_off = ifd_offset + 2 + idx * 12;
        let (Some(tag), Some(field_type), Some(count)) =
            (rd16(entry_off), rd16(entry_off + 2), rd32(entry_off + 4))
        else {
            break;
        };
        // Each TIFF tag can occur once per directory. Reject duplicates before
        // a short corrupt file can request the same large allocation repeatedly.
        if !tags.insert(tag) {
            return Err(format!("Duplicate DCP tag {tag}"));
        }
        let count_usize = count as usize;
        let type_size = tiff_type_size(field_type);
        let total_bytes = count_usize.saturating_mul(type_size);
        let data_off = if total_bytes <= 4 {
            entry_off + 8
        } else {
            match rd32(entry_off + 8) {
                Some(off) => off as usize,
                None => continue,
            }
        };
        if data_off.saturating_add(total_bytes) > bytes.len() {
            continue;
        }

        match tag {
            TAG_UNIQUE_CAMERA_MODEL if field_type == 2 => {
                if let Some(raw) = bytes.get(data_off..data_off.saturating_add(count_usize)) {
                    profile.unique_camera_model = decode_ascii_tag(raw);
                }
            }
            TAG_PROFILE_NAME if field_type == 2 => {
                if let Some(raw) = bytes.get(data_off..data_off.saturating_add(count_usize)) {
                    profile.profile_name = decode_ascii_tag(raw);
                }
            }
            TAG_CALIBRATION_ILLUMINANT_1 if count_usize >= 1 => {
                if let Some(code) = rd16(data_off) {
                    profile.illuminant_1_kelvin = exif_illuminant_to_kelvin(code);
                }
            }
            TAG_CALIBRATION_ILLUMINANT_2 if count_usize >= 1 => {
                if let Some(code) = rd16(data_off) {
                    profile.illuminant_2_kelvin = exif_illuminant_to_kelvin(code);
                }
            }
            TAG_COLOR_MATRIX_1 if field_type == 10 && count_usize == 9 => {
                profile.color_matrix_1 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_COLOR_MATRIX_2 if field_type == 10 && count_usize == 9 => {
                profile.color_matrix_2 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_CAMERA_CALIBRATION_1 if field_type == 10 && count_usize == 9 => {
                profile.camera_calibration_1 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_CAMERA_CALIBRATION_2 if field_type == 10 && count_usize == 9 => {
                profile.camera_calibration_2 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_ANALOG_BALANCE if (field_type == 5 || field_type == 10) && count_usize == 3 => {
                profile.analog_balance =
                    read_positive_rational_vec3(data_off, field_type, &rd32, &rdi32);
            }
            TAG_CAMERA_CALIBRATION_SIGNATURE if field_type == 2 => {
                if let Some(raw) = bytes.get(data_off..data_off.saturating_add(count_usize)) {
                    profile.camera_calibration_signature = decode_ascii_tag(raw);
                }
            }
            TAG_PROFILE_CALIBRATION_SIGNATURE if field_type == 2 => {
                if let Some(raw) = bytes.get(data_off..data_off.saturating_add(count_usize)) {
                    profile.profile_calibration_signature = decode_ascii_tag(raw);
                }
            }
            TAG_FORWARD_MATRIX_1 if field_type == 10 && count_usize == 9 => {
                profile.forward_matrix_1 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_FORWARD_MATRIX_2 if field_type == 10 && count_usize == 9 => {
                profile.forward_matrix_2 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_HUE_SAT_MAP_DIMS | TAG_LOOK_TABLE_DIMS if field_type == 4 && count_usize == 3 => {
                if let (Some(h), Some(s), Some(v)) =
                    (rd32(data_off), rd32(data_off + 4), rd32(data_off + 8))
                {
                    let total = (h as usize)
                        .saturating_mul(s as usize)
                        .saturating_mul(v as usize);
                    if total > 0 && total <= MAX_HUE_SAT_MAP_ENTRIES {
                        let dims = Some([h as usize, s as usize, v as usize]);
                        if tag == TAG_HUE_SAT_MAP_DIMS {
                            profile.hue_sat_map_dims = dims;
                        } else {
                            profile.look_table_dims = dims;
                        }
                    }
                }
            }
            TAG_HUE_SAT_MAP_DATA_1 | TAG_HUE_SAT_MAP_DATA_2 | TAG_LOOK_TABLE_DATA
                if field_type == 11 && count_usize.is_multiple_of(3) =>
            {
                let entries = count_usize / 3;
                if (1..=MAX_HUE_SAT_MAP_ENTRIES).contains(&entries) {
                    let table = read_f32_triples(data_off, entries, &rdf32);
                    match tag {
                        TAG_HUE_SAT_MAP_DATA_1 => profile.hue_sat_map_data_1 = table,
                        TAG_HUE_SAT_MAP_DATA_2 => profile.hue_sat_map_data_2 = table,
                        _ => profile.look_table_data = table,
                    }
                }
            }
            TAG_HUE_SAT_MAP_ENCODING | TAG_LOOK_TABLE_ENCODING => {
                let encoding = match (field_type, count_usize) {
                    (4, 1) => rd32(data_off).unwrap_or(u32::MAX),
                    _ => u32::MAX,
                };
                if tag == TAG_HUE_SAT_MAP_ENCODING {
                    profile.hue_sat_map_encoding = encoding;
                } else {
                    profile.look_table_encoding = encoding;
                }
            }
            TAG_BASELINE_EXPOSURE_OFFSET if field_type == 10 && count_usize == 1 => {
                if let (Some(num), Some(den)) = (rdi32(data_off), rdi32(data_off + 4)) {
                    let ev = num as f32 / den as f32;
                    if ev.abs() <= 16. {
                        profile.baseline_exposure_offset = ev;
                        profile.style_gain = ev.exp2();
                    }
                }
            }
            TAG_PROFILE_TONE_CURVE
                if field_type == 11 && count_usize >= 4 && count_usize.is_multiple_of(2) =>
            {
                let pairs = (count_usize / 2).min(4096);
                let mut pts = Vec::with_capacity(pairs);
                for i in 0..pairs {
                    if let (Some(x), Some(y)) =
                        (rdf32(data_off + i * 8), rdf32(data_off + i * 8 + 4))
                        && x.is_finite()
                        && y.is_finite()
                    {
                        pts.push((x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
                    }
                }
                pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                profile.tone_curve = pts;
            }
            _ => {}
        }
    }

    if profile.color_matrix_1.is_none() && profile.forward_matrix_1.is_none() {
        return Err("DCP file does not contain ColorMatrix1 or ForwardMatrix1".to_string());
    }

    profile.tone_lut = v15::tone_lut(&profile.tone_curve);
    Ok(profile)
}

/// Extracts per-body `CameraCalibration1/2`, `AnalogBalance`, and
/// `CameraCalibrationSignature` from a TIFF/DNG container's IFD0.
/// Non-TIFF/non-DNG or truncated inputs safely return default (identity).
pub fn read_dng_calibration_context(bytes: &[u8]) -> CameraCalibrationContext {
    let mut ctx = CameraCalibrationContext::default();
    if bytes.len() < 8 {
        return ctx;
    }
    let little_endian = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return ctx,
    };
    let rd16 = |off: usize| -> Option<u16> {
        let slice: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
        Some(if little_endian {
            u16::from_le_bytes(slice)
        } else {
            u16::from_be_bytes(slice)
        })
    };
    let rd32 = |off: usize| -> Option<u32> {
        let slice: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
        Some(if little_endian {
            u32::from_le_bytes(slice)
        } else {
            u32::from_be_bytes(slice)
        })
    };
    let rdi32 = |off: usize| -> Option<i32> { rd32(off).map(|v| v as i32) };

    if rd16(2) != Some(42) {
        return ctx;
    }
    let Some(ifd_offset) = rd32(4).map(|v| v as usize) else {
        return ctx;
    };
    let Some(entry_count) = rd16(ifd_offset).map(|v| v as usize) else {
        return ctx;
    };
    let ifd_end = entry_count.saturating_mul(12).saturating_add(2);
    if ifd_offset.saturating_add(ifd_end) > bytes.len() {
        return ctx;
    }

    for idx in 0..entry_count {
        let entry_off = ifd_offset + 2 + idx * 12;
        let (Some(tag), Some(field_type), Some(count)) =
            (rd16(entry_off), rd16(entry_off + 2), rd32(entry_off + 4))
        else {
            break;
        };
        if !matches!(
            tag,
            TAG_CAMERA_CALIBRATION_1
                | TAG_CAMERA_CALIBRATION_2
                | TAG_ANALOG_BALANCE
                | TAG_CAMERA_CALIBRATION_SIGNATURE
        ) {
            continue;
        }
        let count_usize = count as usize;
        let total_bytes = count_usize.saturating_mul(tiff_type_size(field_type));
        let data_off = if total_bytes <= 4 {
            entry_off + 8
        } else {
            match rd32(entry_off + 8) {
                Some(off) => off as usize,
                None => continue,
            }
        };
        if data_off.saturating_add(total_bytes) > bytes.len() {
            continue;
        }
        match tag {
            TAG_CAMERA_CALIBRATION_1 if field_type == 10 && count_usize == 9 => {
                ctx.camera_calibration_1 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_CAMERA_CALIBRATION_2 if field_type == 10 && count_usize == 9 => {
                ctx.camera_calibration_2 = read_srational_mat3(data_off, &rdi32);
            }
            TAG_ANALOG_BALANCE if (field_type == 5 || field_type == 10) && count_usize == 3 => {
                ctx.analog_balance =
                    read_positive_rational_vec3(data_off, field_type, &rd32, &rdi32);
            }
            TAG_CAMERA_CALIBRATION_SIGNATURE if field_type == 2 => {
                if let Some(raw) = bytes.get(data_off..data_off.saturating_add(count_usize)) {
                    ctx.camera_calibration_signature = decode_ascii_tag(raw);
                }
            }
            _ => {}
        }
    }

    ctx
}

#[tauri::command]
pub fn inspect_dcp_profile(path: String) -> Result<DcpProfileSummary, String> {
    let profile = load_dcp_file(Path::new(&path))?;
    Ok(profile.summary())
}

fn tiff_type_size(field_type: u16) -> usize {
    match field_type {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

fn decode_ascii_tag(raw: &[u8]) -> String {
    let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
    String::from_utf8_lossy(trimmed).trim().to_string()
}

fn exif_illuminant_to_kelvin(code: u16) -> Option<f32> {
    match code {
        1 | 9 | 20 => Some(5500.0), // Daylight / Fine weather / D55
        2 | 14 => Some(4200.0),     // Fluorescent / Cool White
        3 | 17 => Some(2856.0),     // Tungsten / Standard Light A
        4 => Some(5500.0),          // Flash
        10 => Some(6500.0),         // Cloudy
        11 => Some(7500.0),         // Shade
        12 => Some(6400.0),         // Daylight fluorescent
        13 => Some(5000.0),         // Day white fluorescent
        15 => Some(3500.0),         // White fluorescent
        18 => Some(4874.0),         // Standard Light B
        19 => Some(6774.0),         // Standard Light C
        21 => Some(6504.0),         // D65
        22 => Some(7504.0),         // D75
        23 => Some(5003.0),         // D50
        24 => Some(3200.0),         // ISO Studio Tungsten
        _ => None,
    }
}

fn read_srational_mat3(off: usize, rdi32: &dyn Fn(usize) -> Option<i32>) -> Option<[f32; 9]> {
    let mut out = [0.0_f32; 9];
    for (i, slot) in out.iter_mut().enumerate() {
        let num = rdi32(off + i * 8)? as f64;
        let den = rdi32(off + i * 8 + 4)? as f64;
        if den.abs() < 1.0e-12 {
            return None;
        }
        *slot = (num / den) as f32;
    }
    Some(out)
}

fn read_positive_rational_vec3(
    off: usize,
    field_type: u16,
    rd32: &dyn Fn(usize) -> Option<u32>,
    rdi32: &dyn Fn(usize) -> Option<i32>,
) -> Option<[f32; 3]> {
    let mut out = [0.0_f32; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let val = if field_type == 5 {
            let num = rd32(off + i * 8)? as f64;
            let den = rd32(off + i * 8 + 4)? as f64;
            if den.abs() < 1.0e-12 {
                return None;
            }
            (num / den) as f32
        } else {
            let num = rdi32(off + i * 8)? as f64;
            let den = rdi32(off + i * 8 + 4)? as f64;
            if den.abs() < 1.0e-12 {
                return None;
            }
            (num / den) as f32
        };
        if !val.is_finite() || val <= 1.0e-6 {
            return None;
        }
        *slot = val;
    }
    Some(out)
}

fn read_f32_triples(
    off: usize,
    entries: usize,
    rdf32: &dyn Fn(usize) -> Option<f32>,
) -> Option<Vec<[f32; 3]>> {
    let mut out = Vec::with_capacity(entries);
    for i in 0..entries {
        let base = off + i * 12;
        let a = rdf32(base)?;
        let b = rdf32(base + 4)?;
        let c = rdf32(base + 8)?;
        if !(a.abs() <= 360.0 && (0.0..=1024.).contains(&b) && (0.0..=1024.).contains(&c)) {
            return None;
        }
        out.push([a, b, c]);
    }
    Some(out)
}

fn grid_coord(norm: f32, divs: usize) -> (usize, usize, f32) {
    if divs <= 1 {
        return (0, 0, 0.0);
    }
    let pos = norm * ((divs - 1) as f32);
    let i0 = (pos.floor() as usize).min(divs - 1);
    let i1 = (i0 + 1).min(divs - 1);
    (i0, i1, pos - (i0 as f32))
}

fn rgb_to_hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
    let r = rgb[0].max(0.0);
    let g = rgb[1].max(0.0);
    let b = rgb[2].max(0.0);
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let delta = max_c - min_c;
    let s = if max_c > 1.0e-6 { delta / max_c } else { 0.0 };
    let h = if delta <= 1.0e-6 {
        0.0
    } else if (max_c - r).abs() <= 1.0e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max_c - g).abs() <= 1.0e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    (h, s, max_c)
}

fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let h_prime = h_deg.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h_prime.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = v - c;
    [r1 + m, g1 + m, b1 + m]
}

#[cfg(test)]
pub(crate) use tests::build_synthetic_dcp_bytes;

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn build_synthetic_dcp_bytes() -> Vec<u8> {
        let mut buf = Vec::new();
        // Little-endian DCP header ("II", magic 0x4352, IFD at offset 8)
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&0x4352_u16.to_le_bytes());
        buf.extend_from_slice(&8_u32.to_le_bytes());

        let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (TAG_UNIQUE_CAMERA_MODEL, 2, 10, b"Sony A7RV\0".to_vec()),
            (TAG_PROFILE_NAME, 2, 14, b"Camera Neutral\0"[..14].to_vec()),
            (
                TAG_CALIBRATION_ILLUMINANT_1,
                3,
                1,
                17_u16.to_le_bytes().to_vec(),
            ), // StdA 2856K
            (
                TAG_CALIBRATION_ILLUMINANT_2,
                3,
                1,
                21_u16.to_le_bytes().to_vec(),
            ), // D65 6504K
            (
                TAG_COLOR_MATRIX_1,
                10,
                9,
                [
                    10000_i32, 10000, 0, 10000, 0, 10000, 0, 10000, 10000, 10000, 0, 10000, 0,
                    10000, 0, 10000, 10000, 10000,
                ]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            ),
            (
                TAG_COLOR_MATRIX_2,
                10,
                9,
                [
                    20000_i32, 10000, 0, 10000, 0, 10000, 0, 10000, 20000, 10000, 0, 10000, 0,
                    10000, 0, 10000, 20000, 10000,
                ]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            ),
            (
                TAG_HUE_SAT_MAP_DIMS,
                4,
                3,
                [2_u32, 2, 1].iter().flat_map(|v| v.to_le_bytes()).collect(),
            ),
            (
                TAG_HUE_SAT_MAP_DATA_1,
                11,
                12,
                // 2 hue * 2 sat * 1 val entries: slight +10 deg hue shift, 1.1x sat, 1.0x val
                [
                    10.0_f32, 1.1, 1.0, 10.0, 1.1, 1.0, 10.0, 1.1, 1.0, 10.0, 1.1, 1.0,
                ]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            ),
            (
                TAG_HUE_SAT_MAP_DATA_2,
                11,
                12,
                [-10.0_f32, 0.9, 1.0]
                    .repeat(4)
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect(),
            ),
            (
                TAG_LOOK_TABLE_DIMS,
                4,
                3,
                [1_u32, 2, 2].iter().flat_map(|v| v.to_le_bytes()).collect(),
            ),
            (
                TAG_LOOK_TABLE_DATA,
                11,
                12,
                [0.0_f32, 1., 1., 10., 1.2, 1., 0., 1., 1., 30., 0.8, 0.9]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect(),
            ),
            (TAG_LOOK_TABLE_ENCODING, 4, 1, 1_u32.to_le_bytes().to_vec()),
            (
                TAG_PROFILE_TONE_CURVE,
                11,
                6,
                [0.0_f32, 0.0, 0.5, 0.6, 1.0, 1.0]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect(),
            ),
        ];

        buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let mut data_offset = 8 + 2 + entries.len() * 12 + 4;
        let mut payload = Vec::new();

        for (tag, ftype, count, data) in &entries {
            buf.extend_from_slice(&tag.to_le_bytes());
            buf.extend_from_slice(&ftype.to_le_bytes());
            buf.extend_from_slice(&count.to_le_bytes());
            if data.len() <= 4 {
                let mut inline = [0_u8; 4];
                inline[..data.len()].copy_from_slice(data);
                buf.extend_from_slice(&inline);
            } else {
                buf.extend_from_slice(&(data_offset as u32).to_le_bytes());
                data_offset += data.len();
                payload.extend_from_slice(data);
            }
        }
        buf.extend_from_slice(&0_u32.to_le_bytes()); // next IFD = 0
        buf.extend_from_slice(&payload);
        buf
    }

    #[test]
    fn parses_synthetic_dcp_and_evaluates_dual_illuminant_curve_and_map() {
        let bytes = build_synthetic_dcp_bytes();
        let profile = parse_dcp_bytes(&bytes).expect("parse synthetic DCP");
        assert_eq!(profile.unique_camera_model, "Sony A7RV");
        assert_eq!(profile.illuminant_1_kelvin, Some(2856.0));
        assert_eq!(profile.illuminant_2_kelvin, Some(6504.0));

        // Dual illuminant weight is 0 at 2856K, 1 at 6504K, and ~0.5 in mired midpoint (~3970K)
        assert!((profile.dual_illuminant_weight(2856.0) - 0.0).abs() < 1.0e-4);
        assert!((profile.dual_illuminant_weight(6504.0) - 1.0).abs() < 1.0e-4);
        let mid = profile.dual_illuminant_weight(4000.0);
        assert!((0.45..=0.58).contains(&mid));

        // Tone curve lifts midtone 0.5 -> 0.6
        assert!((profile.evaluate_tone_curve(0.5) - 0.6).abs() < 1.0e-5);
        assert!((profile.evaluate_tone_curve(0.25) - 0.3).abs() < 1.0e-5);

        // HueSatMap increases saturation while keeping finite RGB
        let mapped = profile.apply_hue_sat_map([0.6, 0.3, 0.2], 5500.0);
        assert!(mapped.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(profile.camera_to_linear_srgb_matrix(5500.0).is_some());
    }

    #[test]
    fn rejects_invalid_dcp_header_without_panicking() {
        assert!(parse_dcp_bytes(b"NOT_A_DCP").is_err());
        assert!(parse_dcp_bytes(&[]).is_err());
    }
}
