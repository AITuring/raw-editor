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
        let actual = prefilter(&mut data, w, active, RGGB, noise, 6400, 20).map(|(v, _)| v);
        assert_eq!(actual, Some(19));
        assert_eq!(
            crate::raw_processing::SensorOutput::new(6400, 20, actual, None).enhancement_version,
            19
        );
        assert_eq!(
            prefilter(&mut baseline, w, active, RGGB, noise, 6400, 19).map(|(v, _)| v),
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
    check_detail_and_noise(16, 17);
}

#[test]
fn v22_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(20, 22);
}

#[test]
fn v23_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(22, 23);
}

#[test]
fn v24_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(23, 24);
}

#[test]
fn v25_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(24, 25);
}

#[test]
fn v26_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(25, 26);
}

#[test]
fn v27_combined_shadow_detail_and_flat_noise() {
    check_detail_and_noise(26, 27);
}

fn check_detail_and_noise(base: u32, trial: u32) {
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
                for (version, sum) in [base, trial].into_iter().zip(&mut totals) {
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
        println!(
            "V{base} vs V{trial} ISO {iso} [flat RMSE, texture RMSE, response] {old:?} -> {new:?}"
        );
        assert!(new[0] < old[0]);
        assert!(new[1] < old[1]);
        assert!(new[2] >= 0.95 * old[2]);
        if trial == 27 {
            // V27 targets coarser clumps. Require the mixed patch to improve
            // in flat noise, texture error and contrast fidelity together.
            assert!(new[0] < 0.99 * old[0]);
            assert!((new[2] - 1.).abs() < (old[2] - 1.).abs());
        } else if trial >= 22 {
            assert!(new[0] < 0.98 * old[0]);
            assert!(new[2] >= 0.97 * old[2]);
        }
    }
}

// A two-pixel optical transition, sampled at several orientations and phases.
// Measure error near the step independently of noise in the flat patches.
// A low RMSE alone could hide a loss of contrast across the edge.
#[test]
fn v22_noisy_edges_retain_contrast() {
    check_noisy_edges([20, 22]);
}

#[test]
fn v23_noisy_edges_retain_contrast() {
    check_noisy_edges([22, 23]);
}

#[test]
fn v24_weak_edge_error_and_response() {
    for step in [0.004, 0.008, 0.012] {
        check_edge_step([23, 24], 0.024, step);
    }
    check_noisy_edges([23, 24]);
}

#[test]
fn v25_weak_edge_error_and_response() {
    for step in [0.004, 0.008, 0.012] {
        check_edge_step([24, 25], 0.024, step);
    }
    check_noisy_edges([24, 25]);
}

#[test]
fn v26_weak_edge_error_and_response() {
    for step in [0.004, 0.008, 0.012] {
        check_edge_step([25, 26], 0.024, step);
    }
    check_noisy_edges([25, 26]);
}

#[test]
fn v27_weak_edge_error_and_response() {
    for step in [0.004, 0.008, 0.012] {
        check_edge_step([26, 27], 0.024, step);
    }
    check_noisy_edges([26, 27]);
}

fn check_noisy_edges(versions: [u32; 2]) {
    check_edge_step(versions, 0.04, 0.04);
}

fn check_edge_step(versions: [u32; 2], center: f32, step: f32) {
    let w = 128;
    let gains = [1.84, 1., 1.53];
    let mut seed = 802721;
    for iso in [2500, 6400] {
        let mut net = network(RGGB);
        net.noise = Noise::new("Nikon", "Z 6", iso);
        net.strength = (iso as f32 / 1600.).log2().min(1.);
        let mut totals = [[0_f64; 3]; 2];
        for (dx, dy) in [(1., 0.), (0., 1.), (0.8, 0.6), (-0.6, 0.8)] {
            for offset in [0., 0.5, 1.] {
                let distance =
                    |i: usize| ((i % w) as f32 - 63.5) * dx + ((i / w) as f32 - 63.5) * dy - offset;
                let truth = |d: f32| center - 0.5 * step + step * (0.5 + 0.5 * d).clamp(0., 1.);
                let raw: Vec<_> = (0..w * w)
                    .map(|i| {
                        let c = RGGB[2 * (i / w % 2) + (i % w % 2)];
                        let level = truth(distance(i)) / gains[c];
                        (level
                            + normal(&mut seed) * (net.noise.read + net.noise.shot * level).sqrt())
                        .max(0.)
                    })
                    .collect();
                for (version, sum) in versions.into_iter().zip(&mut totals) {
                    let rgb = render(&net, &raw, w, gains, iso, version);
                    for y in 24..w - 24 {
                        for x in 24..w - 24 {
                            let d = distance(y * w + x);
                            if d.abs() > 3. {
                                continue;
                            }
                            let [r, g, b] = rgb.get_pixel(x as u32, y as u32).0;
                            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                            sum[0] += f64::from(luma - truth(d)).powi(2);
                            sum[1] += f64::from((luma - center) * (truth(d) - center));
                            sum[2] += f64::from(truth(d) - center).powi(2);
                        }
                    }
                }
            }
        }
        let [old, new] = totals.map(|s| [(s[0] / s[2]).sqrt(), s[1] / s[2]]);
        println!("Edge {step} ISO {iso} [normalized error, response] {old:?} -> {new:?}");
        assert!(new[0] < old[0]);
        if step < 0.04 {
            // A cleaner contour must not lose contrast or develop a large halo.
            assert!(new[1] > 0.97 * old[1]);
            assert!((new[1] - 1.).abs() < (old[1] - 1.).abs() + 0.02);
        } else {
            assert!((new[1] - 1.).abs() < (old[1] - 1.).abs());
        }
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
    let mut noise_prior = None;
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
        noise_prior = Some(
            crate::image_processing::SensorNoisePrior::from_measured_cfa(
                net.noise.read,
                net.noise.shot,
                iso,
            ),
        );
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
    crate::image_processing::enhance_sensor_rgb_with_prior(
        &mut rgb,
        0.5,
        0.35,
        iso,
        version,
        noise_prior,
    );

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

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v22_noisy_remosaic() {
    noisy_remosaic(22);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v23_noisy_remosaic() {
    noisy_remosaic(23);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v24_noisy_remosaic() {
    noisy_remosaic(24);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v25_noisy_remosaic() {
    noisy_remosaic(25);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v26_noisy_remosaic() {
    noisy_remosaic(26);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v27_noisy_remosaic() {
    noisy_remosaic(27);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v27_rotated_noisy_remosaic() {
    remosaic_sweep(27, Orientation::QuarterTurn);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v27_half_turn_noisy_remosaic() {
    remosaic_sweep(27, Orientation::HalfTurn);
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS"]
fn v27_three_quarter_turn_noisy_remosaic() {
    remosaic_sweep(27, Orientation::ThreeQuarterTurn);
}

fn normal(seed: &mut u32) -> f32 {
    (0..12)
        .map(|_| {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (*seed >> 8) as f32 / 16777216. - 0.5
        })
        .sum()
}

// Measure two Haar detail bands on real photo textures before and after
// simulated sensor noise. Select weak shadow tiles only from the clean target.
// Projection onto that target separates contrast transfer from unrelated noise.
fn dim_texture_band(
    truth: &[[f32; 3]],
    rgb: &image::Rgb32FImage,
    step: usize,
) -> Option<(usize, f64, f64)> {
    let luma = |[r, g, b]: [f32; 3]| f64::from(0.299 * r + 0.587 * g + 0.114 * b);
    let mut count = 0;
    let mut totals = [0.; 3];
    for top in (24..616).step_by(16) {
        for left in (24..616).step_by(16) {
            let mut stats = [0.; 3];
            let mut light = 0.;
            for y in (top..top + 16).step_by(2 * step) {
                for x in (left..left + 16).step_by(2 * step) {
                    let mut pairs = [[0.; 2]; 4];
                    for dy in 0..2 * step {
                        for dx in 0..2 * step {
                            let pair = &mut pairs[2 * (dy / step) + dx / step];
                            pair[0] += luma(truth[(y + dy) * 640 + x + dx]);
                            pair[1] += luma(rgb.get_pixel((x + dx) as u32, (y + dy) as u32).0);
                        }
                    }
                    let mean = |i: usize| pairs.iter().map(|p| p[i]).sum::<f64>() / 4.;
                    let (a, b) = (mean(0), mean(1));
                    light += 4. * a;
                    for [clean, noisy] in pairs {
                        let (u, v) = (clean - a, noisy - b);
                        stats[0] += (u - v).powi(2);
                        stats[1] += u * v;
                        stats[2] += u * u;
                    }
                }
            }
            // The quadrant sums each cover step² pixels, with (16/step)²
            // coefficients per tile. Their relative RMS is dimensionless.
            if !(0.006..0.08).contains(&(light / 256.))
                || !(0.03..0.15).contains(&(stats[2].sqrt() * (16 / step) as f64 / light))
            {
                continue;
            }
            count += 1;
            for (sum, v) in totals.iter_mut().zip(stats) {
                *sum += v;
            }
        }
    }
    (count >= 4).then(|| (count, (totals[0] / totals[2]).sqrt(), totals[1] / totals[2]))
}

fn noisy_remosaic(trial: u32) {
    remosaic_sweep(trial, Orientation::Original);
}

enum Orientation {
    Original,
    QuarterTurn,
    HalfTurn,
    ThreeQuarterTurn,
}

fn remosaic_sweep(trial: u32, orientation: Orientation) {
    // V21 uses the V19 sensor pipeline. Compare the two wide predictors
    // directly so the only difference is the post-demosaic refinement.
    let base = if trial == 22 { 20 } else { trial - 1 };
    let dir = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_ACR_PAIRS").unwrap());
    let lut: [f32; 256] = std::array::from_fn(|code| {
        let x = code as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    // Count paired wins separately at each scale; whole-image RGB error
    // can hide loss of contrast on the coarser band.
    let mut band_scores = [[0usize; 3]; 2];
    // Change the noise realization, gains and sensitivity as well as
    // orientation. Both versions see exactly the same Bayer samples.
    let (mut rng, mut coarse_rng, gains, isos) = match orientation {
        Orientation::Original => (712381, 180712, [1.9, 1., 1.55], [2500, 6400]),
        Orientation::QuarterTurn => (783711, 801978, [2.15, 1., 1.35], [3200, 8000]),
        Orientation::HalfTurn => (918403, 726541, [2.05, 1., 1.45], [4000, 10000]),
        Orientation::ThreeQuarterTurn => (317412, 263703, [1.8, 1., 1.65], [5000, 12500]),
    };
    let mut total = 0;
    let mut wins = 0;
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
            let image = match orientation {
                Orientation::Original => image,
                Orientation::QuarterTurn => image::imageops::rotate90(&image),
                Orientation::HalfTurn => image::imageops::rotate180(&image),
                Orientation::ThreeQuarterTurn => image::imageops::rotate270(&image),
            };
            let truth: Vec<_> = image
                .pixels()
                .map(|p| p.0.map(|v| lut[v as usize]))
                .collect();
            for iso in isos {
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
                let mut reference = [None; 2];
                let [old, new] = [base, trial].map(|version| {
                    let rgb = render(&net, &raw, 640, gains, iso, version);
                    if trial >= 26 {
                        for (i, step) in [2, 4].into_iter().enumerate() {
                            if let Some((n, error, response)) = dim_texture_band(&truth, &rgb, step)
                            {
                                assert!(error.is_finite() && response.is_finite());
                                if version == base {
                                    reference[i] = Some((n, error, response));
                                } else {
                                    let (count, old_error, old_response) = reference[i].unwrap();
                                    assert_eq!(count, n);
                                    let scores = &mut band_scores[i];
                                    scores[0] += 1;
                                    scores[1] += usize::from(error < old_error);
                                    scores[2] += usize::from(
                                        (response - 1.).abs() < (old_response - 1.).abs(),
                                    );
                                }
                                println!(
                                    "band{trial},{key},{iso},{step},{version},{n},{error},{response}"
                                );
                            }
                        }
                    }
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
    if trial == 27 {
        for [count, less_error, closer] in band_scores {
            assert!(count >= 60);
            assert!(less_error * 5 >= count * 4);
            assert!(closer * 4 >= count * 3);
        }
    }
    assert_eq!(total, 84);
    assert!(wins > total / 2, "{wins}/{total}");
}

// A two-dimensional pattern barely above the noise floor. Project onto
// the clean, signed pattern so incidental noise cannot count as detail.
#[test]
fn v23_dim_crosshatch_response() {
    check_crosshatch([22, 23]);
}

#[test]
fn v24_dim_crosshatch_response() {
    check_crosshatch([23, 24]);
}

#[test]
fn v25_dim_crosshatch_response() {
    check_crosshatch([24, 25]);
}

#[test]
fn v26_dim_crosshatch_response() {
    check_crosshatch([25, 26]);
}

#[test]
fn v27_dim_crosshatch_response() {
    check_crosshatch([26, 27]);
}

// Fit signed contrast to the known clean pattern. Accumulate both brightness
// levels before normalizing so that residual noise cannot count as contrast.
fn accumulate_pattern(
    net: &Filter<'_>,
    iso: u32,
    versions: [u32; 2],
    seed: &mut u32,
    totals: &mut [[f64; 3]; 2],
    band: (f32, f32),
    pattern: impl Fn(f32, f32, f32) -> f32,
) {
    let (base, period) = band;
    let w = 176;
    let gains = [1.9, 1., 1.55];
    let signal: Vec<f32> = (0..w * w)
        .map(|i| {
            let x = (i % w) as f32;
            let y = (i / w) as f32;
            let k = std::f32::consts::TAU / period;
            base * 0.10 * pattern(x, y, k)
        })
        .collect();
    let samples: Vec<_> = signal
        .iter()
        .enumerate()
        .map(|(i, ac)| {
            let c = RGGB[2 * (i / w % 2) + (i % w % 2)];
            let value = (base + ac) / gains[c];
            (value + normal(seed) * (net.noise.read + net.noise.shot * value).sqrt()).max(0.)
        })
        .collect();
    for (version, sum) in versions.into_iter().zip(totals) {
        let rgb = render(net, &samples, w, gains, iso, version);
        for y in 24..w - 24 {
            for x in 24..w - 24 {
                let [r, g, b] = rgb.get_pixel(x as u32, y as u32).0;
                let v = f64::from(0.299 * r + 0.587 * g + 0.114 * b - base);
                let truth = f64::from(signal[y * w + x]);
                sum[0] += (v - truth).powi(2);
                sum[1] += v * truth;
                sum[2] += truth * truth;
            }
        }
    }
}

fn pattern_metrics(s: [f64; 3]) -> [f64; 2] {
    [(s[0] / s[2]).sqrt(), s[1] / s[2]]
}

#[test]
#[ignore = "full directional texture sweep"]
fn v26_oriented_response() {
    check_oriented_response([25, 26], false);
}

#[test]
#[ignore = "full directional texture sweep"]
fn v27_oriented_response() {
    check_oriented_response([26, 27], false);
}

#[test]
#[ignore = "full directional texture sweep between the original angles"]
fn v27_oblique_shadow_response() {
    check_oriented_response([26, 27], true);
}

#[test]
#[ignore = "curved low-contrast texture sweep"]
fn v27_curved_shadow_response() {
    let mut broad_closer = 0;
    let mut seed = 1548723;
    for (make, model) in [("Nikon", "NIKON Z 7_2"), ("Sony", "ILCE-7RM5")] {
        for iso in [2850, 5000] {
            let mut net = network(RGGB);
            net.noise = Noise::new(make, model, iso);
            net.strength = (iso as f32 / 1600.).log2().min(1.);
            for deg in [12_f32, 51., 103., 136.] {
                let (sin, cos) = deg.to_radians().sin_cos();
                for period in [8., 11., 16.] {
                    let mut totals = [[0_f64; 3]; 2];
                    for base in [0.009, 0.018] {
                        accumulate_pattern(
                            &net,
                            iso,
                            [26, 27],
                            &mut seed,
                            &mut totals,
                            (base, period),
                            |x, y, k| {
                                let along = y * cos - x * sin;
                                let phase = x * cos + y * sin + 2.5 * (along * 0.075).sin();
                                (k * phase).sin() * (0.80 + 0.20 * (along * 0.09).cos())
                            },
                        );
                    }
                    let [old, new] = totals.map(pattern_metrics);
                    // A common tangent is only local on a curved thread. Bound
                    // each contrast loss even when the image error improves.
                    let drift = (new[1] - 1.).abs() - (old[1] - 1.).abs();
                    assert!(new[0] < old[0]);
                    assert!(drift < 0.003);
                    if period == 16. {
                        broad_closer += usize::from(drift < 0.);
                        assert!(drift < 0.0015);
                    }
                    if period == 8. {
                        assert!(drift < 0.);
                    }
                    println!(
                        "Curve,{model},{iso},{deg},{period},{},{},{},{}",
                        old[0], old[1], new[0], new[1]
                    );
                }
            }
        }
    }
    // The earlier tangent-only pass lost contrast on all 16 broad curves.
    assert!(broad_closer >= 8);
}

fn check_oriented_response(versions: [u32; 2], oblique: bool) {
    let trial = versions[1];
    let (make, model, isos, periods, mut seed, offset, label) = if oblique {
        (
            "Sony",
            "ILCE-7M4",
            [3200, 8000],
            [7., 10., 15.],
            918743,
            0.5,
            "Oblique",
        )
    } else {
        (
            "Nikon",
            "Z 6",
            [2500, 6400],
            [6., 9., 13.],
            470359,
            0.,
            "Orient",
        )
    };
    for iso in isos {
        let mut net = network(RGGB);
        net.noise = Noise::new(make, model, iso);
        net.strength = (iso as f32 / 1600.).log2().min(1.);
        let mut closer = 0;
        let mut lower_error = 0;
        for angle in 0..8 {
            let (sin, cos) = ((angle as f32 + offset) * std::f32::consts::PI / 8.).sin_cos();
            for period in periods {
                let mut totals = [[0_f64; 3]; 2];
                for base in [0.012, 0.024] {
                    accumulate_pattern(
                        &net,
                        iso,
                        versions,
                        &mut seed,
                        &mut totals,
                        (base, period),
                        |x, y, k| (k * (x * cos + y * sin)).sin(),
                    );
                }
                let [old, new] = totals.map(pattern_metrics);
                println!(
                    "{label}{trial},{iso},{angle},{period},{},{},{},{}",
                    old[0], old[1], new[0], new[1]
                );
                let drift = (new[1] - 1.).abs() - (old[1] - 1.).abs();
                // The oblique sweep exposed attenuation on the longer
                // periods. Bound every direction independently of RMSE.
                if oblique {
                    assert!(drift < 0.005);
                    if period == 7. {
                        assert!(drift < 0.);
                    }
                } else {
                    assert!(drift < 0.02);
                }
                closer += usize::from(drift < 0.);
                lower_error += usize::from(new[0] < old[0]);
            }
        }
        // The eight short oblique periods already pass individually.
        // Require at least four longer-period improvements at each ISO too.
        if oblique {
            assert!(closer >= 12);
        } else {
            assert!(closer > 12);
        }
        assert!(lower_error >= 20);
    }
}

fn check_crosshatch(versions: [u32; 2]) {
    let mut seed = 283741;
    for iso in [2500, 6400] {
        let mut net = network(RGGB);
        net.noise = Noise::new("Nikon", "Z 6", iso);
        net.strength = (iso as f32 / 1600.).log2().min(1.);
        let mut totals = [[0_f64; 3]; 2];
        for base in [0.012, 0.024] {
            for period in [6., 9., 13.] {
                accumulate_pattern(
                    &net,
                    iso,
                    versions,
                    &mut seed,
                    &mut totals,
                    (base, period),
                    |x, y, k| (k * (x + 0.3 * y)).sin() + (k * (0.2 * x - y)).sin(),
                );
            }
        }
        let [old, new] = totals.map(pattern_metrics);
        println!("Crosshatch ISO {iso} [normalized error, response] {old:?} -> {new:?}");
        assert!(new[0] < old[0]);
        if versions[1] == 27 && iso == 2500 {
            // Allow at most 0.2 percentage points of lost contrast.
            assert!((new[1] - 1.).abs() <= (old[1] - 1.).abs() + 0.002);
        } else if versions[1] == 26 && iso == 2500 {
            // At moderate ISO allow up to half a point of response loss.
            // The noisier ISO 6400 pattern must improve in both metrics.
            assert!((new[1] - 1.).abs() <= (old[1] - 1.).abs() + 0.005);
        } else if versions[1] == 25 && iso == 6400 {
            // Bound the cost of reducing the largest shadow clumps to one
            // percentage point of response at the lowest signal-to-noise ratio.
            assert!((new[1] - 1.).abs() <= (old[1] - 1.).abs() + 0.01);
        } else {
            assert!((new[1] - 1.).abs() < (old[1] - 1.).abs());
        }
    }
}

// Use the same 16px tiles and 4px coarse residuals as four-camera-acr.py,
// here in linear luma. Track the absolute peak as well as its energy share:
// adding uniform noise can lower the share without reducing any peaks.
fn flat_noise_stats(image: &image::Rgb32FImage, level: f32) -> [f64; 4] {
    let mut error = 0.;
    let mut coarse = 0.;
    let mut concentration = 0.;
    let mut peaks = Vec::new();
    for y in (32..image.height() - 32).step_by(16) {
        for x in (32..image.width() - 32).step_by(16) {
            let mut avg = [0.; 16];
            for j in 0..16 {
                for i in 0..16 {
                    let [r, g, b] = image.get_pixel(x + i, y + j).0;
                    let v = f64::from(0.299 * r + 0.587 * g + 0.114 * b);
                    error += (v - f64::from(level)).powi(2);
                    avg[((j / 4) * 4 + i / 4) as usize] += v / 16.;
                }
            }
            let windows = |v: &[f64; 16], i: usize| v[i] + v[i + 1] + v[i + 4] + v[i + 5];
            let power: [f64; 16] = std::array::from_fn(|i| {
                let parent = (i / 8) * 8 + (i % 4 / 2) * 2;
                (avg[i] - windows(&avg, parent) * 0.25).powi(2)
            });
            let total = power.iter().sum::<f64>();
            let peak = (0..9)
                .map(|i| windows(&power, i / 3 * 4 + i % 3))
                .fold(0., f64::max);
            coarse += total / 16.;
            if total > 0. {
                concentration += 100. * peak / total;
            }
            peaks.push((peak / 4.).sqrt());
        }
    }
    peaks.sort_unstable_by(f64::total_cmp);
    let n = peaks.len() as f64;
    let rank = 0.9 * (n - 1.);
    let i = rank as usize;
    let p90 = peaks[i] + rank.fract() * (peaks[i + 1] - peaks[i]);
    [
        (error / (256. * n)).sqrt(),
        (coarse / n).sqrt(),
        concentration / n,
        p90,
    ]
}

#[test]
#[ignore = "full flat-field noise sweep"]
fn v24_flat_noise_concentration() {
    check_flat_noise([23, 24]);
}

#[test]
#[ignore = "full flat-field noise sweep"]
fn v25_flat_noise_concentration() {
    check_flat_noise([24, 25]);
}

#[test]
#[ignore = "full flat-field noise sweep"]
fn v26_flat_noise_concentration() {
    check_flat_noise([25, 26]);
}

#[test]
#[ignore = "full flat-field noise sweep"]
fn v27_flat_noise_concentration() {
    check_flat_noise([26, 27]);
}

#[test]
#[ignore = "second flat-field sweep with independent noise and ISO levels"]
fn v27_flat_noise_concentration_alternate() {
    // Keep the near-black peak requirement separate for each seed. Pooling
    // both sweeps can hide a regression on the darkest patches.
    flat_noise_sweep([26, 27], [2200, 4000, 6400, 10000], 712299);
}

fn check_flat_noise(versions: [u32; 2]) {
    flat_noise_sweep(versions, [2000, 3200, 5000, 8000], 984701);
}

fn flat_noise_sweep(versions: [u32; 2], isos: [u32; 4], mut seed: u32) {
    let trial = versions[1];
    let mut dark_peaks_lower = 0;
    let mut lower_coarse = 0;
    let mut lower_share = 0;
    let w = 384;
    let gains = [1.84, 1., 1.53];
    let mut peaks_lower = 0;
    for (make, model) in [("Nikon", "Z 6"), ("Sony", "ILCE-7M4")] {
        for iso in isos {
            let mut net = network(RGGB);
            net.noise = Noise::new(make, model, iso);
            net.strength = (iso as f32 / 1600.).log2().min(1.);
            for level in [0.006, 0.012, 0.024, 0.048] {
                let raw = (0..w * w)
                    .map(|i| {
                        let channel = RGGB[(i / w % 2) * 2 + i % 2];
                        let signal = level / gains[channel];
                        (signal
                            + normal(&mut seed) * (net.noise.shot * signal + net.noise.read).sqrt())
                        .max(0.)
                    })
                    .collect::<Vec<_>>();
                let [old, new] = versions
                    .map(|v| flat_noise_stats(&render(&net, &raw, w, gains, iso, v), level));
                println!("flat{trial} {model} {iso} {level} {old:?} -> {new:?}");
                assert!(new[0] < old[0]);
                if trial >= 26 {
                    // Removing fine noise can increase the relative share of a
                    // smaller peak. Cap the increase in percentage points.
                    assert!(new[2] < old[2] + 0.5);
                    lower_share += usize::from(new[2] <= old[2]);
                } else {
                    assert!(new[2] < old[2]);
                }
                lower_coarse += usize::from(new[1] < old[1]);
                if level == 0.006 {
                    dark_peaks_lower += usize::from(new[3] < old[3]);
                }
                peaks_lower += usize::from(new[3] < old[3]);
            }
        }
    }
    assert!(peaks_lower > 16);
    if trial == 27 {
        assert!(lower_coarse >= 28);
        assert!(peaks_lower >= 24);
        assert!(lower_share >= 20);
    }
    if trial == 26 {
        assert_eq!(dark_peaks_lower, 8);
        assert!(lower_share >= 16);
    }
    if trial == 24 {
        assert_eq!(dark_peaks_lower, 8);
    } else {
        assert!(dark_peaks_lower >= 6);
        assert!(peaks_lower >= 20);
        assert!(lower_coarse > 16);
    }
}

#[test]
#[ignore = "requires RAW_EDITOR_ACR_PAIRS with 5 Sony A7R V crops"]
fn v27_a7rv_five_crops_noise_vs_direction_ablation() {
    use crate::image_processing::{V27Ablation, last_profile_diag, set_v27_ablation};

    let dir = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_ACR_PAIRS").unwrap());
    let lut: [f32; 256] = std::array::from_fn(|code| {
        let x = code as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    let keys = [
        "Sony_A7RV-DSC02993",
        "Sony_A7RV-DSC00820",
        "Sony_A7RV-DSC08355",
        "Sony_A7RV-DSC01950",
        "Sony_A7RV-DSC00387",
    ];
    let configs = [
        (
            "orig",
            712381_u32,
            180712_u32,
            [1.9, 1., 1.55],
            [2500_u32, 6400],
        ),
        ("rot90", 783711, 801978, [2.15, 1., 1.35], [3200, 8000]),
        ("rot180", 918403, 726541, [2.05, 1., 1.45], [4000, 10000]),
        ("rot270", 317412, 263703, [1.8, 1., 1.65], [5000, 12500]),
    ];
    let modes = [
        ("v27_prior", V27Ablation::Baseline),
        ("v27_round8", V27Ablation::LegacyGenericPrior),
        ("noise_1.0", V27Ablation::FixedNoiseRatio(1.0)),
        ("noise_2.0", V27Ablation::FixedNoiseRatio(2.0)),
        ("unclamped_prof", V27Ablation::UnclampedProfile),
        ("no_dir_recov", V27Ablation::NoDirectionalRecovery),
        ("no_coarse_ov", V27Ablation::NoCoarseOvershoot),
        ("noise2_nodir", V27Ablation::FixedNoiseAndNoDirection(2.0)),
    ];

    // [mode_idx][0=total, 1=coarse_err_wins, 2=coarse_resp_wins, 3=fine_err_wins]
    let mut summary = vec![[0usize; 4]; modes.len()];
    let mut sum_coarse_delta = vec![0.0f64; modes.len()];
    let mut sum_fine_delta = vec![0.0f64; modes.len()];
    let mut fine_total = 0usize;

    for (orient_idx, (orient_name, mut rng, mut coarse_rng, gains, isos)) in
        configs.into_iter().enumerate()
    {
        for key in keys {
            let image = image::open(dir.join(format!("{key}-acr-detail.png")))
                .unwrap()
                .to_rgb8();
            let image = match orient_idx {
                0 => image,
                1 => image::imageops::rotate90(&image),
                2 => image::imageops::rotate180(&image),
                _ => image::imageops::rotate270(&image),
            };
            let truth: Vec<_> = image
                .pixels()
                .map(|p| p.0.map(|v| lut[v as usize]))
                .collect();
            for iso in isos {
                let mut net = network(RGGB);
                net.noise = Noise::new("Sony", "ILCE-7RM5", iso);
                net.strength = (iso as f32 / 1600.).log2().min(1.);
                let field: Vec<_> = (0..644 * 644).map(|_| normal(&mut coarse_rng)).collect();
                let raw: Vec<_> = truth
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let c = RGGB[2 * (i / 640 % 2) + i % 2];
                        let v = p[c] / gains[c];
                        let mut z = normal(&mut rng);
                        let first = (i / 640) * 644 + i % 640;
                        let mut sum = 0.;
                        for y in 0..5 {
                            let row = first + y * 644;
                            sum += field[row..row + 5].iter().sum::<f32>();
                        }
                        z += 0.20 * (sum / 5.);
                        (v + z * (net.noise.read + net.noise.shot * v).sqrt()).clamp(0., 1.)
                    })
                    .collect();

                set_v27_ablation(V27Ablation::Baseline);
                let rgb_v26 = render(&net, &raw, 640, gains, iso, 26);
                let base_coarse = dim_texture_band(&truth, &rgb_v26, 4);
                let base_fine = dim_texture_band(&truth, &rgb_v26, 2);
                let Some((_, c_err_26, c_resp_26)) = base_coarse else {
                    continue;
                };
                if base_fine.is_some() {
                    fine_total += 1;
                }

                for (m_idx, (m_name, mode)) in modes.iter().enumerate() {
                    set_v27_ablation(*mode);
                    let rgb_v27 = render(&net, &raw, 640, gains, iso, 27);
                    let (_, c_err_27, c_resp_27) = dim_texture_band(&truth, &rgb_v27, 4).unwrap();
                    summary[m_idx][0] += 1;
                    summary[m_idx][1] += usize::from(c_err_27 < c_err_26);
                    summary[m_idx][2] +=
                        usize::from((c_resp_27 - 1.).abs() < (c_resp_26 - 1.).abs());
                    sum_coarse_delta[m_idx] += c_err_27 - c_err_26;

                    if let Some((_, f_err_26, _)) = base_fine {
                        let (_, f_err_27, _) = dim_texture_band(&truth, &rgb_v27, 2).unwrap();
                        summary[m_idx][3] += usize::from(f_err_27 < f_err_26);
                        sum_fine_delta[m_idx] += f_err_27 - f_err_26;
                    }
                    if m_idx == 0 && orient_idx == 0 {
                        let (prof, raw_p) = last_profile_diag();
                        println!(
                            "PROF {orient_name} {key} ISO{iso}: profile={prof:?} raw_power={raw_p:?}"
                        );
                    }
                    if orient_idx == 0 && m_idx == 0 {
                        println!(
                            "PAIR {orient_name} {key} ISO{iso} {m_name}: coarse_err {c_err_26:.6}->{c_err_27:.6} (d={:+.6}) resp {c_resp_26:.5}->{c_resp_27:.5}",
                            c_err_27 - c_err_26
                        );
                    }
                }
            }
        }
    }
    set_v27_ablation(V27Ablation::Baseline);

    println!("\n=== V27 A7R V 5-Crop Ablation Summary (40 orientation/ISO pairs) ===");
    for (m_idx, (m_name, _)) in modes.iter().enumerate() {
        let [tot, cw, rw, fw] = summary[m_idx];
        let avg_cd = sum_coarse_delta[m_idx] / tot.max(1) as f64;
        let avg_fd = sum_fine_delta[m_idx] / fine_total.max(1) as f64;
        println!(
            "{m_name:<15} coarse_err_wins={cw:2}/{tot} ({:5.1}%) avg_dCoarse={avg_cd:+.6} | coarse_resp_wins={rw:2}/{tot} | fine_err_wins={fw:2}/{fine_total} avg_dFine={avg_fd:+.6}",
            100.0 * cw as f64 / tot.max(1) as f64
        );
    }
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR and RAW_EDITOR_EXTRA_CAMERA_DIR"]
fn v27_four_camera_34_high_iso_real_raw_audit() {
    use crate::dcp_profile::DcpStyle;
    use crate::image_processing::{V27Ablation, set_v27_ablation};
    use crate::raw_processing::{SensorEnhancement, develop_for_render};

    let primary_dir =
        std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_FOUR_CAMERA_DIR").unwrap());
    let extra_dir =
        std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_EXTRA_CAMERA_DIR").unwrap());
    let out_dir = std::env::var_os("RAW_EDITOR_REAL_AUDIT_OUT").map(std::path::PathBuf::from);
    if let Some(dir) = &out_dir {
        std::fs::create_dir_all(dir).unwrap();
    }

    let basic_srgb_u8 = |rgb: [f32; 3]| -> [u8; 3] {
        let luma = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).max(0.);
        let t = (luma.sqrt() / 0.32).clamp(0., 1.);
        let toe = t * t * (3. - 2. * t);
        let gain = 1.32 + (2.0 - 1.32) * toe;
        let mut exposed = rgb.map(|c| (c * gain).max(0.));
        let peak = exposed[0].max(exposed[1]).max(exposed[2]);
        if peak > 0.38 {
            let excess = peak - 0.38;
            let mapped = 0.38 + excess / (1.0 + excess / (0.98 - 0.38));
            let s = mapped / peak;
            exposed = exposed.map(|c| c * s);
        }
        exposed.map(|v| {
            let x = v.clamp(0., 1.);
            let s = if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            (s.clamp(0., 1.) * 255. + 0.5) as u8
        })
    };

    let mut count = 0usize;
    for (manifest, root) in [
        (
            include_str!("../../../../../tests/acceptance/four-camera-raw.json"),
            &primary_dir,
        ),
        (
            include_str!("../../../../../tests/acceptance/four-camera-extra-40.json"),
            &extra_dir,
        ),
    ] {
        let samples: serde_json::Value = serde_json::from_str(manifest).unwrap();
        for item in samples["samples"].as_array().unwrap() {
            let iso = item["iso"].as_u64().unwrap() as u32;
            if iso <= 1600 {
                continue;
            }
            let key = item["id"].as_str().unwrap();
            let model = item["model"].as_str().unwrap();
            let rel = item["relativePath"].as_str().unwrap();
            let bytes = std::fs::read(root.join(rel)).unwrap();

            set_v27_ablation(V27Ablation::Baseline);
            let (mut img_v26, sensor_26) =
                develop_for_render(&bytes, false, 1.01, "none".into(), None, None, 26).unwrap();
            let sensor_26 = sensor_26.unwrap();
            SensorEnhancement {
                version: sensor_26.enhancement_version,
                iso: sensor_26.iso,
                fast: false,
                color_nr: 0.5,
                sharpening: 0.35,
                style: DcpStyle::Calibration,
                noise_prior: sensor_26.noise_prior,
            }
            .apply(&mut img_v26, None);

            let (base_v27, sensor_27) =
                develop_for_render(&bytes, false, 1.01, "none".into(), None, None, 27).unwrap();
            let sensor_27 = sensor_27.unwrap();
            let prior = sensor_27
                .noise_prior
                .expect("V27 high-ISO must have measured SensorNoisePrior");
            assert!(prior.read.is_finite() && prior.shot.is_finite() && prior.shot > 0.0002);

            let mut img_r8 = base_v27.clone();
            set_v27_ablation(V27Ablation::LegacyGenericPrior);
            SensorEnhancement {
                version: sensor_27.enhancement_version,
                iso: sensor_27.iso,
                fast: false,
                color_nr: 0.5,
                sharpening: 0.35,
                style: DcpStyle::Calibration,
                noise_prior: sensor_27.noise_prior,
            }
            .apply(&mut img_r8, None);

            let mut img_r9 = base_v27;
            set_v27_ablation(V27Ablation::Baseline);
            SensorEnhancement {
                version: sensor_27.enhancement_version,
                iso: sensor_27.iso,
                fast: false,
                color_nr: 0.5,
                sharpening: 0.35,
                style: DcpStyle::Calibration,
                noise_prior: sensor_27.noise_prior,
            }
            .apply(&mut img_r9, None);

            let (w, h) = (img_v26.width(), img_v26.height());
            let (x0, y0) = (w / 2 - 320, h / 2 - 320);
            if let Some(dir) = &out_dir {
                for (tag, im) in [("v26", &img_v26), ("r8", &img_r8), ("r9", &img_r9)] {
                    let src = im.as_rgb32f().unwrap();
                    let crop = image::RgbImage::from_fn(640, 640, |dx, dy| {
                        image::Rgb(basic_srgb_u8(src.get_pixel(x0 + dx, y0 + dy).0))
                    });
                    crop.save(dir.join(format!("{key}-{tag}.png"))).unwrap();
                }
            }
            println!(
                "REAL_PRIOR,{key},{model},{iso},{:.7},{:.6}",
                prior.read, prior.shot
            );
            count += 1;
        }
    }
    set_v27_ablation(V27Ablation::Baseline);
    assert_eq!(count, 34);
}
