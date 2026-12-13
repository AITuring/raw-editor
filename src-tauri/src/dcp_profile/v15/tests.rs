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
