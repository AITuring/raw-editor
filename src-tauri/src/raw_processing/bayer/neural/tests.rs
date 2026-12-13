use super::*;
use rawler::imgop::{Dim2, Point};

const RGGB: [usize; 4] = [0, 1, 1, 2];

fn frame(x: usize, y: usize, w: usize, h: usize) -> Rect {
    Rect::new(Point::new(x, y), Dim2::new(w, h))
}

fn network(pattern: [usize; 4]) -> Filter<'static> {
    Filter {
        weights: model(17).unwrap(),
        noise: Noise::new("Nikon", "Z 6", 6400),
        strength: 1.,
        pattern,
        backend: Backend::Cpu,
        adaptive: false,
    }
}

#[test]
fn v17_model_matches_independent_numpy_predictions_and_rejects_corruption() {
    let asset = include_str!("v17.json");
    let mut data: serde_json::Value = serde_json::from_str(asset).unwrap();
    data["weights"][119] = serde_json::json!(1.5);
    assert!(parse_weights::<N>(&data.to_string()).is_none());
    assert!(parse_weights::<N>(&asset[..100]).is_none());
    let net = network(RGGB);
    // Golden outputs from scripts/train-bayer-denoise.py, including the
    // physical noise scale. Detect transposed weights and wrong CFA order.
    for (n, golden) in [(1, 0.0020245233), (2, 0.004476563), (3, -0.003781296)] {
        let input: Vec<_> = (0..81)
            .map(|j| 0.022 + ((j * 7 * n + j * j + 13 * n) % 23) as f32 * 0.0005)
            .collect();
        let prediction = predict(&input, 40, 9, net.weights, net.noise);
        assert!(
            (prediction - golden).abs() < 1e-7,
            "{prediction} vs {golden}"
        );
    }
}

#[test]
fn v17_active_phase_borders_and_strip_overlap() {
    verify_strips(17);
}

#[test]
fn v20_active_phase_borders_and_strip_overlap() {
    verify_strips(20);
}

fn verify_strips(version: u32) {
    let stride = 61;
    let active = frame(3, 5, 51, 67);
    let source: Vec<_> = (0..stride * 73)
        .map(|j| {
            let (x, y) = (j % stride, j / stride);
            let phase = (x % 2) + 2 * (y % 2);
            [0.014, 0.032, 0.027, 0.051][phase] + ((j * 537 + j * j) % 131) as f32 * 0.00008
        })
        .collect();
    for pattern in [RGGB, [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
        let mut net = network(pattern);
        net.weights = model(version).unwrap();
        net.adaptive = version >= 18;
        let mut whole = source.clone();
        whole[12 * stride + 19] = 1.37;
        let original = whole.clone();
        net.apply(&mut whole, stride, active, 63);
        assert_eq!(whole[12 * stride + 19], 1.37);
        for band in [1, 3, 8, 13, 32, 62] {
            let mut split = original.clone();
            net.apply(&mut split, stride, active, band);
            assert!(split == whole, "seam at strip height {band}");
        }
        let mut alternate = original.clone();
        for (i, v) in alternate.iter_mut().enumerate() {
            if i % stride % 2 == 0 || i / stride % 2 == 0 {
                *v = 0.16;
            }
        }
        net.apply(&mut alternate, stride, active, 11);
        for (i, v) in whole.iter().enumerate() {
            let (x, y) = (i % stride, i / stride);
            if x % 2 == 1 && y % 2 == 1 {
                assert_eq!(*v, alternate[i]);
            }
            if !(5..52).contains(&x) || !(7..70).contains(&y) {
                assert_eq!(*v, original[i]);
            }
        }
    }
}

#[test]
fn v20_multiscale_golden_cfa_context_and_hash() {
    let asset = include_str!("v20.json");
    let mut data: serde_json::Value = serde_json::from_str(asset).unwrap();
    data["weights"][421] = serde_json::json!(0.5);
    assert!(parse_weights::<WIDE>(&data.to_string()).is_none());
    assert!(parse_weights::<N>(asset).is_none());
    assert!(parse_weights::<WIDE>(include_str!("v17.json")).is_none());
    let weights = model(20).unwrap();
    assert_eq!(weights.len(), WIDE);
    assert_eq!(model(19).unwrap().len(), N);
    let noise = Noise::new("Nikon", "Z 6", 6400);
    // Independent NumPy implementation of the 9x9 same-phase feature order.
    for (n, golden) in [(1, -0.00582150), (2, 0.00011517), (3, -0.00367293)] {
        let mut input: Vec<_> = (0..289)
            .map(|j| 0.022 + ((j * 7 * n + j * j + 13 * n) % 23) as f32 * 0.0005)
            .collect();
        let value = predict(&input, 144, 17, weights, noise);
        assert!((value - golden).abs() < 1e-7, "{value} vs {golden}");
        input[0] += 0.015;
        assert_ne!(value, predict(&input, 144, 17, weights, noise));
    }
}

#[test]
fn v20_flat_phases_are_exact_and_low_iso_is_untouched() {
    let mut net = network(RGGB);
    net.weights = model(20).unwrap();
    net.adaptive = true;
    let mut v: Vec<_> = (0..33 * 37)
        .map(|j| [0.007, 0.013, 0.027, 0.055][j % 2 + 2 * (j / 33 % 2)])
        .collect();
    let original = v.clone();
    net.apply(&mut v, 33, frame(0, 0, 33, 37), 1);
    assert_eq!(v, original);
    v[14 * 33 + 14] += 0.004;
    let original = v.clone();
    assert!(prefilter(&mut v, 33, frame(0, 0, 33, 37), RGGB, net.noise, 1600, 20).is_none());
    assert_eq!(v, original);
}

#[test]
fn v20_small_frames_use_the_matching_legacy_postfilter() {
    let noise = Noise::new("Nikon", "Z 6", 6400);
    for (w, h) in [(15, 24), (19, 16), (16, 16)] {
        let mut data = (0..w * h)
            .map(|i| 0.02 + (i % 7) as f32 * 0.001)
            .collect::<Vec<_>>();
        let mut baseline = data.clone();
        let active = frame(0, 0, w, h);
        let actual = prefilter(&mut data, w, active, RGGB, noise, 6400, 20);
        assert_eq!(actual, Some(19));
        assert_eq!(
            crate::raw_processing::SensorOutput::new(6400, 20, actual).enhancement_version,
            19
        );
        assert_eq!(
            prefilter(&mut baseline, w, active, RGGB, noise, 6400, 19),
            Some(19)
        );
        assert_eq!(data, baseline);
    }
}

#[test]
fn v17_skip_preserves_input_and_flat_colors() {
    let mut input: Vec<_> = (0..64 * 64)
        .map(|i| ((i % 64) % 2 + 2 * ((i / 64) % 2)) as f32 * 0.13)
        .collect();
    let initial = input.clone();
    let mut net = network(RGGB);
    for (iso, w, h) in [(0, 64, 64), (1600, 64, 64), (6400, 8, 64), (6400, 64, 7)] {
        assert!(prefilter(&mut input, 64, frame(0, 0, w, h), RGGB, net.noise, iso, 17).is_none());
        assert_eq!(input, initial);
    }
    net.apply(&mut input, 64, frame(0, 0, 64, 64), 11);
    assert_eq!(input, initial);
}

#[test]
fn v17_reduces_shadow_noise_while_preserving_slanted_lines() {
    // These 2D surfaces and random numbers are independent of training.
    let w = 160;
    let mut seed = 593_u32;
    let mut sample = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / 4294967296.
    };
    for (camera, iso) in [
        ("Z 6", 3200),
        ("Z 7II", 6400),
        ("ILCE-7M4", 2500),
        ("ILCE-7RM5", 12800),
    ] {
        let noise = Noise::new(
            if camera.starts_with('Z') {
                "Nikon"
            } else {
                "Sony"
            },
            camera,
            iso,
        );
        let mut f = network(RGGB);
        f.noise = noise;
        f.strength = (iso as f32 / 1600.).log2().min(1.);
        let truth: Vec<f32> = (0..w * w)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let signal = if y < 80. {
                    0.018
                } else {
                    let d = (x + 0.31 * y).rem_euclid(13.) - 6.;
                    0.018 + 0.039 * (-0.45 * d * d).exp()
                };
                signal * [0.75, 1., 1., 0.49][2 * ((i / w) % 2) + (i % w) % 2]
            })
            .collect();
        let observed: Vec<_> = truth
            .iter()
            .map(|&v| {
                let normal = (0..12).map(|_| sample()).sum::<f32>() - 6.;
                (v + normal * (noise.read + noise.shot * v).sqrt()).max(0.)
            })
            .collect();
        let mut old = observed.clone();
        let mut new = observed;
        super::super::denoise::prefilter(&mut old, w, frame(0, 0, w, w), RGGB, noise);
        f.apply(&mut new, w, frame(0, 0, w, w), 21);
        let score = |image: &[f32]| {
            let mut sums = [0f64; 4];
            for y in 5..w - 5 {
                for x in 5..w - 5 {
                    let i = y * w + x;
                    let error = (image[i] - truth[i]) as f64;
                    if y < 74 {
                        sums[0] += error * error;
                        sums[1] += error;
                    } else if y > 85 {
                        let ac = (truth[i] - truth[i + 2]) as f64;
                        sums[2] += (image[i] - image[i + 2]) as f64 * ac;
                        sums[3] += ac * ac;
                    }
                }
            }
            let n = (69 * (w - 10)) as f64;
            [(sums[0] / n).sqrt(), sums[1] / n, sums[2] / sums[3]]
        };
        let a = score(&old);
        let b = score(&new);
        println!("V17 shadow {camera} ISO {iso} [RMSE, bias, line response] {a:?} -> {b:?}");
        assert!(b[0] < a[0] * 0.96);
        assert!((b[1] - a[1]).abs() < 0.00025);
        assert!(b[2] > a[2] * 0.95);
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires Metal"]
fn v17_metal_matches_cpu_across_bands() {
    compare_backends(17);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires Metal"]
fn v18_metal_matches_cpu_across_bands() {
    compare_backends(18);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires Metal"]
fn v20_metal_matches_cpu_across_bands() {
    compare_backends(20);
}

#[cfg(target_os = "macos")]
fn compare_backends(version: u32) {
    let w = 373;
    let active = frame(1, 3, w - 2, 265);
    let mut gpu = network(RGGB);
    gpu.weights = model(version).unwrap();
    let mut seed = 18027;
    let source: Vec<_> = (0..w * 271)
        .map(|i| {
            if version == 17 {
                return ((i * 73 + i % 37) % 501) as f32 * 0.00015;
            }
            let m = 0.012 * (1 << ((i % w) / 80)) as f32;
            (m + normal(&mut seed) * (gpu.noise.read + 0.8 * gpu.noise.shot * m).sqrt()).max(0.)
        })
        .collect();
    if version >= 18 {
        gpu.adaptive = true;
        let measured = gpu.noise.measured(&source, w, active, RGGB);
        assert!(measured.shot < gpu.noise.shot);
        gpu.noise = measured;
    }
    let mut cpu = Filter { ..gpu };
    gpu.backend = Backend::Metal;
    let mut a = source.clone();
    let mut b = source.clone();
    gpu.apply(&mut a, w, active, 64);
    cpu.apply(&mut b, w, active, 117);
    assert_eq!(gpu.backend, Backend::Metal);
    let error = a
        .iter()
        .zip(b.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!("V{version} Metal/CPU max abs {error}");
    assert!(error < 1e-6);
    assert_ne!(a, source);
    let mut invalid = [7.; 10];
    assert!(metal::infer(&[0.; 90], 10, 1, &[], 0.001, 0.000002, &mut invalid).is_err());
    assert_eq!(invalid, [7.; 10]);
}

// Follow the learned filter through directional interpolation and the
// production RGB enhancer. Separate projected signal from residual noise:
// raising local contrast alone must not be sufficient to pass this test.
#[test]
fn v17_combined_shadow_detail_and_flat_noise() {
    let w = 160usize;
    let gains = [1.84, 1., 1.53];
    let mut seed = 28319_u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216. - 0.5
    };
    for iso in [2500, 6400] {
        let mut net = network(RGGB);
        net.noise = Noise::new("Nikon", "Z 6", iso);
        net.strength = (iso as f32 / 1600.).log2().min(1.);
        let mut totals = [[0_f64; 4]; 2];
        for (dx, dy) in [(1., 0.), (0.8, 0.6), (0., 1.), (-0.6, 0.8)] {
            for period in [6., 11., 19.] {
                let signal: Vec<f32> = (0..w * w)
                    .map(|i| {
                        let x = (i % w) as f32;
                        let y = (i / w) as f32;
                        if y < 80. {
                            0.
                        } else {
                            0.006 * ((x * dx + y * dy) * std::f32::consts::TAU / period).sin()
                        }
                    })
                    .collect();
                let observed: Vec<_> = signal
                    .iter()
                    .enumerate()
                    .map(|(i, &ac)| {
                        let channel = RGGB[(i / w % 2) * 2 + (i % w) % 2];
                        let v = (0.024 + ac) / gains[channel];
                        let z = (0..12).map(|_| random()).sum::<f32>();
                        (v + z * (net.noise.shot * v + net.noise.read).sqrt()).max(0.)
                    })
                    .collect();
                for (version, sum) in [16, 17].into_iter().zip(&mut totals) {
                    let rgb = render(&net, &observed, w, gains, iso, version);
                    for y in 16..w - 16 {
                        for x in 16..w - 16 {
                            let [r, g, b] = rgb.get_pixel(x as u32, y as u32).0;
                            let v = (0.299 * r + 0.587 * g + 0.114 * b - 0.024) as f64;
                            let truth = signal[y * w + x] as f64;
                            if y < 64 {
                                sum[0] += v * v;
                            } else if y >= 96 {
                                sum[1] += (v - truth).powi(2);
                                sum[2] += v * truth;
                                sum[3] += truth * truth;
                            }
                        }
                    }
                }
            }
        }
        let n = 12. * 128. * 48.;
        let [old, new] = totals.map(|s| [(s[0] / n).sqrt(), (s[1] / n).sqrt(), s[2] / s[3]]);
        println!("V17 combined ISO {iso} [flat RMSE, texture RMSE, response] {old:?} -> {new:?}");
        assert!(new[0] < old[0]);
        assert!(new[1] < old[1]);
        assert!(new[2] >= 0.95 * old[2]);
    }
}

fn render(
    net: &Filter<'_>,
    observed: &[f32],
    w: usize,
    gains: [f32; 3],
    iso: u32,
    version: u32,
) -> image::Rgb32FImage {
    use super::super::Mosaic;
    let active = frame(0, 0, w, w);
    let mut data = observed.to_vec();
    if version == 16 {
        super::super::denoise::prefilter(&mut data, w, active, RGGB, net.noise);
    } else {
        // Each render starts from the same camera prior, without passing
        // the measured parameters or backend state to another version.
        let mut net = Filter {
            weights: model(version).unwrap(),
            ..*net
        };
        if version >= 18 {
            net.adaptive = true;
            net.noise = net.noise.measured(&data, w, active, RGGB);
        }
        net.apply(&mut data, w, active, 39);
    }
    let sensor = Mosaic {
        samples: &data,
        stride: w,
        pattern: RGGB,
        gains,
        noise_scale: iso as f32 / 6400.,
    };
    let decoded = sensor.interpolate_v16(active, active);
    let mut rgb = image::Rgb32FImage::from_fn(w as u32, w as u32, |x, y| {
        let p = decoded.data[y as usize * w + x as usize];
        image::Rgb(std::array::from_fn(|c| p[c] * gains[c]))
    });
    crate::image_processing::enhance_sensor_rgb(&mut rgb, 0.5, 0.35, iso, version);

    rgb
}

// Low-ISO photo textures are a synthetic target, not a clean sensor capture.
// Inject identical signal-dependent noise before both development paths.
#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v17_noisy_remosaic() {
    noisy_remosaic(17);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v18_noisy_remosaic() {
    noisy_remosaic(18);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v19_noisy_remosaic() {
    noisy_remosaic(19);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v20_noisy_remosaic() {
    noisy_remosaic(20);
}

fn normal(seed: &mut u32) -> f32 {
    (0..12)
        .map(|_| {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (*seed >> 8) as f32 / 16777216. - 0.5
        })
        .sum()
}

fn noisy_remosaic(trial: u32) {
    let dir = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_ACR_PAIRS").unwrap());
    let lut: [f32; 256] = std::array::from_fn(|code| {
        let x = code as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    let mut rng = 712381u32;
    let mut coarse_rng = 180712u32;
    let mut total = 0;
    let mut wins = 0;
    let gains = [1.9, 1., 1.55];
    for manifest in [
        include_str!("../../../../../tests/acceptance/four-camera-raw.json"),
        include_str!("../../../../../tests/acceptance/four-camera-extra-40.json"),
    ] {
        let samples: serde_json::Value = serde_json::from_str(manifest).unwrap();
        for item in samples["samples"].as_array().unwrap() {
            if item["iso"].as_u64().unwrap() > 400 {
                continue;
            }
            let key = item["id"].as_str().unwrap();
            let model = item["model"].as_str().unwrap();
            let make = match model {
                "NIKON Z 6" | "NIKON Z 7_2" => "Nikon",
                "ILCE-7M4" | "ILCE-7RM5" => "Sony",
                _ => panic!("unknown fixture camera {model}"),
            };
            let image = image::open(dir.join(format!("{key}-acr-detail.png")))
                .unwrap()
                .to_rgb8();
            assert_eq!(image.dimensions(), (640, 640));
            let truth: Vec<_> = image
                .pixels()
                .map(|p| p.0.map(|v| lut[v as usize]))
                .collect();
            for iso in [2500, 6400] {
                let mut net = network(RGGB);
                net.noise = if trial == 17 {
                    Noise::new("Nikon", "Z 6", iso)
                } else {
                    Noise::new(make, model, iso)
                };
                net.strength = (iso as f32 / 1600.).log2().min(1.);
                // Synthetic Sony stress case, not a measured camera property.
                // An independent 5x5 box sum divided by sqrt(25) has unit
                // standard deviation. Add 0.20 sigma of that correlated field
                // before clipping. The white noise stream stays unchanged.
                let coarse = (trial >= 18 && make == "Sony").then(|| {
                    (0..644 * 644)
                        .map(|_| normal(&mut coarse_rng))
                        .collect::<Vec<_>>()
                });
                let raw: Vec<_> = truth
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let c = RGGB[2 * (i / 640 % 2) + i % 2];
                        let v = p[c] / gains[c];
                        let mut z = normal(&mut rng);
                        if let Some(field) = &coarse {
                            let first = (i / 640) * 644 + i % 640;
                            let mut sum = 0.;
                            for y in 0..5 {
                                let row = first + y * 644;
                                sum += field[row..row + 5].iter().sum::<f32>();
                            }
                            z += 0.20 * (sum / 5.);
                        }
                        (v + z * (net.noise.read + net.noise.shot * v).sqrt()).clamp(0., 1.)
                    })
                    .collect();
                let [old, new] = [trial - 1, trial].map(|version| {
                    let rgb = render(&net, &raw, 640, gains, iso, version);
                    let mut sum = 0.;
                    for y in 24..616 {
                        for x in 24..616 {
                            let p = rgb.get_pixel(x, y);
                            for c in 0..3 {
                                sum += f64::from(p[c] - truth[(y * 640 + x) as usize][c]).powi(2);
                            }
                        }
                    }
                    (sum / (592. * 592. * 3.)).sqrt()
                });
                println!("v{trial}_noisy,{key},{iso},{old},{new}");
                assert!(new.is_finite() && old.is_finite());
                total += 1;
                wins += usize::from(new < old);
            }
        }
    }
    assert_eq!(total, 84);
    assert!(wins > total / 2, "{wins}/{total}");
}
