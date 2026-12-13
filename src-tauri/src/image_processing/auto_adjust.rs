//! Automatic adjustment analysis.
//!
//! Estimates tone and white balance independently from a downscaled image.

use image::DynamicImage;
use image::RgbImage;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;

use super::{apply_linear_to_srgb, downscale_f32_image};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AutoAdjustmentResults {
    pub exposure: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub shadows: f64,
    pub blacks: f64,
    pub whites: f64,
}

const ANALYSIS_MAX_DIM: u32 = 1024;

pub(super) fn auto_white_balance_for_image(
    image: &DynamicImage,
    is_raw: bool,
    version: u32,
) -> serde_json::Value {
    let preview = downscale_f32_image(image, ANALYSIS_MAX_DIM, ANALYSIS_MAX_DIM);
    let linear = if version >= 21 && !is_raw {
        let mut rgb = preview.to_rgb32f();
        rgb.as_mut()
            .iter_mut()
            .for_each(|v| *v = crate::color_management::srgb_to_linear_channel(*v));
        DynamicImage::ImageRgb32F(rgb)
    } else {
        preview
    };
    let (temperature, tint) = estimate_for_version(&linear.to_rgb8(), version);
    json!({ "temperature": temperature, "tint": tint })
}

pub fn perform_auto_analysis(image: &DynamicImage, is_raw: bool) -> AutoAdjustmentResults {
    const LUMA_R: f32 = 0.2126;
    const LUMA_G: f32 = 0.7152;
    const LUMA_B: f32 = 0.0722;

    const EXPOSURE_MIDPOINT: f64 = 128.0;
    const EXPOSURE_SCALE: f64 = 0.125;
    const WHITE_POINT_HARD_LIMIT: usize = 245;
    const HIGHLIGHT_LUMA_THRESHOLD: usize = 240;
    const CLIPPED_LUMA_THRESHOLD: usize = 250;
    const HIGHLIGHT_PERCENT_THRESHOLD: f64 = 0.02;
    const CLIPPED_PERCENT_THRESHOLD: f64 = 0.005;
    const EXPOSURE_CEILING: f64 = 250.0;

    const TARGET_RANGE: f64 = 220.0;
    const CONTRAST_SCALE: f64 = 10.0;
    const HIGHLIGHT_CONTRAST_REDUCE: f64 = 0.5;

    const SHADOW_LUMA_MAX: usize = 32;
    const SHADOW_PERCENT_THRESHOLD: f64 = 0.05;
    const SHADOW_BOOST_SCALE: f64 = 40.0;
    const SHADOW_MAX: f64 = 50.0;
    const HIGHLIGHT_BOOST_SCALE: f64 = 120.0;
    const HIGHLIGHT_MAX: f64 = 70.0;

    const MID_GRAY: f64 = 128.0;
    const BLACKS_SCALE: f64 = 0.5;
    const WHITES_SCALE: f64 = 0.2;
    const EXPOSURE_OUTPUT_SCALE: f64 = 20.0;

    let analysis_preview = downscale_f32_image(image, ANALYSIS_MAX_DIM, ANALYSIS_MAX_DIM);
    // Auto's histogram thresholds describe visible 8-bit tones. Encode the
    // linear RAW proxy into sRGB before binning and leave rendered sources as-is.
    // Extended highlights stay in the source and count as clipped in this SDR proxy.
    let analysis_preview = if is_raw {
        apply_linear_to_srgb(analysis_preview)
    } else {
        analysis_preview
    };
    let rgb_image = analysis_preview.to_rgb8();
    let total_pixels = (rgb_image.width() * rgb_image.height()) as f64;
    let mut luma_hist = vec![0u32; 256];
    for pixel in rgb_image.pixels() {
        let luma = LUMA_R * pixel[0] as f32 + LUMA_G * pixel[1] as f32 + LUMA_B * pixel[2] as f32;
        luma_hist[(luma.round() as usize).min(255)] += 1;
    }

    let percentile = |hist: &Vec<u32>, p: f64| -> usize {
        let target = (total_pixels * p).ceil() as u32;
        let mut cumulative = 0u32;
        for (i, &v) in hist.iter().enumerate() {
            cumulative += v;
            if cumulative >= target {
                return i;
            }
        }
        255
    };

    let p1 = percentile(&luma_hist, 0.01);
    let p50 = percentile(&luma_hist, 0.50);
    let p99 = percentile(&luma_hist, 0.99);

    let black_point = p1;
    let white_point = p99;
    let range = (white_point as f64 - black_point as f64).max(1.0);

    let highlight_percent =
        luma_hist[HIGHLIGHT_LUMA_THRESHOLD..256].iter().sum::<u32>() as f64 / total_pixels;
    let clipped_percent =
        luma_hist[CLIPPED_LUMA_THRESHOLD..256].iter().sum::<u32>() as f64 / total_pixels;

    let mut exposure = (EXPOSURE_MIDPOINT - p50 as f64) * EXPOSURE_SCALE;

    if white_point > WHITE_POINT_HARD_LIMIT
        || highlight_percent > HIGHLIGHT_PERCENT_THRESHOLD
        || clipped_percent > CLIPPED_PERCENT_THRESHOLD
    {
        exposure = exposure.min(0.0);
    }

    if white_point as f64 + exposure > EXPOSURE_CEILING {
        exposure = EXPOSURE_CEILING - white_point as f64;
    }

    let mut contrast = 0.0f64;
    if range < TARGET_RANGE {
        contrast = ((TARGET_RANGE / range) - 1.0) * CONTRAST_SCALE;
    }
    if highlight_percent > HIGHLIGHT_PERCENT_THRESHOLD {
        contrast *= HIGHLIGHT_CONTRAST_REDUCE;
    }

    let shadow_percent = luma_hist[0..SHADOW_LUMA_MAX].iter().sum::<u32>() as f64 / total_pixels;

    let mut shadows = 0.0f64;
    if shadow_percent > SHADOW_PERCENT_THRESHOLD {
        shadows = (shadow_percent * SHADOW_BOOST_SCALE).min(SHADOW_MAX);
    }

    let mut highlights = 0.0f64;
    if highlight_percent > HIGHLIGHT_PERCENT_THRESHOLD {
        highlights = -(highlight_percent * HIGHLIGHT_BOOST_SCALE).min(HIGHLIGHT_MAX);
    }

    let mut adjusted_luma_hist = vec![0u32; 256];
    for pixel in rgb_image.pixels() {
        let r = pixel[0] as f64;
        let g = pixel[1] as f64;
        let b = pixel[2] as f64;
        let mut luma = LUMA_R as f64 * r + LUMA_G as f64 * g + LUMA_B as f64 * b;
        luma += exposure;
        luma = (luma - MID_GRAY) * (1.0 + contrast / 100.0) + MID_GRAY;
        adjusted_luma_hist[luma.clamp(0.0, 255.0).round() as usize] += 1;
    }

    let adj_p1 = percentile(&adjusted_luma_hist, 0.01);
    let adj_p99 = percentile(&adjusted_luma_hist, 0.99);
    let blacks: f64 = -(adj_p1 as f64 * BLACKS_SCALE);
    let whites: f64 = (adj_p99 as f64 - 255.0) * WHITES_SCALE;

    AutoAdjustmentResults {
        exposure: ((exposure / EXPOSURE_OUTPUT_SCALE).clamp(-5.0, 5.0) * 100.0).round() / 100.0,
        contrast: contrast.clamp(-100.0, 100.0).round(),
        highlights: highlights.clamp(-100.0, 100.0).round(),
        shadows: shadows.clamp(-100.0, 100.0).round(),
        whites: whites.clamp(-100.0, 100.0).round(),
        blacks: blacks.clamp(-100.0, 100.0).round(),
    }
}

// Invert the shader's daylight chromaticity and Bradford white adaptation.
// The sampled chromaticity is the source white that the shader maps to D65.
pub(crate) fn white_balance_for_sample([r, g, b]: [f64; 3], version: u32) -> Option<[f64; 2]> {
    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let total = x + y + z;
    if !total.is_finite() || y < 0.002 || total <= 0.0 || r <= 0.0 || g <= 0.0 || b <= 0.0 {
        return None;
    }
    if (r.max(g).max(b) - r.min(g).min(b)) / r.max(g).max(b) < 0.001 {
        return Some([0.0, 0.0]);
    }
    let daylight_x = |mired: f64| {
        let inv_t = mired / 1.0e6;
        if mired >= 1.0e6 / 7000.0 {
            -4.6070e9 * inv_t.powi(3) + 2.9678e6 * inv_t.powi(2) + 99.11 * inv_t + 0.244063
        } else {
            -2.0064e9 * inv_t.powi(3) + 1.9018e6 * inv_t.powi(2) + 247.48 * inv_t + 0.237040
        }
    };
    let (mut low, mut high) = (40.0, 373.75154);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if daylight_x(middle) < x / total {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mired = (low + high) / 2.0;
    let white_x = daylight_x(mired);
    let white_y = -3.0 * white_x * white_x + 2.870 * white_x - 0.275;
    let warm = if version >= 21 && mired < 153.75154 {
        super::adjustment_parsing::WARM_SCALE
    } else {
        1.
    };
    Some([
        ((153.75154 - mired) / 55.0 * 25.0 / warm).clamp(-100.0, 100.0),
        ((y / total - white_y) / 0.11 * 100.0).clamp(-100.0, 100.0),
    ])
}

pub(crate) fn auto_tone(image: &DynamicImage, is_raw: bool, version: u32) -> serde_json::Value {
    let mut tone = perform_auto_analysis(image, is_raw);
    // Preserve the historical auto target, now expressed in real stops.
    if version >= 21 {
        tone.exposure = (tone.exposure / 0.8 * 100.).round() / 100.;
    }
    auto_results_to_json(&tone)
}

pub fn auto_results_to_json(results: &AutoAdjustmentResults) -> serde_json::Value {
    json!(results)
}

#[cfg(test)]
#[test]
fn auto_tone_writes_only_the_six_visible_tone_controls() {
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 32, |x, y| {
        image::Rgb([32 + x as u8, 18 + y as u8, 9])
    }));
    let payload = auto_results_to_json(&perform_auto_analysis(&image, false));
    let fields = payload.as_object().unwrap();
    assert_eq!(fields.len(), 6);
    for name in [
        "exposure",
        "contrast",
        "highlights",
        "shadows",
        "whites",
        "blacks",
    ] {
        assert!(fields[name].is_number(), "{name}");
    }
    assert_ne!(fields["exposure"], json!(0.0));
    let wb_payload = auto_white_balance_for_image(&image, false, 19);
    assert_eq!(wb_payload.as_object().unwrap().len(), 2);
    assert!(wb_payload["temperature"].is_number());
    assert!(wb_payload["tint"].is_number());
}

#[cfg(test)]
#[test]
fn auto_tone_uses_the_same_visible_bins_for_rendered_and_linear_raw_samples() {
    let rendered = DynamicImage::ImageRgb8(RgbImage::from_fn(189, 2, |x, _| {
        image::Rgb([32 + x as u8; 3])
    }));
    let linear = super::apply_srgb_to_linear(DynamicImage::ImageRgb32F(rendered.to_rgb32f()));
    let rendered_tone = auto_results_to_json(&perform_auto_analysis(&rendered, false));

    assert_eq!(
        rendered_tone,
        json!({
            "exposure": 0.01, "contrast": 2.0, "highlights": 0.0,
            "shadows": 0.0, "blacks": -16.0, "whites": -7.0
        })
    );
    assert_eq!(
        auto_results_to_json(&perform_auto_analysis(&linear, true)),
        rendered_tone
    );
}

pub(super) fn white_balance_multipliers(temperature: f64, tint: f64) -> (f64, f64, f64) {
    let normalized_temperature = temperature / 25.0;
    let normalized_tint = tint / 100.0;
    let temperature_rgb = (
        1.0 + normalized_temperature * 0.2,
        1.0 + normalized_temperature * 0.05,
        1.0 - normalized_temperature * 0.2,
    );
    let tint_rgb = (
        1.0 + normalized_tint * 0.25,
        1.0 - normalized_tint * 0.25,
        1.0 + normalized_tint * 0.25,
    );
    (
        temperature_rgb.0 * tint_rgb.0,
        temperature_rgb.1 * tint_rgb.1,
        temperature_rgb.2 * tint_rgb.2,
    )
}

#[cfg(test)]
pub(super) fn estimate_auto_white_balance(image: &RgbImage) -> (f64, f64) {
    estimate_for_version(image, 19)
}

fn estimate_for_version(image: &RgbImage, version: u32) -> (f64, f64) {
    const SATURATION_BINS: usize = 256;
    const MIN_LUMA: f64 = 0.08;
    const MAX_CHANNEL: f64 = 0.98;
    const MAX_NEUTRAL_SATURATION: f64 = 0.72;

    let mut saturation_histogram = [0usize; SATURATION_BINS];
    let mut eligible_pixels = 0usize;

    for pixel in image.pixels() {
        let r = pixel[0] as f64 / 255.0;
        let g = pixel[1] as f64 / 255.0;
        let b = pixel[2] as f64 / 255.0;
        let max_channel = r.max(g).max(b);
        let min_channel = r.min(g).min(b);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if luma < MIN_LUMA || max_channel > MAX_CHANNEL || min_channel <= 0.0 {
            continue;
        }

        let saturation = (max_channel - min_channel) / max_channel.max(1.0e-6);
        let bin = (saturation * (SATURATION_BINS - 1) as f64).round() as usize;
        saturation_histogram[bin.min(SATURATION_BINS - 1)] += 1;
        eligible_pixels += 1;
    }

    if eligible_pixels < 16 {
        return (0.0, 0.0);
    }

    let neutral_target = (eligible_pixels as f64 * 0.35).ceil() as usize;
    let mut neutral_count = 0usize;
    let mut saturation_threshold = MAX_NEUTRAL_SATURATION;
    for (bin, count) in saturation_histogram.iter().enumerate() {
        neutral_count += count;
        if neutral_count >= neutral_target {
            saturation_threshold =
                (bin as f64 / (SATURATION_BINS - 1) as f64).clamp(0.08, MAX_NEUTRAL_SATURATION);
            break;
        }
    }

    let mut red_ratio_log = 0.0f64;
    let mut blue_ratio_log = 0.0f64;
    let mut total_weight = 0.0f64;

    for pixel in image.pixels() {
        let r = pixel[0] as f64 / 255.0;
        let g = pixel[1] as f64 / 255.0;
        let b = pixel[2] as f64 / 255.0;
        let max_channel = r.max(g).max(b);
        let min_channel = r.min(g).min(b);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if luma < MIN_LUMA || max_channel > MAX_CHANNEL || min_channel <= 0.0 {
            continue;
        }

        let saturation = (max_channel - min_channel) / max_channel.max(1.0e-6);
        if saturation > saturation_threshold {
            continue;
        }

        let neutral_weight = (1.0 - saturation).powi(3);
        let exposure_weight = (luma / 0.6).clamp(0.2, 1.0);
        let weight = neutral_weight * exposure_weight;
        red_ratio_log += (g / r.max(1.0 / 255.0)).ln() * weight;
        blue_ratio_log += (g / b.max(1.0 / 255.0)).ln() * weight;
        total_weight += weight;
    }

    if total_weight <= 1.0e-6 {
        return (0.0, 0.0);
    }

    let target_red_log = (red_ratio_log / total_weight).clamp(-1.0, 1.0);
    let target_blue_log = (blue_ratio_log / total_weight).clamp(-1.0, 1.0);
    if version >= 21 {
        // The ratios describe the sampled illuminant in linear sRGB.
        let [t, tint] = white_balance_for_sample(
            [(-target_red_log).exp(), 1., (-target_blue_log).exp()],
            version,
        )
        .unwrap_or_default();
        return (t, tint);
    }
    let mut best_temperature = 0.0f64;
    let mut best_tint = 0.0f64;
    let mut best_score = f64::INFINITY;

    for temperature in -85..=85 {
        for tint in -85..=85 {
            let (red_gain, green_gain, blue_gain) =
                white_balance_multipliers(temperature as f64, tint as f64);
            let red_log = (red_gain / green_gain).ln();
            let blue_log = (blue_gain / green_gain).ln();
            let score = (red_log - target_red_log).powi(2) + (blue_log - target_blue_log).powi(2);
            if score < best_score {
                best_score = score;
                best_temperature = temperature as f64;
                best_tint = tint as f64;
            }
        }
    }

    (best_temperature, best_tint)
}

#[test]
fn v21_auto_and_picker_use_the_same_linear_white() {
    for rgb in [[89u8, 100, 151], [135, 117, 104], [109, 117, 116]] {
        let input = DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 32, image::Rgb(rgb)));
        let auto = auto_white_balance_for_image(&input, true, 21);
        let [temp, tint] = white_balance_for_sample(rgb.map(|x| x as f64 / 255.), 21).unwrap();
        assert!((auto["temperature"].as_f64().unwrap() - temp).abs() < 0.001);
        assert!((auto["tint"].as_f64().unwrap() - tint).abs() < 0.001);
        let legacy = auto_tone(&input, true, 19);
        let current = auto_tone(&input, true, 21);
        assert!(
            (legacy["exposure"].as_f64().unwrap() / 0.8 - current["exposure"].as_f64().unwrap())
                .abs()
                <= 0.00501
        );
    }
}
