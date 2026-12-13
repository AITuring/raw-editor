use super::*;
use rawler::imgop::Dim2;

fn area(x: usize, y: usize, w: usize, h: usize) -> Rect {
    Rect::new(Point::new(x, y), Dim2::new(w, h))
}

#[test]
fn v16_keeps_measured_sites_and_has_no_cropped_strip_seams() {
    let stride = 42;
    let active = area(3, 1, 37, 151);
    let samples: Vec<f32> = (0..stride * 154)
        .map(|i| ((i * 7919 + i * i) % 173) as f32 / 125.)
        .collect();
    for pattern in [[0, 1, 1, 2], [1, 0, 2, 1], [1, 2, 0, 1], [2, 1, 1, 0]] {
        for iso in [100., 6400.] {
            let sensor = Mosaic {
                samples: &samples,
                stride,
                pattern,
                gains: [2.2, 1., 1.55],
                noise_scale: iso / 6400.,
            };
            let whole = sensor.interpolate_v16(active, active);
            // Each crop moves the strip boundaries across a different set of edges.
            for crop in [
                active,
                area(4, 4, 35, 135),
                area(7, 63, 29, 89),
                area(39, 151, 1, 1),
            ] {
                let part = sensor.interpolate_v16(active, crop);
                for (i, p) in part.data.iter().enumerate() {
                    let x = i % crop.d.w + crop.p.x;
                    let y = i / crop.d.w + crop.p.y;
                    let c = pattern[(y & 1) * 2 + (x & 1)];
                    assert_eq!(p[c], samples[y * stride + x]);
                    assert!(p.iter().all(|v| v.is_finite() && *v >= 0.));
                    assert_eq!(
                        p,
                        &whole.data[(y - active.p.y) * active.d.w + (x - active.p.x)]
                    );
                }
            }
        }
    }
}

#[test]
fn v16_reflects_tiny_borders_and_preserves_colored_highlights() {
    for (w, h) in [(2, 2), (2, 9), (5, 4), (18, 18), (13, 129)] {
        let frame = area(0, 0, w, h);
        let pattern = [1, 2, 0, 1];
        let rgb = [0.75, 1.34, 0.38];
        let values: Vec<_> = (0..w * h)
            .map(|i| rgb[pattern[(i / w % 2) * 2 + (i % w) % 2]])
            .collect();
        let sensor = Mosaic {
            samples: &values,
            stride: w,
            pattern,
            gains: [1.8, 1., 2.7],
            noise_scale: 0.125,
        };
        for p in sensor.interpolate_v16(frame, frame).data {
            assert!(
                p.iter()
                    .zip(rgb)
                    .all(|(channel, target)| (channel - target).abs() < 1e-5)
            );
        }
    }
}

// Hold the sampled values, white balance, crop and noise model constant.
// Color error here is the residual error in R-G and B-G, including on
// genuinely colored gratings; simply neutralizing colors cannot pass.
#[test]
fn v16_reduces_aliasing_on_neutral_warm_and_saturated_slanted_textures() {
    let w = 136;
    let frame = area(0, 0, w, w);
    let gains = [2., 1., 1.5];
    let pattern = [0, 1, 1, 2];
    for base in [
        [1., 1., 1.],
        [1.1, 0.92, 0.72],
        [1., 0.2, 0.12],
        [0.12, 0.2, 1.],
    ] {
        let mut error = [[0f64; 2]; 2];
        for frequency in [0.06, 0.12, 0.18, 0.24, 0.30, 0.36, 0.41] {
            for k in 0..=16 {
                let angle = std::f32::consts::PI * k as f32 / 32.;
                let signal: Vec<f32> = (0..w * w)
                    .map(|i| {
                        let u = (i % w) as f32 * angle.cos() + (i / w) as f32 * angle.sin();
                        0.45 + 0.34 * (std::f32::consts::TAU * frequency * u + 0.4).sin()
                    })
                    .collect();
                let samples: Vec<_> = signal
                    .iter()
                    .enumerate()
                    .map(|(i, &s)| {
                        let c = pattern[2 * (i / w % 2) + (i % w) % 2];
                        s * base[c] / gains[c]
                    })
                    .collect();
                let sensor = Mosaic {
                    samples: &samples,
                    stride: w,
                    pattern,
                    gains,
                    noise_scale: 100. / 6400.,
                };
                for (image, errors) in [
                    sensor.interpolate(frame, frame),
                    sensor.interpolate_v16(frame, frame),
                ]
                .iter()
                .zip(&mut error)
                {
                    for y in 8..w - 8 {
                        for x in 8..w - 8 {
                            let i = y * w + x;
                            let [r, g, b]: [f64; 3] = std::array::from_fn(|c| {
                                f64::from(image.data[i][c] * gains[c] - signal[i] * base[c])
                            });
                            errors[0] += (r * r + g * g + b * b) / 3.;
                            errors[1] += ((r - g).powi(2) + (b - g).powi(2)) / 2.;
                        }
                    }
                }
            }
        }
        let n = (7 * 17 * (w - 16).pow(2)) as f64;
        let [v15, v16] = error.map(|e| e.map(|v| (v / n).sqrt()));
        println!("slanted {base:?} RGB/chroma RMSE {v15:?} -> {v16:?}");
        for c in 0..2 {
            assert!(v16[c] < 0.92 * v15[c]);
        }
    }
}

#[test]
#[ignore = "needs 640px Camera Raw crops in RAW_EDITOR_ACR_PAIRS"]
fn v16_remosaic_camera_raw_crops() {
    use sha2::{Digest, Sha256};
    let root = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_ACR_PAIRS").unwrap());
    let w = 640usize;
    let frame = area(0, 0, w, w);
    let pattern = [0, 1, 1, 2];
    let lut: [f32; 256] = std::array::from_fn(|i| {
        let s = i as f64 / 255.;
        (if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }) as f32
    });
    let mut wins = [0; 2];
    let mut total = 0;
    for manifest in [
        include_str!("../../../../tests/acceptance/four-camera-raw.json"),
        include_str!("../../../../tests/acceptance/four-camera-extra-40.json"),
    ] {
        let data: serde_json::Value = serde_json::from_str(manifest).unwrap();
        for entry in data["samples"].as_array().unwrap() {
            let id = entry["id"].as_str().unwrap();
            let bytes = std::fs::read(root.join(format!("{id}-acr-detail.png"))).unwrap();
            let png = hex::encode(Sha256::digest(&bytes));
            let crop = image::load_from_memory(&bytes).unwrap().to_rgb8();
            assert_eq!(crop.dimensions(), (640, 640));
            let truth: Vec<_> = crop
                .pixels()
                .map(|p| p.0.map(|code| lut[code as usize]))
                .collect();
            let mut linear = Sha256::new();
            for value in truth.iter().flatten() {
                linear.update(value.to_le_bytes());
            }
            let input = hex::encode(linear.finalize());
            let samples: Vec<_> = truth
                .iter()
                .enumerate()
                .map(|(i, p)| p[pattern[2 * (i / w % 2) + (i % w) % 2]])
                .collect();
            let sensor = Mosaic {
                samples: &samples,
                stride: w,
                pattern,
                gains: [1.; 3],
                noise_scale: 100. / 6400.,
            };
            let score = |image: RgbF32| {
                let mut rgb = 0.;
                let mut chroma = 0.;
                for y in 24..w - 24 {
                    for x in 24..w - 24 {
                        let i = y * w + x;
                        let [r, g, b]: [f64; 3] = std::array::from_fn(|c| {
                            f64::from(image.data[i][c]) - f64::from(truth[i][c])
                        });
                        rgb += (r * r + g * g + b * b) / 3.;
                        chroma += ((r - g).powi(2) + (b - g).powi(2)) / 2.;
                    }
                }
                [rgb, chroma].map(|e| (e / ((w - 48) * (w - 48)) as f64).sqrt())
            };
            let old = score(sensor.interpolate(frame, frame));
            let new = score(sensor.interpolate_v16(frame, frame));
            for c in 0..2 {
                assert!(new[c].is_finite());
                wins[c] += usize::from(new[c] < old[c]);
            }
            total += 1;
            println!(
                "v16_remosaic,{id},{png},{input},{},{},{},{}",
                old[0], old[1], new[0], new[1]
            );
        }
    }
    assert_eq!(total, 104);
    assert!(wins.iter().all(|n| *n > total * 9 / 10), "{wins:?}");
}
