//! Exercise the actual CLI and desktop export entry points with synthetic inputs.
use image::{ImageDecoder, Rgb, RgbImage, codecs::jpeg::JpegDecoder};
use raw_editor_lib::{OutputColorSpace, convert_rgb8_srgb_to_output_space};
use serde_json::{Value, json};
use std::{fs, io::BufReader, path::Path, process::Command};

#[test]
fn cli_jpeg_pixels_and_icc_match_the_requested_space() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("color.png");
    let output = temp.path().join("result.jpg");
    let color = [210, 92, 31];
    RgbImage::from_pixel(32, 32, Rgb(color))
        .save(&input)
        .unwrap();
    for space in [
        OutputColorSpace::Srgb,
        OutputColorSpace::DisplayP3,
        OutputColorSpace::Rec2020,
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_raw_editor_cli"))
            .arg("develop")
            .arg(&input)
            .arg(&output)
            .args(["--quality", "100", "--color-space", space.as_str()])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let mut decoder =
            JpegDecoder::new(BufReader::new(fs::File::open(&output).unwrap())).unwrap();
        assert_eq!(
            decoder.icc_profile().unwrap().as_deref(),
            Some(space.icc_profile().unwrap())
        );
        let mut expected = color;
        convert_rgb8_srgb_to_output_space(&mut expected, space).unwrap();
        let actual = image::open(&output)
            .unwrap()
            .into_rgb8()
            .get_pixel(16, 16)
            .0;
        assert!(
            actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
            "{space:?}: {actual:?} vs {expected:?}"
        );
        // A tagged wide-gamut JPEG reopened in the CLI should recover the
        // original sRGB color, rather than interpreting its components as sRGB.
        let round_trip = temp.path().join("reopened.jpg");
        let reopened = Command::new(env!("CARGO_BIN_EXE_raw_editor_cli"))
            .arg("develop")
            .arg(&output)
            .arg(&round_trip)
            .args(["--quality", "100"])
            .output()
            .unwrap();
        assert!(reopened.status.success(), "{reopened:?}");
        let sample = image::open(&round_trip)
            .unwrap()
            .into_rgb8()
            .get_pixel(16, 16)
            .0;
        assert!(
            sample.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 6),
            "{space:?} round trip: {sample:?} vs {color:?}"
        );
    }
}

#[test]
fn cli_batch_reports_partial_failure_and_keeps_good_output() {
    let temp = tempfile::tempdir().unwrap();
    let inputs = temp.path().join("inputs");
    let outputs = temp.path().join("outputs");
    fs::create_dir(&inputs).unwrap();
    RgbImage::from_pixel(32, 32, Rgb([20, 90, 180]))
        .save(inputs.join("good.png"))
        .unwrap();
    fs::write(inputs.join("broken.nef"), b"not a RAW file").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_raw_editor_cli"))
        .arg("batch")
        .arg(inputs)
        .arg(&outputs)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    let summary: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(summary["failedCount"], 1);
    assert_eq!(summary["succeededCount"], 1);
    assert!(outputs.join("good.jpg").exists());
    assert!(!outputs.join("broken.jpg").exists());
}

fn desktop_export(
    home: &Path,
    input: &Path,
    output: &Path,
    settings: Value,
) -> std::process::Output {
    let params = home.join("settings.json");
    fs::write(&params, settings.to_string()).unwrap();
    Command::new(env!("CARGO_BIN_EXE_raw-editor"))
        .env("HOME", home)
        .env("CFFIXED_USER_HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("XDG_CACHE_HOME", home)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", home)
        .arg("export")
        .arg(input)
        .arg("--output")
        .arg(output)
        .args(["--format", "tiff", "--adjustments"])
        .arg(params)
        .output()
        .unwrap()
}

#[test]
#[ignore = "requires a desktop GPU and Tauri event loop"]
fn profile_amount_and_range_masks_change_exported_pixels() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let input = home.join("patches.png");
    let colors = [[76, 174, 61], [78, 142, 188], [197, 143, 119], [65, 65, 65]];
    RgbImage::from_fn(512, 96, |x, _| Rgb(colors[(x / 128) as usize]))
        .save(&input)
        .unwrap();
    let render = |name: &str, settings: Value| {
        let output = home.join(format!("{name}.tiff"));
        let result = desktop_export(home, &input, &output, settings);
        assert!(result.status.success(), "{result:?}");
        let image = image::open(output).unwrap().into_rgb16();
        assert_eq!(image.dimensions(), (512, 96));
        [64, 192, 320, 448].map(|x| image.get_pixel(x, 48).0)
    };
    let original = render("original", json!({}));
    let mut last = 0;
    for amount in [0, 50, 100, 150, 200] {
        let patch = render(
            &format!("amount-{amount}"),
            json!({
                "cameraProfile":"neutral","cameraProfileAmount":amount
            }),
        );
        if amount == 0 {
            assert_eq!(patch, original);
        }
        assert!(
            patch[3][0] > last,
            "neutral strength {amount} failed to lift low gray"
        );
        last = patch[3][0];
    }
    for (index, hue, sat, lum, tolerance) in [
        (0, 112, 48, 46, 42),
        (1, 205, 45, 52, 35),
        (2, 18, 40, 62, 24),
    ] {
        let patch = render(
            &format!("range-{index}"),
            json!({"masks":[{
                "id":"container","name":"range","visible":true,"invert":false,
                "adjustments":{"exposure":1.5},"subMasks":[{
                    "id":"preset","type":"color","visible":true,"mode":"additive",
                    "parameters":{"targetX":-10000,"targetY":-10000,"targetHue":hue,
                        "targetSat":sat,"targetLum":lum,"tolerance":tolerance,"feather":40}
                }]
            }]}),
        );
        for i in 0..4 {
            if i == index {
                assert!(patch[i][0] > original[i][0]);
            } else {
                assert_eq!(patch[i], original[i], "range {index} affected patch {i}");
            }
        }
    }
}

#[test]
#[ignore = "requires a desktop GPU and Tauri event loop"]
fn mixed_batch_reports_failed_raw_without_exporting_its_jpeg() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let inputs = home.join("inputs");
    let outputs = home.join("outputs");
    fs::create_dir(&inputs).unwrap();
    let pixels = RgbImage::from_pixel(32, 32, Rgb([20, 90, 180]));
    pixels.save(inputs.join("good.png")).unwrap();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&pixels)
        .unwrap();
    let mut bytes = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
    for (tag, value) in [(513u16, 38u32), (514, jpeg.len() as u32)] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend([4, 0, 1, 0, 0, 0]);
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend(jpeg);
    fs::write(inputs.join("broken.nef"), &bytes).unwrap();
    let result = desktop_export(home, &inputs, &outputs, json!({}));
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    let files: Vec<_> = walkdir::WalkDir::new(outputs)
        .into_iter()
        .map(Result::unwrap)
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "tiff"))
        .collect();
    assert_eq!(files.len(), 1, "{result:?}");
    assert!(files[0].file_name().to_string_lossy().starts_with("good"));
    assert_eq!(fs::read(inputs.join("broken.nef")).unwrap(), bytes);
}
