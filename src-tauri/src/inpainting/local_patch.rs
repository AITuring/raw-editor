//! Image samples and cropped patch encoding shared by the local brush repairs.

use base64::{Engine as _, engine::general_purpose};
use image::{DynamicImage, GenericImageView, GrayImage, ImageEncoder, RgbImage};
use serde_json::Value;

use crate::color_management::linear_to_srgb_channel;

pub(super) type Color = [f32; 3];

pub(super) struct Patch {
    pub(super) origin: (u32, u32),
    pub(super) color: RgbImage,
    pub(super) mask: GrayImage,
}

pub(super) struct Source<'a> {
    pub(super) image: &'a DynamicImage,
    pub(super) is_raw: bool,
}

impl Source<'_> {
    pub(super) fn pixel(&self, x: u32, y: u32) -> Color {
        if self.is_raw {
            let linear_rgb = match self.image {
                DynamicImage::ImageRgb32F(image) => Some(image.get_pixel(x, y).0),
                DynamicImage::ImageRgba32F(image) => {
                    let [r, g, b, _] = image.get_pixel(x, y).0;
                    Some([r, g, b])
                }
                _ => None,
            };
            if let Some(rgb) = linear_rgb {
                return rgb.map(|value| 255.0 * linear_to_srgb_channel(value));
            }
        }
        let [r, g, b, _] = self.image.get_pixel(x, y).0;
        [r as f32, g as f32, b as f32]
    }
}

pub(super) fn nonzero_bounds(mask: &GrayImage) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (mask.width(), mask.height(), 0, 0);
    for (y, row) in mask
        .as_raw()
        .chunks_exact(mask.width() as usize)
        .enumerate()
    {
        if let Some(first) = row.iter().position(|&alpha| alpha != 0) {
            let end = row.iter().rposition(|&alpha| alpha != 0).unwrap_or(first) + 1;
            (x0, y0, x1, y1) = (
                x0.min(first as u32),
                y0.min(y as u32),
                x1.max(end as u32),
                y as u32 + 1,
            );
        }
    }
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

pub(super) fn encode_patch(patch: Patch, is_raw: bool) -> Result<Value, String> {
    let encode = |pixels: &[u8], color_type: image::ExtendedColorType| {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(pixels, patch.mask.width(), patch.mask.height(), color_type)
            .map_err(|err| err.to_string())?;
        Ok::<String, String>(general_purpose::STANDARD.encode(bytes))
    };
    Ok(serde_json::json!({
        "color": encode(patch.color.as_raw(), image::ExtendedColorType::Rgb8)?,
        "mask": encode(patch.mask.as_raw(), image::ExtendedColorType::L8)?,
        "offsetX": patch.origin.0,
        "offsetY": patch.origin.1,
        "width": patch.mask.width(),
        "height": patch.mask.height(),
        "isSrgbEncoded": is_raw,
    }))
}
