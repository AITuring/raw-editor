use super::*;
use rawler::{
    cfa::CFA,
    imgop::{Dim2, Point},
};

#[test]
fn model_and_iso_control_sensor_variance() {
    let z6 = Noise::new("Nikon Corporation", "Nikon Z 6", 3200);
    let z7 = Noise::new("Nikon", "Z 7II", 3200);
    let sony = Noise::new("Sony", "ilce-7m4", 3200);
    let high_res = Noise::new("SONY", "ILCE-7RM5", 3200);
    assert!(z6.shot < sony.shot && sony.shot < z7.shot && z7.shot < high_res.shot);
    assert_eq!(Noise::new("Nikon", "Z6 II", 3200).shot, 0.00085 * 0.5);
    assert_eq!(Noise::new("Nikon", "Z6", 6400).shot, 2. * z6.shot);
    assert_eq!(Noise::new("Nikon", "Z6", 0).strength, 0.);
    assert_eq!(Noise::new("Nikon", "Z6", 800).strength, 0.);
    assert_eq!(
        Noise::new("Nikon", "Z6", 65535).shot,
        Noise::new("Nikon", "Z6", 12800).shot
    );
}

#[test]
fn phase_filter_preserves_clips_edges_and_odd_active_offsets() {
    let (w, h) = (40, 36);
    let active = Rect::new(Point::new(3, 1), Dim2::new(35, 33));
    for layout in ["GRBG", "GBRG", "RGGB", "BGGR"] {
        let cfa = CFA::new(layout);
        let pattern = std::array::from_fn(|i| cfa.color_at(i / 2, i % 2));
        let base: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let phase = (y % 2) * 2 + x % 2;
                [0.025, 0.05, 0.07, 0.09][phase] + if x >= 20 { 0.35 } else { 0. }
            })
            .collect();
        let mut a = base.clone();
        let noise = Noise::new("Sony", "ILCE-7RM5", 6400);
        prefilter(&mut a, w, active, pattern, noise);
        for (i, (actual, original)) in a.iter().zip(&base).enumerate() {
            if (18..22).contains(&(i % w)) {
                // The edge weight decays continuously. Limit leakage to
                // 0.01% of the step and disallow overshoot on either side.
                let direction = if i % w < 20 { 1. } else { -1. };
                let leakage = direction * (actual - original);
                assert!((0.0..=0.35 * 0.0001).contains(&leakage));
            } else {
                assert_eq!(actual, original);
            }
        }
        for y in 0..h {
            for x in 0..w {
                a[y * w + x] += 0.003 * ((x * 157 + y * 59 + x * y) % 11) as f32 / 10.;
            }
        }
        a[16 * w + 11] = 1.12;
        let original = a.clone();
        prefilter(&mut a, w, active, pattern, noise);
        assert_eq!(a[16 * w + 11], 1.12);
        for y in 0..h {
            for x in 0..w {
                if !(5..36).contains(&x) || !(3..32).contains(&y) {
                    assert_eq!(a[y * w + x], original[y * w + x]);
                }
            }
        }
        let mut other = original.clone();
        for y in 0..h {
            for x in 0..w {
                if x % 2 == 0 || y % 2 == 0 {
                    other[y * w + x] = 0.6;
                }
            }
        }
        prefilter(&mut other, w, active, pattern, noise);
        for y in (1..h).step_by(2) {
            for x in (1..w).step_by(2) {
                assert_eq!(other[y * w + x], a[y * w + x]);
            }
        }
        let flat_energy = |v: &[f32]| {
            (5..30)
                .flat_map(|y| (6..16).map(move |x| y * w + x))
                .filter(|i| *i != 16 * w + 11)
                .map(|i| (v[i] - base[i] - 0.0015).powi(2))
                .sum::<f32>()
        };
        assert!(flat_energy(&a) < flat_energy(&original));
    }
}

// Derive the exact camera anchors from independently scaled RAW data.
// Take only one green phase so a difference between green gains is not
// interpreted as read noise. Scene detail biases the estimate upwards.
#[test]
#[ignore = "requires the verified four-camera RAW fixtures"]
fn measure_green_noise() {
    use rawler::{
        decoders::RawDecodeParams,
        rawimage::{RawImageData, RawPhotometricInterpretation},
        rawsource::RawSource,
    };
    use std::collections::BTreeMap;
    let root = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_FOUR_CAMERA_DIR").unwrap());
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/acceptance/four-camera-raw.json"
    ))
    .unwrap();
    let mut models: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    for s in manifest["samples"].as_array().unwrap() {
        let iso = s["iso"].as_u64().unwrap() as u32;
        if iso < 800 {
            continue;
        }
        let file = std::fs::read(root.join(s["relativePath"].as_str().unwrap())).unwrap();
        let source = RawSource::new_from_slice(&file);
        let decoder = rawler::get_decoder(&source).unwrap();
        let mut raw = decoder
            .raw_image(&source, &RawDecodeParams::default(), false)
            .unwrap();
        assert_eq!(raw.model, s["model"].as_str().unwrap());
        let RawPhotometricInterpretation::Cfa(c) = &raw.photometric else {
            panic!("expected CFA")
        };
        let dx = if c.cfa.color_at(0, 0) == 1 { 0 } else { 1 };
        raw.apply_scaling().unwrap();
        let RawImageData::Float(a) = &raw.data else {
            panic!("expected scaled samples")
        };
        let w = raw.width;
        let mut bins: [Vec<f32>; 4] = Default::default();
        let mut means = [0.; 4];
        for y in (64..raw.height - 64).step_by(12) {
            for x in (64 + dx..w - 64).step_by(12) {
                let i = y * w + x;
                let (l, r, b, d) = (a[i], a[i + 2], a[i + 2 * w], a[i + 2 * w + 2]);
                let signal = (l + r + b + d) * 0.25;
                if (0.008..0.128).contains(&signal) {
                    let j = if signal < 0.016 {
                        0
                    } else if signal < 0.032 {
                        1
                    } else if signal < 0.064 {
                        2
                    } else {
                        3
                    };
                    bins[j].push(((l - r) - (b - d)).abs() * 0.5);
                    means[j] += signal;
                }
            }
        }
        let mut estimates = Vec::new();
        for (mut bin, sum) in bins.into_iter().zip(means) {
            let n = bin.len();
            if n < 180 {
                continue;
            }
            bin.sort_unstable_by(f32::total_cmp);
            let var = (bin[n / 2] / 0.67449).powi(2);
            estimates.push(var / (sum / n as f32) * 6400. / iso as f32);
        }
        estimates.sort_unstable_by(f32::total_cmp);
        let n = estimates.len();
        if n > 0 {
            models
                .entry(raw.model)
                .or_default()
                .push(0.5 * (estimates[n / 2] + estimates[(n - 1) / 2]));
        }
    }
    assert_eq!(models.len(), 4);
    for (model, mut values) in models {
        values.sort_unstable_by(f32::total_cmp);
        let x = (values.len() - 1) as f32 * 0.25;
        let lo = values[x.floor() as usize];
        let q = lo + x.fract() * (values[x.ceil() as usize] - lo);
        let make = if model.starts_with("NIKON") {
            "Nikon"
        } else {
            "Sony"
        };
        println!("{model} n={} slope={q:.8}", values.len());
        assert!((Noise::new(make, &model, 6400).shot - q).abs() < 0.000006);
    }
}
