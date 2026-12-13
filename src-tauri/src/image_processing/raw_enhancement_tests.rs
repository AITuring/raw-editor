use super::raw_enhance::{rgb_to_yc_only, yc_to_rgb};
use super::*;

fn rgb_fixture(width: u32, height: u32) -> Rgb32FImage {
    Rgb32FImage::from_fn(width, height, |x, y| {
        image::Rgb([
            (x * 7 + y * 3) as f32 / 128.0,
            (x * 5 + y * 11) as f32 / 192.0,
            (x * 13 + y * 2) as f32 / 224.0,
        ])
    })
}

#[test]
fn rgb32f_raw_enhancement_reuses_pixels_and_matches_converted_input() {
    let rgb = rgb_fixture(13, 11);
    let mut reused = DynamicImage::ImageRgb32F(rgb.clone());
    let original_allocation = reused.as_rgb32f().expect("RGB fixture").as_raw().as_ptr();
    let mut converted = DynamicImage::ImageRgba32F(DynamicImage::ImageRgb32F(rgb).to_rgba32f());

    remove_raw_artifacts_and_enhance(&mut reused, 2.0, 0.35);
    remove_raw_artifacts_and_enhance(&mut converted, 2.0, 0.35);

    let reused = reused.as_rgb32f().expect("enhanced RGB output");
    assert_eq!(reused.as_raw().as_ptr(), original_allocation);
    assert_eq!(
        reused.as_raw(),
        converted
            .as_rgb32f()
            .expect("converted enhancement output")
            .as_raw()
    );
}

#[test]
fn rgb32f_default_raw_display_transform_reuses_pixels() {
    let rgb = rgb_fixture(13, 11);
    let mut reused = DynamicImage::ImageRgb32F(rgb.clone());
    let original_allocation = reused.as_rgb32f().expect("RGB fixture").as_raw().as_ptr();
    let mut converted = DynamicImage::ImageRgba32F(DynamicImage::ImageRgb32F(rgb).to_rgba32f());

    apply_cpu_default_raw_processing(&mut reused);
    apply_cpu_default_raw_processing(&mut converted);

    let reused = reused.as_rgb32f().expect("display RGB output");
    assert_eq!(reused.as_raw().as_ptr(), original_allocation);
    assert_eq!(
        reused.as_raw(),
        converted
            .as_rgb32f()
            .expect("converted display output")
            .as_raw()
    );
}

#[test]
fn sensor_filter_preserves_luma_and_signed_highlight_range() {
    let mut image = Rgb32FImage::from_fn(31, 19, |x, y| {
        let l = if x < 15 { 0.1 } else { 1.35 };
        let noise = if (x + y) % 2 == 0 { 0.01 } else { -0.01 };
        image::Rgb([l + noise, l, l - noise])
    });
    let original = image.clone();
    enhance_sensor_rgb(&mut image, 0.5, 0., 6400, 5);
    for (a, b) in original.pixels().zip(image.pixels()) {
        let luma = |p: &image::Rgb<f32>| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        assert!((luma(a) - luma(b)).abs() < 1e-5);
    }
    let center = image.get_pixel(7, 7);
    assert!((center[0] - center[2]).abs() < 0.01);
    let mut constant = Rgb32FImage::from_pixel(7, 5, image::Rgb([-0.2, 1.3, 1.7]));
    let expected = constant.clone();
    enhance_sensor_rgb(&mut constant, 0.5, 0.35, 4000, 5);
    for (p, q) in constant.as_raw().iter().zip(expected.as_raw()) {
        assert!((p - q).abs() < 1e-5);
    }
}

#[test]
fn sensor_filter_respects_zero_and_equal_luma_color_edges() {
    let mut image = Rgb32FImage::from_fn(35, 12, |x, _| {
        image::Rgb(if x < 17 {
            [0.8, 0.0, 0.0]
        } else {
            [0.0, 0.8 * 0.299 / 0.587, 0.0]
        })
    });
    let original = image.clone();
    enhance_sensor_rgb(&mut image, 0., 0., 6400, 5);
    assert_eq!(image, original);
    enhance_sensor_rgb(&mut image, 0.5, 0., 6400, 5);
    for (p, q) in image.as_raw().iter().zip(original.as_raw()) {
        assert!((p - q).abs() < 0.002);
    }
}

#[test]
fn adaptive_luma_reduces_flat_noise_without_smearing_edges_or_shifting_color() {
    let src = Rgb32FImage::from_fn(33, 17, |x, y| {
        let l = if x < 16 { 0.025 } else { 1.3 };
        let v = l + if (x + y) % 2 == 0 { 0.003 } else { -0.003 };
        image::Rgb([v + 0.002, v, v - 0.002])
    });
    for iso in [0, 400, 6400] {
        let mut img = src.clone();
        enhance_sensor_rgb(&mut img, 0., 0., iso, 6);
        if iso <= 400 {
            assert_eq!(img, src);
            continue;
        }
        let a = img.get_pixel(6, 6);
        assert!((a[1] - 0.025).abs() < 0.0024);
        assert!((a[0] - a[2] - 0.004).abs() < 1e-6);
        for x in 15..17 {
            assert!((img.get_pixel(x, 8)[1] - src.get_pixel(x, 8)[1]).abs() < 1e-5);
        }
        let mut tiny = Rgb32FImage::from_pixel(1, 1, image::Rgb([0.; 3]));
        enhance_sensor_rgb(&mut tiny, 0.5, 0.35, iso, 6);
        assert_eq!(tiny.get_pixel(0, 0).0, [0.; 3]);
    }
}

#[test]
fn multiscale_chroma_removes_broad_color_bands_and_preserves_luminance() {
    let mut v6 = Rgb32FImage::from_fn(157, 95, |x, y| {
        let bias = if ((x / 16) + (y / 16)) % 2 == 0 {
            0.004
        } else {
            -0.004
        };
        let (r, g, b) = yc_to_rgb(0.10, -bias, bias);
        image::Rgb([r, g, b])
    });
    let mut v7 = v6.clone();
    enhance_sensor_rgb(&mut v6, 0.5, 0., 6400, 6);
    enhance_sensor_rgb(&mut v7, 0.5, 0., 6400, 7);
    let chroma = |image: &Rgb32FImage| image.pixels().map(|p| (p[0] - p[2]).abs()).sum::<f32>();
    assert!(chroma(&v7) < chroma(&v6) * 0.5);
    for p in v7.pixels() {
        let (y, _, _) = rgb_to_yc_only(p[0], p[1], p[2]);
        assert!((y - 0.1).abs() < 1e-5);
    }
}

#[test]
fn multiscale_chroma_preserves_equal_luma_strokes_and_respects_off() {
    for (w, h) in [(1, 1), (1, 17), (14, 1), (39, 19)] {
        let src = Rgb32FImage::from_fn(w, h, |x, _| {
            image::Rgb(if x == 13 {
                [0.8, 0., 0.]
            } else {
                [0., 0.8 * 0.299 / 0.587, 0.]
            })
        });
        for iso in [0, 400, 6400] {
            let mut img = src.clone();
            enhance_sensor_rgb(&mut img, 0., 0., iso, 7);
            assert_eq!(img, src);
            enhance_sensor_rgb(&mut img, 0.5, 0., iso, 7);
            for (a, b) in img.as_raw().iter().zip(src.as_raw()) {
                assert!((a - b).abs() < 0.002, "{a} vs {b} at ISO {iso}");
            }
        }
    }
}

#[test]
fn texture_protection_distinguishes_faint_strokes_from_isolated_noise() {
    for vertical in [true, false] {
        let src = Rgb32FImage::from_fn(41, 41, |x, y| {
            let on_line = if vertical { x == 11 } else { y == 11 };
            let l = if on_line || (x == 30 && y == 30) {
                0.054
            } else {
                0.04
            };
            image::Rgb([l; 3])
        });
        let mut v6 = src.clone();
        let mut v7 = src;
        enhance_sensor_rgb(&mut v6, 0., 0., 6400, 6);
        enhance_sensor_rgb(&mut v7, 0., 0., 6400, 7);
        assert!(v7.get_pixel(11, 11)[0] > v6.get_pixel(11, 11)[0] + 0.001);
        assert_eq!(v7.get_pixel(30, 30), v6.get_pixel(30, 30));
        assert!(v7.get_pixel(30, 30)[0] < 0.052);
    }
}

#[test]
fn v8_shapes_high_iso_luma_without_changing_flat_color_or_low_iso() {
    // Repeat a weak clump over 8 px, plus alternating sensor grain. Test
    // the actual RGB path with chroma NR and user sharpening disabled.
    let src = Rgb32FImage::from_fn(48, 48, |x, y| {
        let wave = |v: u32| (std::f32::consts::FRAC_PI_4 * v as f32).cos();
        let grain = if (x + y) % 2 == 0 { 0.001 } else { -0.001 };
        let l = 0.08 + grain + 0.002 * (wave(x) + wave(y));
        image::Rgb([l + 0.02, l, l - 0.01])
    });
    let run = |iso, version| {
        let mut img = src.clone();
        enhance_sensor_rgb(&mut img, 0., 0., iso, version);
        img
    };
    for iso in [0, 100, 400] {
        assert_eq!(run(iso, 8), src);
    }
    let old = run(6400, 7);
    let new = run(6400, 8);
    assert_eq!(run(6400, 8), new);
    let mut power = [[0_f64; 2]; 2];
    for (img, totals) in [&old, &new].into_iter().zip(&mut power) {
        for x in 8..40 {
            for y in 8..40 {
                let p = img.get_pixel(x, y);
                assert!((p[0] - p[1] - 0.02).abs() < 1e-6 && (p[1] - p[2] - 0.01).abs() < 1e-6);
                for (k, lag) in [1, 4].into_iter().enumerate() {
                    totals[k] += f64::from(p[1] - img.get_pixel(x + lag, y)[1]).powi(2);
                }
            }
        }
    }
    assert!(power[1][0] < power[0][0] && power[1][1] < power[0][1]);
    assert!(power[1][1] > 0.6 * power[0][1]);
    let mut constant = Rgb32FImage::from_pixel(12, 9, image::Rgb([0.13, 0.11, 0.06]));
    let expected = constant.clone();
    enhance_sensor_rgb(&mut constant, 0., 0., 6400, 8);
    for (a, b) in constant.as_raw().iter().zip(expected.as_raw()) {
        assert!((a - b).abs() < 1e-6);
    }
}

#[test]
fn v9_reduces_coarse_flat_grain_and_preserves_strokes() {
    let src = Rgb32FImage::from_fn(96, 64, |x, y| {
        let grain = 0.002 * (std::f32::consts::TAU * (x + y) as f32 / 14.).sin();
        let l = if x < 48 {
            0.05 + grain
        } else if x == 70 {
            0.063
        } else {
            0.05
        };
        image::Rgb([l + 0.01, l, l - 0.008])
    });
    let run = |version, iso| {
        let mut img = src.clone();
        enhance_sensor_rgb(&mut img, 0., 0.35, iso, version);
        img
    };
    let old = run(8, 6400);
    let new = run(9, 6400);
    assert_eq!(run(8, 400), run(9, 400));
    assert_eq!(new, run(9, 6400));
    let power = |img: &Rgb32FImage| {
        (10..38)
            .map(|x| (img.get_pixel(x, 24)[1] - 0.05).powi(2))
            .sum::<f32>()
    };
    assert!(power(&new) < power(&old));
    assert!(new.get_pixel(70, 24)[1] >= old.get_pixel(70, 24)[1]);
    for p in new.pixels() {
        assert!((p[0] - p[1] - 0.01).abs() < 1e-6 && (p[1] - p[2] - 0.008).abs() < 1e-6);
    }
}

#[test]
fn v10_supports_repeated_detail_without_sharpening_an_isolated_sample() {
    let input = Rgb32FImage::from_fn(65, 65, |x, y| {
        let value = if (x == 22 && y == 20) || x == 42 || y == 50 {
            0.062
        } else {
            0.05
        };
        image::Rgb([value + 0.01, value, value - 0.008])
    });
    let run = |version, iso, sharpen| {
        let mut pixels = input.clone();
        enhance_sensor_rgb(&mut pixels, 0., sharpen, iso, version);
        pixels
    };
    assert_eq!(run(9, 6400, 0.), run(10, 6400, 0.));
    assert_eq!(run(9, 400, 0.35), run(10, 400, 0.35));
    let old = run(9, 6400, 0.35);
    let new = run(10, 6400, 0.35);
    assert_eq!(new, run(10, 6400, 0.35));
    for y in 15..26 {
        for x in 17..28 {
            assert_eq!(new.get_pixel(x, y), old.get_pixel(x, y));
        }
    }
    for (x, y) in [(42, 30), (12, 50)] {
        let p = new.get_pixel(x, y);
        let delta = p[1] - old.get_pixel(x, y)[1];
        assert!(delta > 0.001 && delta < 0.006, "{delta}");
        assert!((p[0] - p[1] - 0.01).abs() < 1e-6 && (p[1] - p[2] - 0.008).abs() < 1e-6);
    }
}

#[test]
fn v11_wavelets_reduce_flat_noise_without_erasing_faint_strokes() {
    let mut seed = 13_u32;
    let input = Rgb32FImage::from_fn(128, 96, |x, y| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = ((seed >> 8) as f32 / 16777216. - 0.5) * 0.013;
        let value = if x < 60 {
            0.04 + noise
        } else if x == 84 || y == 48 {
            0.052
        } else {
            0.04
        };
        image::Rgb([value + 0.01, value, value - 0.004])
    });
    let run = |version, iso, sharp| {
        let mut pixels = input.clone();
        enhance_sensor_rgb(&mut pixels, 0., sharp, iso, version);
        pixels
    };
    for iso in [0, 400, 800] {
        assert_eq!(run(10, iso, 0.35), run(11, iso, 0.35));
    }
    let old = run(10, 6400, 0.35);
    let new = run(11, 6400, 0.35);
    let power = |v: &Rgb32FImage| {
        v.enumerate_pixels()
            .filter(|(x, y, _)| (8..52).contains(x) && (8..88).contains(y))
            .map(|(_, _, p)| (p[1] - 0.04).powi(2))
            .sum::<f32>()
    };
    assert!(power(&new) < 0.97 * power(&old));
    assert!(new.get_pixel(84, 23)[1] >= old.get_pixel(84, 23)[1]);
    assert!(new.get_pixel(106, 48)[1] >= old.get_pixel(106, 48)[1]);
    assert!(run(11, 6400, 0.).get_pixel(84, 23)[1] <= 0.052001);
    for p in new.pixels() {
        assert!((p[0] - p[1] - 0.01).abs() < 1e-6 && (p[1] - p[2] - 0.004).abs() < 1e-6);
    }
    for n in 1..=8 {
        let mut tiny = rgb_fixture(n, 9 - n);
        enhance_sensor_rgb(&mut tiny, 0.5, 0.35, 12800, 11);
        assert!(tiny.as_raw().iter().all(|v| v.is_finite()));
    }
}

#[test]
fn v12_reduces_shadow_error_and_preserves_low_contrast_texture() {
    // A known target distinguishes a recovered line from amplified noise.
    for background in [0.01_f32, 0.04, 0.12, 0.24] {
        for amplitude in [0., 0.005] {
            let target = |x: u32, y: u32| {
                background
                    + amplitude
                        * ((0.61 * x as f32 + 0.33 * y as f32).sin()
                            + 0.5 * (1.23 * x as f32).sin())
            };
            let mut seed = 13_u32;
            let input = Rgb32FImage::from_fn(256, 256, |x, y| {
                let mut n = 0.;
                for _ in 0..6 {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    n += (seed >> 8) as f32 / 16777216. - 0.5;
                }
                let sample = target(x, y) + n * (0.000008 + background * 0.0017).sqrt();
                image::Rgb([sample; 3])
            });
            let measure = |version| {
                let mut result = input.clone();
                enhance_sensor_rgb(&mut result, 0., 0.35, 6400, version);
                let (mut error, mut projection, mut energy) = (0., 0., 0.);
                for (x, y, p) in result.enumerate_pixels() {
                    let clean = target(x, y);
                    error += (p[1] - clean).powi(2);
                    projection += (clean - background) * (p[1] - background);
                    energy += (clean - background).powi(2);
                }
                ((error / 65536_f32).sqrt(), projection / energy.max(0.0001))
            };
            let old = measure(11);
            let new = measure(12);
            assert!(new.0 < old.0, "{background} {amplitude} {old:?} {new:?}");
            if amplitude > 0. {
                assert!((0.9..1.2).contains(&new.1));
            }
        }
    }
}

#[test]
fn v12_keeps_legacy_low_iso_color_and_zero_sharpening() {
    let input = Rgb32FImage::from_fn(41, 39, |x, y| {
        let v = if (18..=22).contains(&x) && (17..=21).contains(&y) {
            0.024
        } else {
            0.02
        };
        image::Rgb([v + 0.004, v, v - 0.002])
    });
    let run = |version, iso, sharpening| {
        let mut pixels = input.clone();
        enhance_sensor_rgb(&mut pixels, 0., sharpening, iso, version);
        pixels
    };
    for iso in [0, 800, 1250, 1600] {
        assert_eq!(run(11, iso, 0.35), run(12, iso, 0.35));
    }
    let old = run(11, 6400, 0.);
    let new = run(12, 6400, 0.);
    assert!(new.get_pixel(20, 19)[1] < old.get_pixel(20, 19)[1]);
    for p in new.pixels() {
        assert!((p[0] - p[1] - 0.004).abs() < 1e-6);
        assert!((p[1] - p[2] - 0.002).abs() < 1e-6);
    }
    for n in 1..=13 {
        let mut tiny = rgb_fixture(n, 14 - n);
        enhance_sensor_rgb(&mut tiny, 0.5, 0.35, 12800, 12);
        assert!(tiny.as_raw().iter().all(|v| v.is_finite()));
    }
}

#[test]
fn v13_matches_patches_without_importing_color_or_crossing_the_search_border() {
    for n in 1..=22 {
        let mut image = rgb_fixture(n, 23);
        enhance_sensor_rgb(&mut image, 0., 0.35, 6400, 13);
        assert!(image.as_raw().iter().all(|v| v.is_finite()));
    }
    let mut input = Rgb32FImage::from_fn(48, 48, |x, y| {
        let v = 0.02 + 0.00015 * ((x * 19 + y * 37) % 15) as f32;
        image::Rgb([v + 0.006, v, v - 0.003])
    });
    let mut old = input.clone();
    enhance_sensor_rgb(&mut old, 0., 0.35, 1600, 12);
    let mut low = input.clone();
    enhance_sensor_rgb(&mut low, 0., 0.35, 1600, 13);
    assert_eq!(low, old);
    enhance_sensor_rgb(&mut input, 0., 0.35, 6400, 13);
    for p in input.pixels() {
        assert!((p[0] - p[1] - 0.006).abs() < 1e-6 && (p[1] - p[2] - 0.003).abs() < 1e-6);
    }
}

// Independent or correlated noise with identical expected variance. The
// 5x5 moving sum of an independent field has 25 times its variance.
fn compare_texture(
    mut seed: u32,
    level: f32,
    period: f32,
    angle: f32,
    iso: u32,
    correlated: bool,
    baseline: u32,
) -> [(f32, f32); 2] {
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216. - 0.5
    };
    let field: Vec<f32> = (0..164 * 164).map(|_| random()).collect();
    let (sin, cos) = angle.to_radians().sin_cos();
    let pattern = |x: u32, y: u32| {
        0.004 * ((x as f32 * cos + y as f32 * sin) * std::f32::consts::TAU / period).sin()
    };
    let sigma = ((iso as f32 / 6400.) * (0.000004 + level * 0.00085)).sqrt();
    let input = Rgb32FImage::from_fn(160, 160, |x, y| {
        let mut sum = 0.;
        for dy in 0..5 {
            for dx in 0..5 {
                sum += field[((y + dy) * 164 + x + dx) as usize];
            }
        }
        let n = if correlated {
            0.6 * random() + 0.16 * sum
        } else {
            random()
        };
        image::Rgb([level + pattern(x, y) + n * sigma * 12f32.sqrt(); 3])
    });
    let measure = |version| {
        let mut image = input.clone();
        enhance_sensor_rgb(&mut image, 0., 0.35, iso, version);
        let (mut error, mut projection, mut power) = (0., 0., 0.);
        for y in 8..152 {
            for x in 8..152 {
                let v = image.get_pixel(x, y)[1] - level;
                let clean = pattern(x, y);
                error += (v - clean).powi(2);
                projection += clean * v;
                power += clean * clean;
            }
        }
        ((error / 20736_f32).sqrt(), projection / power)
    };
    [measure(baseline), measure(baseline + 1)]
}

#[test]
fn v13_noise_reduction_keeps_weak_directional_texture() {
    for correlated in [false, true] {
        let [old, new] = compare_texture(7799, 0.06, 9., 45., 6400, correlated, 12);
        assert!(new.0 < old.0, "{correlated} {old:?} {new:?}");
        assert!((0.9..1.1).contains(&(new.1 / old.1)));
    }
}

#[test]
#[ignore = "full V13 texture sweep, use --ignored --nocapture"]
fn v13_texture_sweep() {
    texture_sweep(12);
}

#[test]
#[ignore = "full V14 texture sweep, use --ignored --nocapture"]
fn v14_texture_sweep() {
    texture_sweep(13);
}

fn texture_sweep(baseline: u32) {
    for (seed, levels, periods, angles) in [
        (7799, [0.016, 0.06], [5., 9., 15.], [0., 22.5, 45., 90.]),
        (32531, [0.021, 0.075], [6., 11., 17.], [12., 35., 63., 125.]),
    ] {
        for correlated in [false, true] {
            let mut errors = Vec::new();
            for iso in [2000, 3200, 6400] {
                for level in levels {
                    for period in periods {
                        for angle in angles {
                            let [old, new] = compare_texture(
                                seed, level, period, angle, iso, correlated, baseline,
                            );
                            assert!((0.9..1.1).contains(&(new.1 / old.1)));
                            errors.push([old.0, new.0]);
                        }
                    }
                }
            }
            let count = errors.iter().filter(|pair| pair[1] < pair[0]).count();
            let median = [0, 1].map(|index| {
                errors.sort_unstable_by(|a, b| a[index].total_cmp(&b[index]));
                0.5 * (errors[35][index] + errors[36][index])
            });
            println!("seed={seed} correlated={correlated} improved={count}/72 RMSE={median:?}");
            assert!(median[1] < median[0] && count >= 65);
        }
    }
}

#[test]
fn v14_recovers_a_narrow_fringe_without_desaturating_a_purple_surface() {
    let render = |version, amount, wide, bright| {
        let mut img = Rgb32FImage::from_fn(17, 17, |x, _| {
            image::Rgb(if x < 8 {
                [bright; 3]
            } else if x == 8 || wide {
                [0.22, 0.045, 0.18]
            } else {
                [0.08, 0.065, 0.052]
            })
        });
        enhance_sensor_rgb(&mut img, amount, 0., 200, version);
        img
    };
    let narrow = render(14, 0.5, false, 1.);
    let old = render(13, 0.5, false, 1.);
    let a = old.get_pixel(8, 8);
    let b = narrow.get_pixel(8, 8);
    let luma = |p: &image::Rgb<f32>| rgb_to_yc_only(p[0], p[1], p[2]).0;
    assert!(a[2] - a[1] > 0.1 && b[0] > b[1] && b[2] < b[1]);
    assert!((luma(a) - luma(b)).abs() < 1e-6);
    for (amount, wide, bright) in [(0., false, 1.), (0.5, true, 1.), (0.5, false, 0.18)] {
        assert_eq!(
            render(14, amount, wide, bright),
            render(13, amount, wide, bright)
        );
    }
}

#[test]
fn v14_stays_in_bounds_and_leaves_low_iso_texture_alone() {
    for n in 1..=22 {
        let mut small = Rgb32FImage::from_fn(n, 23, |x, y| {
            image::Rgb(if (x + y) % 2 == 0 {
                [0.25, 0.05, 0.2]
            } else {
                [1.; 3]
            })
        });
        enhance_sensor_rgb(&mut small, 0.5, 0.35, 6400, 14);
        assert!(small.as_raw().iter().all(|x| x.is_finite()));
    }
    let mut old = rgb_fixture(32, 32);
    let mut new = old.clone();
    enhance_sensor_rgb(&mut old, 0., 0.35, 1600, 13);
    enhance_sensor_rgb(&mut new, 0., 0.35, 1600, 14);
    assert_eq!(old, new);
    for correlated in [true, false] {
        let [a, b] = compare_texture(7799, 0.06, 9., 45., 6400, correlated, 13);
        assert!(
            b.0 < a.0 && (0.9..1.1).contains(&(b.1 / a.1)),
            "{a:?} {b:?}"
        );
    }
}
