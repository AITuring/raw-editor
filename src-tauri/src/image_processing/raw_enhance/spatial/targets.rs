//! Isolate the final luminance pass. A clean step and a softened copy of
//! the same step should approach unit gain. The spot models a noise clump.
use super::super::bands::Guide;
use super::refine;
use image::{Rgb, Rgb32FImage};

fn distance(x: u32, y: u32) -> f32 {
    0.8 * (x as f32 - 31.) + 0.6 * (y as f32 - 31.)
}

#[derive(Clone, Copy)]
enum Target {
    Step,
    Faded,
    Spot,
    Ridge { sin: f32, cos: f32 },
}

#[derive(Clone, Copy, Default)]
struct Response {
    gain: f64,
    // Absolute error in units of the input amplitude. A gain near one
    // can hide a flattened center and over-sharpened shoulders.
    core: f64,
    flank: f64,
}

fn response(kind: Target, iso: u32, base: f32, width: f32, amplitude: f32) -> [Response; 2] {
    let mut responses = [Response::default(); 2];
    for sign in [-1., 1.] {
        let reference = Rgb32FImage::from_fn(63, 63, |x, y| {
            let horizontal = x as f32 - 31.;
            let vertical = y as f32 - 31.;
            let gaussian = |r2: f32| (-r2 / (2. * width * width)).exp();
            let shape = match kind {
                Target::Spot => gaussian(horizontal.powi(2) + vertical.powi(2)),
                Target::Ridge { sin, cos } => gaussian((horizontal * cos + vertical * sin).powi(2)),
                Target::Step | Target::Faded => 0.5 * (distance(x, y) / width).tanh(),
            };
            Rgb([(base + sign * amplitude * shape).max(0.); 3])
        });
        let src: Vec<_> = reference.pixels().map(|p| p[0]).collect();
        let mut input = reference.clone();
        if matches!(kind, Target::Faded) {
            for v in input.as_mut() {
                *v = base + 0.75 * (*v - base);
            }
        }
        let mut guide = Guide::new(&input, 32);
        for (response, version) in responses.iter_mut().zip([26, 27]) {
            let mut output = input.clone();
            refine(&mut output, &mut guide, &src, iso, 0.35, version, None);
            let mut dot = 0.;
            let mut energy = 0.;
            let mut errors = [0.; 2];
            let mut counts = [0; 2];
            for y in 21..42 {
                for x in 21..42 {
                    if matches!(kind, Target::Step | Target::Faded) && distance(x, y).abs() > 3. {
                        continue;
                    }
                    let v = f64::from(reference.get_pixel(x, y)[0] - base);
                    dot += v * f64::from(output.get_pixel(x, y)[0] - base);
                    energy += v * v;
                    if let Target::Ridge { sin, cos } = kind {
                        let normal = (x as f32 - 31.) * cos + (y as f32 - 31.) * sin;
                        let radius = normal.abs() / width;
                        if radius <= 2. {
                            let band = usize::from(radius > 0.5);
                            errors[band] += f64::from(
                                (output.get_pixel(x, y)[0] - reference.get_pixel(x, y)[0]).abs(),
                            );
                            counts[band] += 1;
                        }
                    }
                }
            }
            response.gain += 0.5 * dot / energy;
            if matches!(kind, Target::Ridge { .. }) {
                assert!(counts.iter().all(|&n| n > 0));
                let error =
                    |i: usize| 0.5 * errors[i] / (f64::from(counts[i]) * f64::from(amplitude));
                response.core += error(0);
                response.flank += error(1);
            }
        }
    }
    responses
}

#[test]
#[ignore = "sweep both polarities across 324 shadow targets and 540 matched ridges"]
fn v27_shadow_target_response() {
    let mut steps_improved = 0;
    let mut ridges_improved = 0;
    let mut cores_improved = 0;
    let mut flanks_improved = 0;
    let mut attenuated_error = [0_f64; 2];
    for iso in [2400, 4800, 9600] {
        for base in [0.012_f32, 0.032, 0.060] {
            // Fixed input scale for comparing revisions, independent of the
            // noise variance estimated inside the filter.
            let variance = (iso as f32 / 6400.)
                * (1. - 0.24 * (iso as f32 / 1600.).log2().min(1.))
                * (0.000004 + 0.00085 * base);
            for (kind, target) in [
                ("step", Target::Step),
                ("faded", Target::Faded),
                ("spot", Target::Spot),
            ] {
                for width in [1., 1.8, 2.6] {
                    for strength in [1., 2., 3., 4.] {
                        let [a, b] = response(target, iso, base, width, strength * variance.sqrt())
                            .map(|r| r.gain);
                        println!("ShadowTarget,{kind},{iso},{base},{width},{strength},{a},{b}");
                        assert!(a.is_finite() && b.is_finite() && b > 0.);
                        if kind == "spot" {
                            assert!(
                                b < a,
                                "isolated spot gained contrast at ISO {iso}, level {base}, width {width}, strength {strength}"
                            );
                            // Compare a line and a spot with the same Gaussian
                            // cross-section. Check fidelity separately so boosting
                            // every line cannot pass as improved separation.
                            for angle in [0_f32, 11.25, 22.5, 33.75, 45.] {
                                let (sin, cos) = angle.to_radians().sin_cos();
                                let [before, after] = response(
                                    Target::Ridge { sin, cos },
                                    iso,
                                    base,
                                    width,
                                    strength * variance.sqrt(),
                                );
                                let [old, new] = [before.gain, after.gain];
                                cores_improved += usize::from(after.core < before.core);
                                flanks_improved += usize::from(after.flank < before.flank);
                                println!(
                                    "ShadowProfile,{angle},{iso},{base},{width},{strength},{},{},{},{}",
                                    before.core, after.core, before.flank, after.flank
                                );
                                println!(
                                    "ShadowRidge,{angle},{iso},{base},{width},{strength},{old},{new}"
                                );
                                assert!(
                                    new - b > old - a,
                                    "line and spot separation at {angle} degrees, ISO {iso}, level {base}, width {width}, strength {strength}"
                                );
                                // Reducing overshoot on already strong lines can
                                // hide uniform losses on the attenuated subset.
                                if old < 1. {
                                    attenuated_error[0] += 1. - old;
                                    attenuated_error[1] += (1. - new).abs();
                                }
                                ridges_improved += usize::from((new - 1.).abs() < (old - 1.).abs());
                            }
                        } else if kind == "step" && (b - 1.).abs() < (a - 1.).abs() {
                            steps_improved += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(
        attenuated_error[1] < attenuated_error[0],
        "summed absolute error on attenuated lines (V26, V27): {attenuated_error:?}"
    );
    assert!(
        ridges_improved > 540 / 2,
        "ridges closer to target: {ridges_improved}/540"
    );
    assert!(
        cores_improved > 540 / 2 && flanks_improved > 540 / 2,
        "lower absolute errors on {cores_improved}/540 cores and {flanks_improved}/540 flanks"
    );
    assert!(
        steps_improved > 108 / 2,
        "clean steps closer to target: {steps_improved}/108"
    );
}

// Feed a known change into the last pass. Average quadrature phases to
// avoid rewarding an accidental alignment with the sample grid.
fn stripe_response(iso: u32, base: f32, angle: f32, period: f32, factor: f32) -> [f64; 2] {
    let (sin, cos) = angle.to_radians().sin_cos();
    let mut gains = [0.; 2];
    for phase in [0., std::f32::consts::FRAC_PI_2] {
        let reference = Rgb32FImage::from_fn(64, 64, |x, y| {
            let normal = (x as f32 - 31.5) * cos + (y as f32 - 31.5) * sin;
            let wave = (std::f32::consts::TAU * normal / period + phase).cos();
            Rgb([base * (1. + 0.15 * wave); 3])
        });
        let original: Vec<_> = reference.pixels().map(|p| p[0]).collect();
        let input = Rgb32FImage::from_fn(64, 64, |x, y| {
            Rgb([base + factor * (reference.get_pixel(x, y)[0] - base); 3])
        });
        let mut guide = Guide::new(&input, 32);
        for (gain, version) in gains.iter_mut().zip([26, 27]) {
            let mut output = input.clone();
            refine(&mut output, &mut guide, &original, iso, 0.35, version, None);
            let mut dot = 0.;
            let mut energy = 0.;
            for y in 16..48 {
                for x in 16..48 {
                    let v = f64::from(reference.get_pixel(x, y)[0] - base);
                    dot += v * f64::from(output.get_pixel(x, y)[0] - base);
                    energy += v * v;
                }
            }
            *gain += 0.5 * dot / energy;
        }
    }
    gains
}

#[test]
#[ignore = "sweep shadow stripes with known attenuation and amplification"]
fn v27_shadow_stripe_response() {
    for factor in [0.75, 1., 1.25] {
        let mut improved = 0;
        let mut count = 0;
        for iso in [2400, 4800, 9600] {
            for base in [0.012, 0.032, 0.060] {
                for angle in [0., 22.5, 45., 67.5] {
                    for period in [8., 12., 16.] {
                        let [old, new] = stripe_response(iso, base, angle, period, factor);
                        assert!(old.is_finite() && new.is_finite());
                        println!("ShadowStripe,{angle},{iso},{base},{period},{factor},{old},{new}");
                        improved += usize::from((new - 1.).abs() < (old - 1.).abs());
                        count += 1;
                    }
                }
            }
        }
        assert!(improved * 2 > count, "factor {factor}: {improved}/{count}");
    }
}
