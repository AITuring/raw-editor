use super::*;
use crate::dcp_profile::{
    TAG_BASELINE_EXPOSURE_OFFSET, TAG_HUE_SAT_MAP_DATA_2, TAG_LOOK_TABLE_DATA, TAG_LOOK_TABLE_DIMS,
    TAG_LOOK_TABLE_ENCODING, build_synthetic_dcp_bytes, parse_dcp_bytes,
};

fn fixture() -> DcpProfile {
    parse_dcp_bytes(&build_synthetic_dcp_bytes()).unwrap()
}

fn close(actual: Rgb, expected: Rgb) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() < 2e-5, "{actual:?} vs {expected:?}");
    }
}

fn field(bytes: &mut [u8], tag: u16) -> &mut [u8] {
    bytes[10..]
        .chunks_exact_mut(12)
        .find(|row| row[..2] == tag.to_le_bytes())
        .unwrap()
}

#[test]
fn v15_parses_both_endian_encodings_and_exposure_offset() {
    let mut bytes = build_synthetic_dcp_bytes();
    let summary = parse_dcp_bytes(&bytes).unwrap().summary();
    assert!(summary.has_look_table && summary.has_hue_sat_map && summary.has_tone_curve);

    // Swap one optional entry for a -1 EV SRATIONAL.
    let offset = bytes.len() as u32;
    let row = field(&mut bytes, TAG_HUE_SAT_MAP_DATA_2);
    row[..2].copy_from_slice(&TAG_BASELINE_EXPOSURE_OFFSET.to_le_bytes());
    row[2..4].copy_from_slice(&10_u16.to_le_bytes());
    row[4..8].copy_from_slice(&1_u32.to_le_bytes());
    row[8..].copy_from_slice(&offset.to_le_bytes());
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    let little = parse_dcp_bytes(&bytes).unwrap();
    assert_eq!(little.summary().baseline_exposure_offset, -1.);
    // Exposure must precede the tone curve. x=1 * 0.5 maps to y=0.6.
    close(little.apply_style_v15([1.; 3]), [0.6; 3]);

    let count = u16::from_le_bytes(bytes[8..10].try_into().unwrap()) as usize;
    bytes[..2].copy_from_slice(b"MM");
    bytes[2..4].reverse();
    bytes[4..8].reverse();
    bytes[8..10].reverse();
    for i in 0..count {
        let row = 10 + 12 * i;
        let typ = u16::from_le_bytes(bytes[row + 2..row + 4].try_into().unwrap());
        let n = u32::from_le_bytes(bytes[row + 4..row + 8].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(bytes[row + 8..row + 12].try_into().unwrap()) as usize;
        bytes[row..row + 2].reverse();
        bytes[row + 2..row + 4].reverse();
        bytes[row + 4..row + 8].reverse();
        if typ == 3 {
            bytes[row + 8..row + 10].reverse();
        } else {
            bytes[row + 8..row + 12].reverse();
        }
        if matches!(typ, 4 | 10 | 11) && (n > 1 || typ == 10) {
            let words = if typ == 10 { n * 2 } else { n };
            for word in bytes[offset..offset + 4 * words].chunks_exact_mut(4) {
                word.reverse();
            }
        }
    }
    let big = parse_dcp_bytes(&bytes).unwrap();
    assert_eq!(big.look_table_encoding, 1);
    assert_eq!(big.look_table_data, little.look_table_data);
    assert_eq!(big.color_matrix_1, little.color_matrix_1);
    assert_eq!(big.illuminant_1_kelvin, Some(2856.));
    close(
        big.apply_style_v15([0.8, 0.2, 0.3]),
        little.apply_style_v15([0.8, 0.2, 0.3]),
    );
}

#[test]
fn v15_calibration_preserves_neutral_with_or_without_forward_matrix() {
    let mut profile = fixture();
    let white = [2., 1., 1.4];
    let transform = profile.prepare_v15(white, 5200.).unwrap();
    for level in [0., 0.18, 0.5, 1., 1.7] {
        close(transform.calibrate([level; 3]), [level; 3]);
    }
    assert!(profile.prepare_v15([1., 0., 1.], 5200.).is_none());
    assert!(profile.prepare_v15([1., f32::NAN, 1.], 5200.).is_none());
    // Forward matrix maps the already balanced samples to D50. Reapplying
    // the gains would produce a different result for these two illuminants.
    profile.forward_matrix_1 = Some([
        0.7976749, 0.1351917, 0.0313534, 0.2880402, 0.7118741, 0.0000857, 0., 0., 0.82521,
    ]);
    profile.hue_sat_map_dims = None;
    for wb in [white, [1., 1., 3.]] {
        let t = profile.prepare_v15(wb, 5200.).unwrap();
        close(t.calibrate([0.18; 3]), [0.18; 3]);
        close(
            t.calibrate([0.2, 0.1, 0.3]),
            convert(&ROMM_TO_SRGB, [0.2, 0.1, 0.3]),
        );
    }
    profile.forward_matrix_1 = Some([0.; 9]);
    close(
        profile
            .prepare_v15(white, 5200.)
            .unwrap()
            .calibrate([0.5; 3]),
        [0.5; 3],
    );
    profile.color_matrix_1 = Some([0.; 9]);
    profile.color_matrix_2 = None;
    assert!(profile.prepare_v15(white, 5200.).is_none());
}

#[test]
fn v15_dcp_white_estimate_uses_interpolated_camera_neutral() {
    let mut p = fixture();
    // D50 chromaticity is only recovered with the mixed matrix, not with
    // either endpoint. Choose a camera neutral that maps back to D50.
    p.color_matrix_2 = Some([1.3, 0., 0., 0., 1.25, 0., 0., 0., 0.9]);
    let cm = p
        .interpolate_matrix(p.color_matrix_1, p.color_matrix_2, 5003.)
        .unwrap();
    let neutral = cm * D50;
    let wb = [neutral.y / neutral.x, 1., neutral.y / neutral.z];
    let k = p.shot_temperature(wb, 2856.);
    assert!((k - 5003.).abs() < 15., "CCT={k}");
    assert_eq!(p.shot_temperature(wb, 6504.), k);
    // At the reciprocal-temperature midpoint both synthetic map deltas cancel.
    let mid = 2. / (1. / 2856. + 1. / 6504.);
    let rgb = [0.45, 0.25, 0.15];
    close(p.hue_sat_table(mid).unwrap().apply(rgb), rgb);
    let cool = p.hue_sat_table(6504.).unwrap().apply(rgb);
    assert!((cool[1] - rgb[1]).abs() > 0.01);
    std::mem::swap(&mut p.hue_sat_map_data_1, &mut p.hue_sat_map_data_2);
    std::mem::swap(&mut p.illuminant_1_kelvin, &mut p.illuminant_2_kelvin);
    close(p.hue_sat_table(6504.).unwrap().apply(rgb), cool);
    p.hue_sat_map_data_2 = None;
    close(p.hue_sat_table(2856.).unwrap().apply(rgb), cool);
}

#[test]
fn v15_look_table_operates_on_romm_independently_of_hue_sat() {
    let mut p = fixture();
    let wb = [2., 1., 1.5];
    let in_camera = [0.3, 0.2, 0.1];
    let base = p.prepare_v15(wb, 5000.).unwrap().calibrate(in_camera);
    assert!(p.has_style_v15());
    // V15 uses a natural cubic spline. The old piecewise-linear curve
    // still yields 0.3 at 0.25 for pre-V15 recipes.
    close(p.apply_style_v15([0.25; 3]), [0.31875; 3]);
    assert!((p.evaluate_tone_curve(0.25) - 0.3).abs() < 1e-6);
    close(p.apply_style_v15([1.8; 3]), [1.8; 3]);
    p.tone_lut.clear();
    p.look_table_encoding = 0;
    p.look_table_data = Some(vec![[120., 1., 1.]; 4]);
    // 120° hue shift cycles channels in ROMM, not sRGB.
    let [r, g, b] = convert(&SRGB_TO_ROMM, [0.55, 0.2, 0.05]);
    close(
        p.apply_style_v15([0.55, 0.2, 0.05]),
        convert(&ROMM_TO_SRGB, [b, r, g]),
    );
    p.look_table_data = None;
    assert!(!p.has_style_v15());
    assert_eq!(p.apply_style_v15(base), base);
    assert_eq!(p.prepare_v15(wb, 5000.).unwrap().calibrate(in_camera), base);
}

#[test]
fn v15_table_wraps_hue_and_encodes_only_the_value_axis() {
    // Hue 270°, saturation 1, value 0.5. Last hue sample wraps to the
    // first. The two value planes attenuate the saturated sample by 1
    // and 0.5, with a different hue adjustment at both hue samples.
    let mut data = [[0., 1., 1.]; 8];
    data[3][0] = 60.;
    data[5][2] = 0.5;
    data[7] = [60., 1., 0.5];
    let rgb = [0.25, 0., 0.5];
    for encoding in [0, 1] {
        let table = Table::borrow(Some([2, 2, 2]), Some(&data), encoding).unwrap();
        let v = if encoding == 0 {
            0.375
        } else {
            srgb_to_linear_channel(0.735_357 * (1. - 0.735_357 * 0.5))
        };
        close(table.apply(rgb), [v, 0., v]);
        close(table.apply([0.18; 3]), [0.18; 3]);
        close(table.apply([-0.12, 0.05, 0.2]), [-0.12, 0.05, 0.2]);
    }
    let single = Table::borrow(Some([2, 2, 1]), Some(&data[..4]), 1).unwrap();
    assert!(!single.srgb);
    close(single.apply([0.6, 0., 1.2]), [1.2, 0., 1.2]);
}

#[test]
fn v15_invalid_tables_do_not_disable_valid_components() {
    for (tag, offset, value) in [
        (TAG_LOOK_TABLE_ENCODING, 8, 2),
        (TAG_LOOK_TABLE_DATA, 8, u32::MAX),
        (TAG_LOOK_TABLE_DATA, 4, u32::MAX),
        (TAG_LOOK_TABLE_DATA, 4, 3),
        (TAG_LOOK_TABLE_DIMS, 8, u32::MAX),
    ] {
        let mut bytes = build_synthetic_dcp_bytes();
        field(&mut bytes, tag)[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        let p = parse_dcp_bytes(&bytes).unwrap();
        assert!(!p.summary().has_look_table);
        assert!(p.summary().has_hue_sat_map);
        close(p.apply_style_v15([0.5; 3]), [0.6; 3]);
    }
    let mut bytes = build_synthetic_dcp_bytes();
    let row = field(&mut bytes, TAG_LOOK_TABLE_DATA);
    let idx = u32::from_le_bytes(row[8..].try_into().unwrap()) as usize;
    bytes[idx..idx + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(!parse_dcp_bytes(&bytes).unwrap().summary().has_look_table);
    field(&mut bytes, TAG_LOOK_TABLE_DATA)[..2].copy_from_slice(&TAG_LOOK_TABLE_DIMS.to_le_bytes());
    assert!(parse_dcp_bytes(&bytes).is_err());
}

fn build_synthetic_dng_ifd(little_endian: bool, sig: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    let push16 = |b: &mut Vec<u8>, v: u16| {
        b.extend_from_slice(&if little_endian {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        });
    };
    let push32 = |b: &mut Vec<u8>, v: u32| {
        b.extend_from_slice(&if little_endian {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        });
    };
    let push_i32 = |b: &mut Vec<u8>, v: i32| {
        b.extend_from_slice(&if little_endian {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        });
    };
    let mat_bytes = |vals: [i32; 9]| -> Vec<u8> {
        let mut out = Vec::with_capacity(72);
        for v in vals {
            push_i32(&mut out, v);
            push_i32(&mut out, 10000);
        }
        out
    };
    let mut ab_bytes = Vec::with_capacity(24);
    for (num, den) in [(12000_u32, 10000_u32), (10000, 10000), (8500, 10000)] {
        push32(&mut ab_bytes, num);
        push32(&mut ab_bytes, den);
    }

    buf.extend_from_slice(if little_endian { b"II" } else { b"MM" });
    push16(&mut buf, 42);
    push32(&mut buf, 8);

    let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
        (
            crate::dcp_profile::TAG_CAMERA_CALIBRATION_1,
            10,
            9,
            mat_bytes([10400, 200, 0, -100, 10000, 100, 0, -150, 9600]),
        ),
        (
            crate::dcp_profile::TAG_CAMERA_CALIBRATION_2,
            10,
            9,
            mat_bytes([9800, -150, 50, 100, 10000, -100, 0, 200, 10500]),
        ),
        (crate::dcp_profile::TAG_ANALOG_BALANCE, 5, 3, ab_bytes),
        (
            crate::dcp_profile::TAG_CAMERA_CALIBRATION_SIGNATURE,
            2,
            sig.len() as u32,
            sig.to_vec(),
        ),
    ];

    push16(&mut buf, entries.len() as u16);
    let mut data_offset = 8 + 2 + entries.len() * 12 + 4;
    let mut payload = Vec::new();
    for (tag, ftype, count, data) in &entries {
        push16(&mut buf, *tag);
        push16(&mut buf, *ftype);
        push32(&mut buf, *count);
        if data.len() <= 4 {
            let mut inline = [0_u8; 4];
            inline[..data.len()].copy_from_slice(data);
            buf.extend_from_slice(&inline);
        } else {
            push32(&mut buf, data_offset as u32);
            data_offset += data.len();
            payload.extend_from_slice(data);
        }
    }
    push32(&mut buf, 0);
    buf.extend_from_slice(&payload);
    buf
}

#[test]
fn v15_dng_calibration_context_parses_both_endians_and_obeys_signature_rule() {
    for le in [true, false] {
        let dng = build_synthetic_dng_ifd(le, b"com.vendor.body1\0");
        let ctx = crate::dcp_profile::read_dng_calibration_context(&dng);
        assert_eq!(ctx.camera_calibration_signature, "com.vendor.body1");
        let ab = ctx.analog_balance.unwrap();
        close(ab, [1.2, 1.0, 0.85]);
        assert!((ctx.camera_calibration_1.unwrap()[0] - 1.04).abs() < 1e-5);
        assert!((ctx.camera_calibration_2.unwrap()[8] - 1.05).abs() < 1e-5);
    }
    assert_eq!(
        crate::dcp_profile::read_dng_calibration_context(b"NOT_TIFF"),
        CameraCalibrationContext::default()
    );

    let mut profile = fixture();
    profile.hue_sat_map_dims = None;
    profile.forward_matrix_1 = Some([
        0.7976749, 0.1351917, 0.0313534, 0.2880402, 0.7118741, 0.0000857, 0., 0., 0.82521,
    ]);
    let dng = build_synthetic_dng_ifd(true, b"com.vendor.body1\0");
    let ctx = crate::dcp_profile::read_dng_calibration_context(&dng);
    let wb = [2.0, 1.0, 1.4];
    let sample = [0.35, 0.20, 0.12];

    // Signature mismatch must ignore DNG CameraCalibration1/2 (per DNG Spec ch. 6).
    profile.profile_calibration_signature = "com.other.sig".to_string();
    let (mismatched, _) = profile
        .prepare_v15_calibrated(wb, 5200., &ctx, WhiteBalanceShift::default())
        .unwrap();
    let out_base = profile.prepare_v15(wb, 5200.).unwrap().calibrate(sample);
    close(mismatched.calibrate(sample), out_base);

    // Signature match applies per-body CameraCalibration1/2 + AnalogBalance while preserving neutrals.
    profile.profile_calibration_signature = "com.vendor.body1".to_string();
    let (matched, _) = profile
        .prepare_v15_calibrated(wb, 5200., &ctx, WhiteBalanceShift::default())
        .unwrap();
    for level in [0., 0.18, 0.5, 1.0] {
        close(matched.calibrate([level; 3]), [level; 3]);
    }
    let out_matched = matched.calibrate(sample);
    assert!(
        (out_matched[0] - out_base[0]).abs() > 1e-3 || (out_matched[2] - out_base[2]).abs() > 1e-3,
        "matched={out_matched:?} vs base={out_base:?}"
    );
}

#[test]
fn v15_analog_balance_affects_color_matrix_and_illuminant_while_preserving_neutral() {
    let mut profile = fixture();
    profile.hue_sat_map_dims = None;
    profile.color_matrix_2 = Some([1.3, 0., 0., 0., 1.25, 0., 0., 0., 0.9]);
    let wb = [1.8, 1.0, 1.5];
    let base = profile.prepare_v15(wb, 5000.).unwrap();

    let ctx = CameraCalibrationContext {
        analog_balance: Some([1.25, 1.0, 0.8]),
        ..Default::default()
    };
    let (with_ab, resolved_wb) = profile
        .prepare_v15_calibrated(wb, 5000., &ctx, WhiteBalanceShift::default())
        .unwrap();
    assert_eq!(resolved_wb, wb);
    for level in [0., 0.18, 1.0] {
        close(with_ab.calibrate([level; 3]), [level; 3]);
    }
    let sample = [0.4, 0.25, 0.15];
    let a = with_ab.calibrate(sample);
    let b = base.calibrate(sample);
    assert!(
        (a[0] - b[0]).abs() > 1e-3 || (a[2] - b[2]).abs() > 1e-3,
        "with_ab={a:?} vs base={b:?}"
    );

    // Invalid AnalogBalance safely falls back to identity.
    let bad = CameraCalibrationContext {
        analog_balance: Some([0.0, 1.0, f32::NAN]),
        ..Default::default()
    };
    let (fallback, _) = profile
        .prepare_v15_calibrated(wb, 5000., &bad, WhiteBalanceShift::default())
        .unwrap();
    close(fallback.calibrate(sample), b);
}

#[test]
fn v15_user_white_balance_unifies_with_dcp_illuminant_and_gains() {
    let mut profile = fixture();
    profile.hue_sat_map_dims = None;
    profile.color_matrix_2 = Some([1.3, 0., 0., 0., 1.25, 0., 0., 0., 0.9]);
    let cm_mid = profile
        .interpolate_matrix(profile.color_matrix_1, profile.color_matrix_2, 5003.)
        .unwrap();
    let neutral = cm_mid * D50;
    let as_shot_wb = [neutral.y / neutral.x, 1.0, neutral.y / neutral.z];
    let ctx = CameraCalibrationContext::default();

    // Neutral shift is bit-for-bit identical to as-shot prepare_v15.
    let (t_zero, wb_zero) = profile
        .prepare_v15_calibrated(as_shot_wb, 5000., &ctx, WhiteBalanceShift::default())
        .unwrap();
    assert_eq!(wb_zero, as_shot_wb);
    close(
        t_zero.calibrate([0.3, 0.2, 0.1]),
        profile
            .prepare_v15(as_shot_wb, 5000.)
            .unwrap()
            .calibrate([0.3, 0.2, 0.1]),
    );

    // Warming shifts red gain up, blue gain down, and moves solved CCT higher.
    let (_, wb_warm) = profile
        .prepare_v15_calibrated(as_shot_wb, 5000., &ctx, WhiteBalanceShift::new(1.0, 0.0))
        .unwrap();
    assert!(
        wb_warm[0] > as_shot_wb[0] && wb_warm[2] < as_shot_wb[2],
        "{wb_warm:?} vs {as_shot_wb:?}"
    );
    let k_shot = profile.shot_temperature(as_shot_wb, 5000.);
    let k_warm = profile.shot_temperature(wb_warm, 5000.);
    assert!(k_warm > k_shot + 200., "k_warm={k_warm} vs k_shot={k_shot}");

    // Cooling shifts red gain down, blue gain up, and moves solved CCT lower.
    let (_, wb_cool) = profile
        .prepare_v15_calibrated(as_shot_wb, 5000., &ctx, WhiteBalanceShift::new(-1.0, 0.0))
        .unwrap();
    assert!(
        wb_cool[0] < as_shot_wb[0] && wb_cool[2] > as_shot_wb[2],
        "{wb_cool:?} vs {as_shot_wb:?}"
    );
    let k_cool = profile.shot_temperature(wb_cool, 5000.);
    assert!(k_cool < k_shot - 200., "k_cool={k_cool} vs k_shot={k_shot}");

    // Positive tint shifts toward magenta (both R and B gains rise relative to G).
    let (_, wb_magenta) = profile
        .prepare_v15_calibrated(as_shot_wb, 5000., &ctx, WhiteBalanceShift::new(0.0, 0.4))
        .unwrap();
    assert!(
        wb_magenta[0] > as_shot_wb[0] && wb_magenta[2] > as_shot_wb[2],
        "{wb_magenta:?} vs {as_shot_wb:?}"
    );
}
