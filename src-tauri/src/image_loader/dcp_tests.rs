//! Exercise the production loader, including the hand-off between sensor
//! recovery, RGB enhancement and the optional creative part of a profile.
use super::*;
use crate::app_settings::AppSettings;
use serde_json::json;

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v15_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(15);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v16_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(16);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v17_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(17);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v18_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(18);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v19_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(19);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v20_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(20);
}

fn check_profile_stages(version: u32) {
    let root = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_FOUR_CAMERA_DIR").unwrap());
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../tests/acceptance/four-camera-raw.json"
    ))
    .unwrap();
    let sample = manifest["samples"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "Nikon_Z6-DSC_4124")
        .unwrap();
    let file = root.join(sample["relativePath"].as_str().unwrap());
    let bytes = fs::read(&file).unwrap();
    let profile_bytes = crate::dcp_profile::build_synthetic_dcp_bytes();
    let profile = crate::dcp_profile::parse_dcp_bytes(&profile_bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dual.dcp");
    fs::write(&path, profile_bytes).unwrap();
    let settings = AppSettings::default();
    let raw = |version| {
        crate::raw_processing::develop_for_render(
            &bytes,
            false,
            2.5,
            settings.linear_raw_mode.clone(),
            Some(&profile),
            None,
            version,
        )
        .unwrap()
    };
    assert_eq!(raw(14).1, None, "legacy DCP must retain its old decode");
    let sensor_version =
        crate::image_processing::sensor_version(&json!({"processVersion":version}));
    let (mut sensor, output) = raw(sensor_version);
    let output = output.unwrap();
    assert_eq!(output.iso, 5000);
    assert_eq!(output.enhancement_version, sensor_version);
    let rgb = sensor.as_mut_rgb32f().unwrap();
    let sample_pixels =
        |rgb: &image::Rgb32FImage| rgb.pixels().step_by(509).map(|p| p.0).collect::<Vec<_>>();
    let before = sample_pixels(rgb);
    crate::image_processing::enhance_sensor_rgb(rgb, 0.5, 0.35, output.iso, sensor_version);
    let calibrated = sample_pixels(rgb);
    assert_ne!(before, calibrated);
    drop(sensor);
    let render = |style: &str, fast: bool| {
        let edits = json!({"processVersion":version, "dcpProfilePath":path, "dcpStyle":style});
        let image = load_base_image_from_bytes_with_exif_persistence(
            &bytes,
            file.to_str().unwrap(),
            fast,
            &settings,
            None,
            false,
            &RawDecode::from_edits(true, &edits),
        )
        .unwrap();
        sample_pixels(image.as_rgb32f().unwrap())
    };
    let styled = |rgb: &[[f32; 3]]| {
        rgb.iter()
            .map(|&p| profile.apply_style_v15(p))
            .collect::<Vec<_>>()
    };
    assert_eq!(render("calibration", false), calibrated);
    let look_only: Vec<_> = calibrated
        .iter()
        .map(|&p| profile.apply_look_only_v15(p))
        .collect();
    assert_eq!(render("look", false), look_only);
    let with_look = render("full", false);
    assert_ne!(with_look, calibrated);
    assert_eq!(with_look, styled(&calibrated));
    assert_eq!(render("full", true), styled(&render("calibration", true)));
}

#[test]
fn v21_missing_profile_preview_is_distinct_from_export() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.dcp");
    let settings = AppSettings {
        dcp_profile_path: Some(path.display().to_string()),
        ..Default::default()
    };
    for exists in [false, true] {
        if exists {
            fs::write(&path, b"not a profile").unwrap();
        }
        let requested = RawDecode::for_cache(true, &json!({"processVersion":21}), &settings);
        let (actual, warning) = requested.preview_decode(&settings);
        assert!(warning.unwrap().contains("test.dcp"));
        assert_ne!(actual.cache_key("raw"), requested.cache_key("raw"));
        assert!(source_decode::selected_dcp(&settings).is_err());
        let builtin = RawDecode::for_cache(
            true,
            &json!({"processVersion":21,"dcpProfilePath":""}),
            &settings,
        );
        assert_eq!(builtin.preview_decode(&settings), (builtin, None));
    }
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR"]
fn v21_dcp_shares_the_sensor_and_enhancement_stages() {
    check_profile_stages(21);
}
