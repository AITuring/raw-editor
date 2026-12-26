//! V8 full-resolution Bayer interpolation. Work in the sensor domain so the
//! highlight recovery stage can still distinguish individual clipped sites.
use super::*;
use rawler::{
    imgop::{Point, Rect},
    pixarray::RgbF32,
    rawimage::RawImageData,
};

pub(super) fn supports(raw: &RawImage) -> bool {
    raw.cpp == 1
        && raw.width.is_multiple_of(2)
        && raw.height.is_multiple_of(2)
        && matches!(&raw.photometric, RawPhotometricInterpretation::Cfa(c)
            if c.cfa.width == 2 && c.cfa.height == 2
            && matches!(c.cfa.name.as_str(), "RGGB" | "GRBG" | "GBRG" | "BGGR"))
}

mod denoise;
mod directional;
mod measurement;
mod neural;

pub(super) fn develop(
    raw: &mut RawImage,
    scale: f32,
    iso: u32,
    version: u32,
) -> Result<(
    RgbF32,
    Option<u32>,
    Option<crate::image_processing::SensorNoisePrior>,
)> {
    let full = Rect::new(Point::new(0, 0), raw.dim());
    let active = raw.active_area.unwrap_or(full).intersection(&full);
    let crop = raw
        .crop_area
        .map(|r| r.intersection(&active))
        .filter(|r| !r.is_empty())
        .unwrap_or(active);
    anyhow::ensure!(
        active.d.w >= 2 && active.d.h >= 2,
        "Invalid Bayer active area"
    );
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return Err(anyhow!("Missing Bayer pattern"));
    };
    // Keep full sensor coordinates, including the phase of odd active offsets.
    let pattern = std::array::from_fn(|i| config.cfa.color_at(i / 2, i % 2));
    let wb = raw.wb_coeffs;
    let gains = [wb[0] / wb[1], 1., wb[2] / wb[1]].map(|g| g.clamp(0.125, 8.));
    raw.apply_scaling()?;
    let RawImageData::Float(mosaic) = &mut raw.data else {
        return Err(anyhow!("Expected scaled Bayer samples"));
    };
    mosaic.par_iter_mut().for_each(|v| *v *= scale);
    let mut neural_version = None;
    let mut noise_prior = None;
    if version >= 11 && iso > 800 {
        let _stage = crate::export_timing::Stage::BayerDenoise.enter();
        let noise = denoise::Noise::new(&raw.make, &raw.model, iso);
        if version >= 17
            && let Some((ver, measured)) =
                neural::prefilter(mosaic, raw.width, active, pattern, noise, iso, version)
        {
            neural_version = Some(ver);
            noise_prior = Some(
                crate::image_processing::SensorNoisePrior::from_measured_cfa(
                    measured.read,
                    measured.shot,
                    iso,
                ),
            );
        }
        if neural_version.is_none() {
            denoise::prefilter(mosaic, raw.width, active, pattern, noise);
        }
    }
    let sensor = Mosaic {
        samples: mosaic,
        stride: raw.width,
        pattern,
        gains,
        noise_scale: iso.clamp(100, 12800) as f32 / 6400.,
    };
    let rgb = if version >= 16 {
        sensor.interpolate_v16(active, crop)
    } else {
        sensor.interpolate(active, crop)
    };
    Ok((rgb, neural_version, noise_prior))
}

struct Mosaic<'a> {
    samples: &'a [f32],
    stride: usize,
    pattern: [usize; 4],
    gains: [f32; 3],
    noise_scale: f32,
}

impl Mosaic<'_> {
    #[inline]
    fn color(&self, x: usize, y: usize) -> usize {
        self.pattern[(y & 1) * 2 + (x & 1)]
    }

    // Hamilton-Adams estimates along both axes. Weight by inverse gradient
    // energy, softening the decision at the sensor noise floor. Neighboring
    // same-color samples supply curvature only when it rises above noise.
    #[inline]
    fn green(&self, i: usize, color: usize, horizontal: usize, vertical: usize) -> f32 {
        let a = self.samples;
        let gain = self.gains[color];
        let center = a[i] * gain;
        let noise = self.noise_scale * (0.000004 + 0.00085 * center.clamp(0., 1.));
        let axis = |d: usize| {
            let (l, r) = (a[i - d], a[i + d]);
            let curvature = center - 0.5 * gain * (a[i - 2 * d] + a[i + 2 * d]);
            let contrast = (l - r).abs() + 2. * curvature.abs();
            let power = curvature * curvature;
            let estimate = 0.5 * (l + r + curvature * power / (power + 4. * noise));
            (estimate, contrast * contrast + 12. * noise)
        };
        let (h, dh) = axis(horizontal);
        let (v, dv) = axis(vertical);
        let green = (h * dv + v * dh) / (dh + dv);
        let neighbors = [
            a[i - horizontal],
            a[i + horizontal],
            a[i - vertical],
            a[i + vertical],
        ];
        let lo = neighbors.into_iter().fold(f32::INFINITY, f32::min);
        let hi = neighbors.into_iter().fold(f32::NEG_INFINITY, f32::max);
        let margin = 0.15 * (hi - lo);
        green.clamp((lo - margin).max(0.), (hi + margin).max(0.))
    }

    fn interpolate(&self, active: Rect, crop: Rect) -> RgbF32 {
        let (w, h) = (active.d.w, active.d.h);
        let origin = active.p.y * self.stride + active.p.x;
        let mut green = vec![0.; w * h];
        green.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, g) in row.iter_mut().enumerate() {
                let i = origin + y * self.stride + x;
                let channel = self.color(x + active.p.x, y + active.p.y);
                *g = if channel == 1 {
                    self.samples[i]
                } else if x >= 2 && x + 2 < w && y >= 2 && y + 2 < h {
                    self.green(i, channel, 1, self.stride)
                } else {
                    let (left, right) = adjacent(x, w);
                    let (up, down) = adjacent(y, h);
                    let a = &self.samples[origin..];
                    0.25 * (a[y * self.stride + left]
                        + a[y * self.stride + right]
                        + a[up * self.stride + x]
                        + a[down * self.stride + x])
                };
            }
        });
        let mut out = vec![[0.; 3]; crop.d.w * crop.d.h];
        let offset = crop.adapt(&active).p;
        let a = &self.samples[origin..];
        out.par_chunks_mut(crop.d.w)
            .enumerate()
            .for_each(|(cy, row)| {
                let y = cy + offset.y;
                let (up, down) = adjacent(y, h);
                for (cx, p) in row.iter_mut().enumerate() {
                    let x = cx + offset.x;
                    let (left, right) = adjacent(x, w);
                    let channel = self.color(cx + crop.p.x, cy + crop.p.y);
                    let g = green[y * w + x];
                    let floor = self.noise_scale * (0.00004 + 0.0085 * g.clamp(0., 1.));
                    // Transport color differences rather than absolute values.
                    // On an edge favor neighbors close to the center green.
                    let missing = |c: usize, points: &[(usize, usize)]| {
                        let mut sum = 0.;
                        let mut total = 0.;
                        for &(sx, sy) in points {
                            let diff = g - green[sy * w + sx];
                            let weight = 1. / (floor + diff * diff);
                            sum += weight * (a[sy * self.stride + sx] + diff / self.gains[c]);
                            total += weight;
                        }
                        (sum / total).max(0.)
                    };
                    p[1] = g;
                    if channel == 1 {
                        let along = self.color((cx + crop.p.x) ^ 1, cy + crop.p.y);
                        p[along] = missing(along, &[(left, y), (right, y)]);
                        p[2 - along] = missing(2 - along, &[(x, up), (x, down)]);
                    } else {
                        p[channel] = a[y * self.stride + x];
                        p[2 - channel] = missing(
                            2 - channel,
                            &[(left, up), (right, up), (left, down), (right, down)],
                        );
                    }
                }
            });
        RgbF32::new_with(out, crop.d.w, crop.d.h)
    }
}

// Reflect, never replicate: the adjacent site must have the opposite parity.
#[inline]
fn adjacent(x: usize, size: usize) -> (usize, usize) {
    (
        if x == 0 { 1 } else { x - 1 },
        if x + 1 == size { size - 2 } else { x + 1 },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawler::{
        cfa::{CFA, PlaneColor},
        imgop::{
            Dim2,
            sensor::bayer::{Demosaic, ppg::PPGDemosaic},
        },
        pixarray::PixF32,
    };

    #[test]
    fn preserves_bayer_sites_and_headroom_with_odd_active_and_crop_offsets() {
        let active = Rect::new(Point::new(1, 3), Dim2::new(15, 11));
        let crop = Rect::new(Point::new(4, 4), Dim2::new(11, 9));
        for phase in ["RGGB", "BGGR", "GRBG", "GBRG"] {
            let cfa = CFA::new(phase);
            let pattern = std::array::from_fn(|i| cfa.color_at(i / 2, i % 2));
            let rgb = [0.65, 1.3, 0.8];
            let mut samples: Vec<_> = (0..18 * 16)
                .map(|i| rgb[cfa.color_at(i / 18, i % 18)])
                .collect();
            for varying in [false, true] {
                if varying {
                    for (i, v) in samples.iter_mut().enumerate() {
                        *v *= (i % 13) as f32 / 10.;
                    }
                }
                let sensor = Mosaic {
                    samples: &samples,
                    stride: 18,
                    pattern,
                    gains: [2., 1., 1.625],
                    noise_scale: 1.,
                };
                for area in [active, crop] {
                    let result = sensor.interpolate(active, area);
                    for (i, p) in result.data.iter().enumerate() {
                        let x = area.p.x + i % area.d.w;
                        let y = area.p.y + i / area.d.w;
                        let c = cfa.color_at(y, x);
                        assert_eq!(p[c], samples[y * 18 + x]);
                        assert!(p.iter().all(|v| v.is_finite()));
                        if !varying {
                            assert!(p.iter().zip(rgb).all(|(v, t)| (v - t).abs() < 1e-5));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn neutral_slanted_gratings_reduce_reconstruction_error_and_false_color() {
        let w = 128;
        let cfa = CFA::new("RGGB");
        let mut errors = [[0_f64; 2]; 2];
        for angle in [
            0.0_f32,
            0.22,
            0.48,
            std::f32::consts::FRAC_PI_4,
            1.1,
            1.35,
            std::f32::consts::FRAC_PI_2,
        ] {
            for frequency in [0.08, 0.16, 0.24, 0.32] {
                let samples: Vec<_> = (0..w * w)
                    .map(|i| {
                        let u = (i % w) as f32 * angle.cos() + (i / w) as f32 * angle.sin();
                        0.5 + 0.35 * (u * frequency * std::f32::consts::TAU + 0.4).sin()
                    })
                    .collect();
                let pixels = PixF32::new_with(samples, w, w);
                let sensor = Mosaic {
                    samples: &pixels.data,
                    stride: w,
                    pattern: [0, 1, 1, 2],
                    gains: [1.; 3],
                    noise_scale: 100. / 6400.,
                };
                let old = PPGDemosaic::new().demosaic(
                    &pixels,
                    &cfa,
                    &PlaneColor::new("RGB"),
                    pixels.rect(),
                );
                let new = sensor.interpolate(pixels.rect(), pixels.rect());
                for (image, err) in [old, new].iter().zip(&mut errors) {
                    for y in 5..w - 5 {
                        for x in 5..w - 5 {
                            let i = y * w + x;
                            let [r, g, b] = image.data[i];
                            err[0] += image.data[i]
                                .iter()
                                .map(|v| f64::from(v - pixels.data[i]).powi(2))
                                .sum::<f64>()
                                / 3.;
                            err[1] += f64::from((r - g).powi(2) + (b - g).powi(2)) / 2.;
                        }
                    }
                }
            }
        }
        let rms = errors.map(|row| row.map(|v| (v / (28. * (w - 10).pow(2) as f64)).sqrt()));
        println!("RGB and chroma RMS, PPG vs V8: {rms:?}");
        assert!(rms[1][0] < rms[0][0]);
        assert!(rms[1][1] < rms[0][1]);
    }

    // Create a known RGB target from real textures. This isolates the
    // interpolator from matrix calibration, denoising and display curves.
    #[test]
    #[ignore = "requires Camera Raw 640px crops from scripts/four-camera-acr.py"]
    fn remosaic_reference_crops() {
        let dir = std::path::PathBuf::from(std::env::var_os("RAW_EDITOR_ACR_PAIRS").unwrap());
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/acceptance/four-camera-raw.json"
        ))
        .unwrap();
        let w = 320;
        let gains = [2., 1., 1.5];
        let cfa = CFA::new("RGGB");
        for s in manifest["samples"].as_array().unwrap() {
            let id = s["id"].as_str().unwrap();
            let crop = image::open(dir.join(format!("{id}-acr-detail.png")))
                .unwrap()
                .to_rgb8();
            assert_eq!(crop.dimensions(), (640, 640));
            // Linear-light 2x2 averages reduce existing grain before
            // sampling a simulated sensor with unequal channel gains.
            let target: Vec<[f32; 3]> = (0..w * w)
                .map(|i| {
                    let (x, y) = (2 * (i % w) as u32, 2 * (i / w) as u32);
                    std::array::from_fn(|c| {
                        [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
                            .iter()
                            .map(|&(a, b)| {
                                srgb_to_linear_channel(f32::from(crop.get_pixel(a, b)[c]) / 255.)
                            })
                            .sum::<f32>()
                            / 4.
                    })
                })
                .collect();
            let samples = target
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let c = cfa.color_at(i / w, i % w);
                    p[c] / gains[c]
                })
                .collect();
            let pixels = PixF32::new_with(samples, w, w);
            let sensor = Mosaic {
                samples: &pixels.data,
                stride: w,
                pattern: [0, 1, 1, 2],
                gains,
                noise_scale: 100. / 6400.,
            };
            let old =
                PPGDemosaic::new().demosaic(&pixels, &cfa, &PlaneColor::new("RGB"), pixels.rect());
            let new = sensor.interpolate(pixels.rect(), pixels.rect());
            let measure = |image: RgbF32| {
                let (mut rgb, mut chroma) = (0_f64, 0_f64);
                for y in 5..w - 5 {
                    for x in 5..w - 5 {
                        let i = y * w + x;
                        let [r, g, b]: [f64; 3] = std::array::from_fn(|c| {
                            f64::from(image.data[i][c] * gains[c] - target[i][c])
                        });
                        rgb += (r * r + g * g + b * b) / 3.;
                        chroma += ((r - g).powi(2) + (b - g).powi(2)) / 2.;
                    }
                }
                [rgb, chroma].map(|err| (err / (w - 10).pow(2) as f64).sqrt())
            };
            let [r0, c0] = measure(old);
            let [r1, c1] = measure(new);
            assert!([r0, c0, r1, c1].into_iter().all(f64::is_finite));
            println!("remosaic,{id},{r0},{c0},{r1},{c1}");
        }
    }
}

#[cfg(test)]
#[path = "bayer/directional_tests.rs"]
mod directional_tests;
