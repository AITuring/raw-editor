//! V15 color rendering for three-channel input. See the Adobe DNG specification,
//! chapter 6 and the ProfileHueSatMapEncoding / ProfileLookTableEncoding tags.
//! The caller handles sensor normalization, clipping reconstruction and WB.
//! Per-camera `CameraCalibration1/2`, `AnalogBalance` and user white-balance
//! adjustments follow DNG Specification chapter 6 when present and default to
//! identity for standalone profiles without overrides.

use super::{
    CameraCalibrationContext, DcpProfile, WhiteBalanceShift, grid_coord, hsv_to_rgb, rgb_to_hsv,
};
use crate::color_management::{linear_to_srgb_channel, srgb_to_linear_channel};
use nalgebra::{Matrix3, Vector3};
use std::borrow::Cow;

type Rgb = [f32; 3];
type Matrix = [[f32; 3]; 3];

// Linear ProPhoto RGB (ROMM, D50). The two sRGB conversions include Bradford
// adaptation between the editor D65 white and the profile connection space.
const XYZ_TO_ROMM: Matrix = [
    [1.345_943_3, -0.255_607_52, -0.051_111_83],
    [-0.544_598_8, 1.508_167_3, 0.020_535_11],
    [0., 0., 1.211_812_7],
];
const SRGB_TO_ROMM: Matrix = [
    [0.529_345_9, 0.330_072_8, 0.140_581_27],
    [0.098_374_34, 0.873_461, 0.028_164_63],
    [0.016_883_22, 0.117_672_47, 0.865_444_3],
];
const ROMM_TO_SRGB: Matrix = [
    [2.034_076, -0.727_334_2, -0.306_741_74],
    [-0.228_813_32, 1.231_730_1, -0.002_916_84],
    [-0.008_569_84, -0.153_286_58, 1.161_856_4],
];

#[inline]
fn convert(m: &Matrix, [r, g, b]: Rgb) -> Rgb {
    m.map(|[x, y, z]| x * r + y * g + z * b)
}

/// Reusable transform for a single shot. No per-pixel matrix inverses or
/// interpolation between illuminants. Single maps are borrowed without a copy.
pub struct DcpTransform<'a> {
    balanced_to_romm: Matrix,
    hue_sat: Option<Table<'a>>,
}

impl DcpTransform<'_> {
    /// Accepts white-balanced camera values. Matrix calibration and HueSatMap
    /// are independent of the optional look and profile tone curve.
    #[inline]
    pub fn calibrate(&self, balanced: Rgb) -> Rgb {
        let mut color = convert(&self.balanced_to_romm, balanced);
        if let Some(map) = &self.hue_sat {
            color = map.apply(color);
        }
        convert(&ROMM_TO_SRGB, color)
    }
}

impl DcpProfile {
    fn effective_analog_balance(&self, ctx: &CameraCalibrationContext) -> Matrix3<f32> {
        let ab = ctx
            .analog_balance
            .or(self.analog_balance)
            .filter(|v| v.iter().all(|x| x.is_finite() && *x > 1.0e-6))
            .unwrap_or([1.0, 1.0, 1.0]);
        Matrix3::from_diagonal(&Vector3::from(ab))
    }

    /// DNG Spec chapter 6: apply DNG `CameraCalibration1/2` only when
    /// `CameraCalibrationSignature` matches `ProfileCalibrationSignature`.
    fn effective_camera_calibrations(
        &self,
        ctx: &CameraCalibrationContext,
    ) -> (Option<[f32; 9]>, Option<[f32; 9]>) {
        if ctx.camera_calibration_1.is_some() || ctx.camera_calibration_2.is_some() {
            if ctx.camera_calibration_signature == self.profile_calibration_signature {
                return (ctx.camera_calibration_1, ctx.camera_calibration_2);
            }
            return (None, None);
        }
        if (self.camera_calibration_1.is_some() || self.camera_calibration_2.is_some())
            && (self.camera_calibration_signature.is_empty()
                || self.camera_calibration_signature == self.profile_calibration_signature)
        {
            return (self.camera_calibration_1, self.camera_calibration_2);
        }
        (None, None)
    }

    fn interpolate_calibration_at(
        &self,
        c1: Option<[f32; 9]>,
        c2: Option<[f32; 9]>,
        k: f32,
    ) -> Matrix3<f32> {
        self.interpolate_matrix(c1, c2, k)
            .filter(|m| m.iter().all(|x| x.is_finite()) && m.determinant().abs() > 1.0e-8)
            .unwrap_or_else(Matrix3::identity)
    }

    #[cfg(test)]
    fn shot_temperature(&self, wb: Rgb, fallback: f32) -> f32 {
        self.shot_temperature_with_calibration(wb, fallback, &Matrix3::identity(), None, None)
    }

    /// Solve the neutral/illuminant dependency in reciprocal temperature.
    /// A bounded bracket avoids oscillation between two calibration matrices.
    fn shot_temperature_with_calibration(
        &self,
        wb: Rgb,
        fallback: f32,
        ab: &Matrix3<f32>,
        cc1: Option<[f32; 9]>,
        cc2: Option<[f32; 9]>,
    ) -> f32 {
        let (Some(a), Some(b), Some(k1), Some(k2)) = (
            self.color_matrix_1,
            self.color_matrix_2,
            self.illuminant_1_kelvin,
            self.illuminant_2_kelvin,
        ) else {
            return fallback;
        };
        let (mut lo, mut hi) = (0., 1.);
        let mut kelvin = fallback;
        for _ in 0..18 {
            let t = 0.5 * (lo + hi);
            let cm_arr: [f32; 9] = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
            let cm = Matrix3::from_row_slice(&cm_arr);
            let cc = match (cc1, cc2) {
                (Some(x), Some(y)) => {
                    let arr: [f32; 9] = std::array::from_fn(|i| x[i] + t * (y[i] - x[i]));
                    Matrix3::from_row_slice(&arr)
                }
                (Some(x), None) => Matrix3::from_row_slice(&x),
                (None, Some(y)) => Matrix3::from_row_slice(&y),
                (None, None) => Matrix3::identity(),
            };
            let cc = if cc.iter().all(|x| x.is_finite()) && cc.determinant().abs() > 1.0e-8 {
                cc
            } else {
                Matrix3::identity()
            };
            let xyz_to_cam_mat = *ab * cc * cm;
            let xyz_to_camera: [f32; 9] =
                std::array::from_fn(|idx| xyz_to_cam_mat[(idx / 3, idx % 3)]);
            let Some(estimate) = crate::raw_processing::correlated_color_temperature(
                [wb[0], wb[1], wb[2], 1.],
                &xyz_to_camera,
            ) else {
                return fallback;
            };
            kelvin = 1. / ((1. - t) / k1 + t / k2);
            let weight = self.dual_illuminant_weight(estimate as f32);
            if (weight - t).abs() < 1e-5 {
                break;
            }
            if weight > t {
                lo = t;
            } else {
                hi = t;
            }
        }
        kelvin
    }

    /// Maps a user white-balance adjustment (in shader coordinates) back into
    /// camera-space WB gains and self-consistent dual-illuminant temperature.
    fn resolve_user_wb(
        &self,
        as_shot_wb: Rgb,
        fallback: f32,
        ab: &Matrix3<f32>,
        cc1: Option<[f32; 9]>,
        cc2: Option<[f32; 9]>,
        shift: WhiteBalanceShift,
    ) -> Option<(Rgb, f32)> {
        let k_shot = self.shot_temperature_with_calibration(as_shot_wb, fallback, ab, cc1, cc2);
        if shift.is_neutral() {
            return Some((as_shot_wb, k_shot));
        }
        let xyz_src = shader_wb_source_xyz(shift.temperature_shader, shift.tint_shader);
        let adapt_shift = bradford_adapt(D65, xyz_src)?;
        let n_shot = Vector3::new(
            1.0 / as_shot_wb[0],
            1.0 / as_shot_wb[1],
            1.0 / as_shot_wb[2],
        );

        if self.color_matrix_1.is_some() || self.color_matrix_2.is_some() {
            let cc_shot = self.interpolate_calibration_at(cc1, cc2, k_shot);
            let cm_shot =
                self.interpolate_matrix(self.color_matrix_1, self.color_matrix_2, k_shot)?;
            let xyz_shot = (*ab * cc_shot * cm_shot).try_inverse()? * n_shot;
            let xyz_target = adapt_shift * xyz_shot;
            let mut k = k_shot;
            let mut wb = as_shot_wb;
            for _ in 0..6 {
                let cc_k = self.interpolate_calibration_at(cc1, cc2, k);
                let cm_k = self.interpolate_matrix(self.color_matrix_1, self.color_matrix_2, k)?;
                let raw_neutral = (*ab * cc_k * cm_k) * xyz_target;
                if !raw_neutral.iter().all(|v| v.is_finite()) || raw_neutral.y <= 1.0e-6 {
                    break;
                }
                let floor = 1.0e-4 * raw_neutral.y;
                let n_user = raw_neutral.map(|v| v.max(floor));
                wb = [n_user.y / n_user.x, 1.0, n_user.y / n_user.z];
                let k_next = self.shot_temperature_with_calibration(wb, fallback, ab, cc1, cc2);
                if (k_next - k).abs() < 0.5 {
                    k = k_next;
                    break;
                }
                k = k_next;
            }
            return Some((wb, k));
        }

        let fm = self
            .interpolate_matrix(self.forward_matrix_1, self.forward_matrix_2, k_shot)
            .and_then(normalized_forward)?;
        let ab_cc = *ab * self.interpolate_calibration_at(cc1, cc2, k_shot);
        let ab_cc_inv = ab_cc.try_inverse()?;
        let ref_neutral_shot = ab_cc_inv * n_shot;
        let ref_rel = fm.try_inverse()? * (adapt_shift * D50);
        let raw_neutral = ab_cc * ref_neutral_shot.component_mul(&ref_rel);
        if !raw_neutral.iter().all(|v| v.is_finite()) || raw_neutral.y <= 1.0e-6 {
            return Some((as_shot_wb, k_shot));
        }
        let floor = 1.0e-4 * raw_neutral.y;
        let n_user = raw_neutral.map(|v| v.max(floor));
        Some(([n_user.y / n_user.x, 1.0, n_user.y / n_user.z], k_shot))
    }

    /// The gains must match those used to balance the camera samples. A
    /// ForwardMatrix already includes chromatic adaptation and expects WB.
    /// A ColorMatrix instead transforms scene XYZ to unbalanced camera RGB.
    pub fn prepare_v15(&self, wb: Rgb, fallback_kelvin: f32) -> Option<DcpTransform<'_>> {
        self.prepare_v15_calibrated(
            wb,
            fallback_kelvin,
            &CameraCalibrationContext::default(),
            WhiteBalanceShift::default(),
        )
        .map(|(transform, _)| transform)
    }

    /// Full DNG chapter 6 preparation incorporating per-body `CameraCalibration1/2`,
    /// `AnalogBalance`, and unified user white-balance adjustment. Returns both
    /// the compiled transform and the effective camera-space WB gains.
    pub fn prepare_v15_calibrated(
        &self,
        as_shot_wb: Rgb,
        fallback_kelvin: f32,
        ctx: &CameraCalibrationContext,
        wb_shift: WhiteBalanceShift,
    ) -> Option<(DcpTransform<'_>, Rgb)> {
        if !as_shot_wb.iter().all(|x| x.is_finite() && *x > 0.) {
            return None;
        }
        let ab = self.effective_analog_balance(ctx);
        let (cc1, cc2) = self.effective_camera_calibrations(ctx);
        let (wb, k) = self.resolve_user_wb(as_shot_wb, fallback_kelvin, &ab, cc1, cc2, wb_shift)?;
        let cc = self.interpolate_calibration_at(cc1, cc2, k);
        let ab_cc = ab * cc;
        let camera_neutral = Vector3::from(wb.map(f32::recip));
        let undo_wb = Matrix3::from_diagonal(&camera_neutral);

        let matrix = self
            .interpolate_matrix(self.forward_matrix_1, self.forward_matrix_2, k)
            .and_then(normalized_forward)
            .and_then(|fm| {
                let ab_cc_inv = ab_cc.try_inverse()?;
                let ref_neutral = ab_cc_inv * camera_neutral;
                if !ref_neutral.iter().all(|x| x.is_finite() && *x > 1.0e-6) {
                    return None;
                }
                let d = Matrix3::from_diagonal(&ref_neutral.map(f32::recip));
                Some(fm * d * ab_cc_inv * undo_wb)
            })
            .or_else(|| {
                let cm = self.interpolate_matrix(self.color_matrix_1, self.color_matrix_2, k)?;
                let to_xyz = (ab_cc * cm).try_inverse()? * undo_wb;
                // Preserve the brightness of the editor's balanced neutral.
                let white = to_xyz * Vector3::repeat(1.);
                let adapt = bradford_adapt(white, D50)?;
                Some(adapt * to_xyz)
            })?;

        let to_romm = Matrix3::from_row_slice(XYZ_TO_ROMM.as_flattened()) * matrix;
        if !to_romm.iter().all(|x| x.is_finite() && x.abs() < 32.) {
            return None;
        }
        Some((
            DcpTransform {
                balanced_to_romm: std::array::from_fn(|i| std::array::from_fn(|j| to_romm[(i, j)])),
                hue_sat: self.hue_sat_table(k),
            },
            wb,
        ))
    }

    fn hue_sat_tables(&self) -> [Option<Table<'_>>; 2] {
        [
            self.hue_sat_map_data_1.as_deref(),
            self.hue_sat_map_data_2.as_deref(),
        ]
        .map(|v| Table::borrow(self.hue_sat_map_dims, v, self.hue_sat_map_encoding))
    }

    pub(super) fn has_hue_sat_v15(&self) -> bool {
        self.hue_sat_tables().iter().any(Option::is_some)
    }

    fn hue_sat_table(&self, k: f32) -> Option<Table<'_>> {
        let [a, b] = self.hue_sat_tables();
        match (a, b) {
            (Some(mut a), Some(b)) => {
                let weight = self.dual_illuminant_weight(k);
                if weight >= 1. {
                    return Some(b);
                }
                if weight > 0. {
                    a.data = Cow::Owned(
                        a.data
                            .iter()
                            .zip(b.data.iter())
                            .map(|(&x, &y)| lerp(x, y, weight))
                            .collect(),
                    );
                }
                Some(a)
            }
            (a, b) => a.or(b),
        }
    }

    fn look_table(&self) -> Option<Table<'_>> {
        Table::borrow(
            self.look_table_dims,
            self.look_table_data.as_deref(),
            self.look_table_encoding,
        )
    }

    pub(crate) fn has_look_table_v15(&self) -> bool {
        self.look_table().is_some()
    }

    pub fn has_style_v15(&self) -> bool {
        self.style_gain != 1. || self.has_look_table_v15() || !self.tone_lut.is_empty()
    }

    /// Apply just the color table, without profile exposure or a second
    /// tone curve when a display transform will handle tonal rendering.
    #[inline]
    pub fn apply_look_only_v15(&self, rgb: Rgb) -> Rgb {
        let Some(table) = self.look_table() else {
            return rgb;
        };
        convert(&ROMM_TO_SRGB, table.apply(convert(&SRGB_TO_ROMM, rgb)))
    }

    /// Style operates on the already calibrated, enhanced image. Keep the
    /// profile's exposure offset with its look so it can be bypassed entirely.
    #[inline]
    pub fn apply_style_v15(&self, rgb: Rgb) -> Rgb {
        let exposed = rgb.map(|v| v * self.style_gain);
        let table = self.look_table();
        if table.is_none() && self.tone_lut.is_empty() {
            return exposed;
        }
        let mut color = convert(&SRGB_TO_ROMM, exposed);
        if let Some(table) = table {
            color = table.apply(color);
        }
        if !self.tone_lut.is_empty() {
            // Preserve hue by mapping the extremes and interpolating the
            // middle channel in the same ratio as before the tone curve.
            let [r, g, b] = color;
            let low = r.min(g).min(b);
            let high = r.max(g).max(b);
            let eval = |x: f32| {
                if !(0.0..1.).contains(&x) {
                    return x;
                }
                let (i, j, f) = grid_coord(x, self.tone_lut.len());
                self.tone_lut[i] + f * (self.tone_lut[j] - self.tone_lut[i])
            };
            let black = eval(low);
            let gain = if high > low {
                (eval(high) - black) / (high - low)
            } else {
                1.
            };
            color = color.map(|x| black + (x - low) * gain);
        }
        convert(&ROMM_TO_SRGB, color)
    }
}

const D50: Vector3<f32> = Vector3::new(0.96422, 1., 0.82521);
const D65: Vector3<f32> = Vector3::new(0.95047, 1., 1.08883);

fn normalized_forward(matrix: Matrix3<f32>) -> Option<Matrix3<f32>> {
    let white = matrix * Vector3::repeat(1.);
    if !white.iter().all(|x| x.is_finite() && *x > 1e-6) {
        return None;
    }
    // Correct rounding in the profile's rational coefficients.
    let result = Matrix3::from_diagonal(&D50.component_div(&white)) * matrix;
    (result.determinant().abs() > 1e-8 && result.iter().all(|x| x.abs() < 16.)).then_some(result)
}

fn bradford_adapt(src: Vector3<f32>, dst: Vector3<f32>) -> Option<Matrix3<f32>> {
    let bradford = Matrix3::new(
        0.8951, 0.2664, -0.1614, -0.7502, 1.7135, 0.0367, 0.0389, -0.0685, 1.0296,
    );
    let src_cones = bradford * src;
    let dst_cones = bradford * dst;
    if !src_cones.iter().all(|x| x.is_finite() && *x > 1e-6)
        || !dst_cones.iter().all(|x| x.is_finite() && *x > 1e-6)
    {
        return None;
    }
    let scale = dst_cones.component_div(&src_cones);
    Some(bradford.try_inverse()? * Matrix3::from_diagonal(&scale) * bradford)
}

/// Mirrors `apply_white_balance` in `shader.wgsl` so user temperature/tint
/// adjustments have identical direction and scale when unified into DCP.
fn shader_wb_source_xyz(temp: f32, tnt: f32) -> Vector3<f32> {
    let mired_src = (153.75154_f32 - temp * 55.0).clamp(40.0, 450.0);
    let t = 1.0e6 / mired_src;
    let inv_t = 1.0 / t;
    let inv_t2 = inv_t * inv_t;
    let inv_t3 = inv_t2 * inv_t;
    let x = if t <= 7000.0 {
        -4.6070e9 * inv_t3 + 2.9678e6 * inv_t2 + 99.11 * inv_t + 0.244063
    } else {
        -2.0064e9 * inv_t3 + 1.9018e6 * inv_t2 + 247.48 * inv_t + 0.237040
    };
    let y_daylight = -3.0 * x * x + 2.870 * x - 0.275;
    let y_src = (y_daylight + tnt * 0.11).clamp(0.10, 0.60);
    let x_src = x.clamp(0.10, 0.65);
    Vector3::new(x_src / y_src, 1.0, (1.0 - x_src - y_src).max(0.01) / y_src)
}

fn lerp(a: Rgb, b: Rgb, f: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + f * (b[i] - a[i]))
}

struct Table<'a> {
    dims: [usize; 3],
    data: Cow<'a, [Rgb]>,
    srgb: bool,
}

impl<'a> Table<'a> {
    fn borrow(dims: Option<[usize; 3]>, data: Option<&'a [Rgb]>, encoding: u32) -> Option<Self> {
        let data = data?;
        let [h, s, v] = dims?;
        if h == 0
            || s < 2
            || v == 0
            || (v > 1 && encoding > 1)
            || h.checked_mul(s)?.checked_mul(v)? != data.len()
        {
            return None;
        }
        Some(Self {
            dims: [h, s, v],
            data: Cow::Borrowed(data),
            srgb: v > 1 && encoding == 1,
        })
    }

    fn apply(&self, rgb: Rgb) -> Rgb {
        // HSV tables are defined for nonnegative ROMM values. Preserve
        // signed out-of-gamut residuals and values above reference white.
        let [r, g, b] = rgb;
        if r.min(g).min(b) < 0. {
            return rgb;
        }
        let (hue, sat, value) = rgb_to_hsv(rgb);
        if sat == 0. {
            return rgb;
        }
        let headroom = value.max(1.);
        let v = if self.srgb {
            linear_to_srgb_channel(value / headroom)
        } else {
            value / headroom
        };
        let [h_count, s_count, v_count] = self.dims;
        let h = hue * (h_count as f32 / 360.);
        let h0 = (h as usize) % h_count;
        let h1 = (h0 + 1) % h_count;
        let (s0, s1, sf) = grid_coord(sat, s_count);
        let (v0, v1, vf) = grid_coord(v, v_count);
        let layer = |z: usize| {
            let row = |x| {
                let offset = (z * h_count + x) * s_count;
                lerp(self.data[offset + s0], self.data[offset + s1], sf)
            };
            lerp(row(h0), row(h1), h.fract())
        };
        let a = layer(v0);
        let [dh, ds, dv] = if v0 == v1 { a } else { lerp(a, layer(v1), vf) };
        let v = (v * dv).clamp(0., 1.);
        let v = if self.srgb {
            srgb_to_linear_channel(v)
        } else {
            v
        };
        hsv_to_rgb(hue + dh, (sat * ds).clamp(0., 1.), v * headroom)
    }
}

/// Sample a natural cubic spline once per profile instead of looking up
/// hundreds of TIFF control points for every pixel.
pub(super) fn tone_lut(points: &[(f32, f32)]) -> Vec<f32> {
    if points.len() < 2
        || points.first() != Some(&(0., 0.))
        || points.last() != Some(&(1., 1.))
        || points.windows(2).any(|p| p[1].0 <= p[0].0)
    {
        return Vec::new();
    }
    let n = points.len();
    let mut diagonal = vec![0_f64; n];
    let mut second = vec![0_f64; n];
    for i in 1..n - 1 {
        let [(x0, y0), (x1, y1), (x2, y2)] =
            [i - 1, i, i + 1].map(|j| (points[j].0 as f64, points[j].1 as f64));
        let (a, b) = (x1 - x0, x2 - x1);
        let pivot = 2. * (a + b) - a * diagonal[i - 1];
        diagonal[i] = b / pivot;
        second[i] = (6. * ((y2 - y1) / b - (y1 - y0) / a) - a * second[i - 1]) / pivot;
    }
    for i in (1..n - 1).rev() {
        second[i] -= diagonal[i] * second[i + 1];
    }
    const STEPS: usize = 4096;
    let mut i = 0;
    (0..=STEPS)
        .map(|step| {
            let x = step as f64 / STEPS as f64;
            while i + 2 < n && x > points[i + 1].0 as f64 {
                i += 1;
            }
            let width = points[i + 1].0 as f64 - points[i].0 as f64;
            let b = (x - points[i].0 as f64) / width;
            let a = 1. - b;
            let linear = a * points[i].1 as f64 + b * points[i + 1].1 as f64;
            let curve = (a * (a * a - 1.) * second[i] + b * (b * b - 1.) * second[i + 1])
                * width.powi(2)
                / 6.;
            (linear + curve).clamp(0., 1.) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests;
