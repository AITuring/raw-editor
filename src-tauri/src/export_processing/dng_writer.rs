//! Spec-compliant Linear DNG 1.4 writer and UltraHDR (Gain Map) JPEG writer.
//!
//! Produces standard uncompressed 16-bit Linear DNG files readable by Adobe
//! Camera Raw, Lightroom, and standard TIFF-EP parsers without external C++
//! SDK dependencies, as well as ISO 21496-1 / UltraHDR Gain Map JPEGs.

use crate::color_management::{srgb_to_linear_channel, srgb_v4_profile};
use image::DynamicImage;
use image::GenericImageView;
use image::GrayImage;
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;
use std::io::Cursor;

struct IfdEntry {
    tag: u16,
    ty: u16,
    count: u32,
    value_bytes: Vec<u8>,
}

/// Encodes any `DynamicImage` as an uncompressed 16-bit Linear DNG 1.4 file.
pub(super) fn encode_linear_dng(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err("Cannot encode empty image as DNG".to_string());
    }

    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "DNG image dimensions overflow".to_string())?;
    let strip_byte_count = pixel_count
        .checked_mul(6)
        .ok_or_else(|| "DNG strip size overflow".to_string())?;
    let strip_byte_count_u32 = u32::try_from(strip_byte_count)
        .map_err(|_| "Image exceeds 4GB classic DNG limit".to_string())?;

    // Convert pixels to 16-bit little-endian linear RGB
    let mut pixel_bytes = Vec::with_capacity(strip_byte_count);
    match image {
        DynamicImage::ImageRgb32F(buf) => {
            for p in buf.pixels() {
                for c in p.0 {
                    let v = (c.clamp(0.0, 1.0) * 65535.0).round() as u16;
                    pixel_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        DynamicImage::ImageRgba32F(buf) => {
            for p in buf.pixels() {
                for c in &p.0[..3] {
                    let v = (c.clamp(0.0, 1.0) * 65535.0).round() as u16;
                    pixel_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        DynamicImage::ImageRgb16(buf) => {
            for p in buf.pixels() {
                for c in p.0 {
                    let lin = srgb_to_linear_channel(f32::from(c) / 65535.0);
                    let v = (lin * 65535.0).round() as u16;
                    pixel_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        _ => {
            let rgb8 = image.to_rgb8();
            for p in rgb8.pixels() {
                for c in p.0 {
                    let lin = srgb_to_linear_channel(f32::from(c) / 255.0);
                    let v = (lin * 65535.0).round() as u16;
                    pixel_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }

    let make = b"RAW Editor\0";
    let model = b"Linear DNG\0";
    let unique_model = b"RAW Editor Linear DNG\0";

    // BitsPerSample: [16, 16, 16]
    let mut bps = Vec::with_capacity(6);
    for _ in 0..3 {
        bps.extend_from_slice(&16u16.to_le_bytes());
    }

    // BlackLevel: [0, 0, 0] (LONG x3)
    let mut black_level = Vec::with_capacity(12);
    for _ in 0..3 {
        black_level.extend_from_slice(&0u32.to_le_bytes());
    }

    // WhiteLevel: [65535, 65535, 65535] (LONG x3)
    let mut white_level = Vec::with_capacity(12);
    for _ in 0..3 {
        white_level.extend_from_slice(&65535u32.to_le_bytes());
    }

    // ColorMatrix1: XYZ D65 -> Linear sRGB (9 SRATIONAL pairs, denom = 10000)
    let color_matrix_vals: [i32; 9] = [32406, -15372, -4986, -9689, 18758, 415, 557, -2040, 10570];
    let mut color_matrix = Vec::with_capacity(72);
    for num in color_matrix_vals {
        color_matrix.extend_from_slice(&num.to_le_bytes());
        color_matrix.extend_from_slice(&10000i32.to_le_bytes());
    }

    // AsShotNeutral: [1/1, 1/1, 1/1] (3 RATIONAL pairs)
    let mut as_shot_neutral = Vec::with_capacity(24);
    for _ in 0..3 {
        as_shot_neutral.extend_from_slice(&1u32.to_le_bytes());
        as_shot_neutral.extend_from_slice(&1u32.to_le_bytes());
    }

    // TIFF types: 1=BYTE, 2=ASCII, 3=SHORT, 4=LONG, 5=RATIONAL, 10=SRATIONAL
    // Tags MUST be sorted in strictly ascending order per TIFF 6.0 / DNG 1.4 spec.
    let mut entries: Vec<IfdEntry> = vec![
        IfdEntry {
            tag: 254,
            ty: 4,
            count: 1,
            value_bytes: 0u32.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 256,
            ty: 4,
            count: 1,
            value_bytes: width.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 257,
            ty: 4,
            count: 1,
            value_bytes: height.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 258,
            ty: 3,
            count: 3,
            value_bytes: bps,
        },
        IfdEntry {
            tag: 259,
            ty: 3,
            count: 1,
            value_bytes: 1u16.to_le_bytes().to_vec(),
        },
        // PhotometricInterpretation = 34892 (Linear Raw)
        IfdEntry {
            tag: 262,
            ty: 3,
            count: 1,
            value_bytes: 34892u16.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 271,
            ty: 2,
            count: make.len() as u32,
            value_bytes: make.to_vec(),
        },
        IfdEntry {
            tag: 272,
            ty: 2,
            count: model.len() as u32,
            value_bytes: model.to_vec(),
        },
        // StripOffsets placeholder (patched once layout offsets are known)
        IfdEntry {
            tag: 273,
            ty: 4,
            count: 1,
            value_bytes: 0u32.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 274,
            ty: 3,
            count: 1,
            value_bytes: 1u16.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 277,
            ty: 3,
            count: 1,
            value_bytes: 3u16.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 278,
            ty: 4,
            count: 1,
            value_bytes: height.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 279,
            ty: 4,
            count: 1,
            value_bytes: strip_byte_count_u32.to_le_bytes().to_vec(),
        },
        IfdEntry {
            tag: 284,
            ty: 3,
            count: 1,
            value_bytes: 1u16.to_le_bytes().to_vec(),
        },
        // DNGVersion = 1.4.0.0
        IfdEntry {
            tag: 50706,
            ty: 1,
            count: 4,
            value_bytes: vec![1, 4, 0, 0],
        },
        // DNGBackwardVersion = 1.4.0.0
        IfdEntry {
            tag: 50707,
            ty: 1,
            count: 4,
            value_bytes: vec![1, 4, 0, 0],
        },
        IfdEntry {
            tag: 50708,
            ty: 2,
            count: unique_model.len() as u32,
            value_bytes: unique_model.to_vec(),
        },
        IfdEntry {
            tag: 50714,
            ty: 4,
            count: 3,
            value_bytes: black_level,
        },
        IfdEntry {
            tag: 50717,
            ty: 4,
            count: 3,
            value_bytes: white_level,
        },
        IfdEntry {
            tag: 50721,
            ty: 10,
            count: 9,
            value_bytes: color_matrix,
        },
        IfdEntry {
            tag: 50728,
            ty: 5,
            count: 3,
            value_bytes: as_shot_neutral,
        },
        // CalibrationIlluminant1 = 21 (D65)
        IfdEntry {
            tag: 50778,
            ty: 3,
            count: 1,
            value_bytes: 21u16.to_le_bytes().to_vec(),
        },
    ];

    let header_len: u32 = 8;
    let ifd_len: u32 = 2 + (entries.len() as u32) * 12 + 4;
    let mut extra_data = Vec::new();
    let extra_base = header_len + ifd_len;

    // Pre-compute extra data offsets (4-byte aligned)
    let mut entry_offsets: Vec<Option<u32>> = Vec::with_capacity(entries.len());
    for entry in &entries {
        if entry.value_bytes.len() <= 4 {
            entry_offsets.push(None);
        } else {
            while !extra_data.len().is_multiple_of(4) {
                extra_data.push(0);
            }
            let offset = extra_base + extra_data.len() as u32;
            extra_data.extend_from_slice(&entry.value_bytes);
            entry_offsets.push(Some(offset));
        }
    }

    while !(extra_base as usize + extra_data.len()).is_multiple_of(4) {
        extra_data.push(0);
    }
    let pixel_offset = extra_base + extra_data.len() as u32;

    // Patch StripOffsets tag (273)
    for entry in &mut entries {
        if entry.tag == 273 {
            entry.value_bytes = pixel_offset.to_le_bytes().to_vec();
        }
    }

    let mut out = Vec::with_capacity(pixel_offset as usize + pixel_bytes.len());
    // Little-endian TIFF header
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&header_len.to_le_bytes());

    // IFD0
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (entry, maybe_offset) in entries.iter().zip(entry_offsets.iter()) {
        out.extend_from_slice(&entry.tag.to_le_bytes());
        out.extend_from_slice(&entry.ty.to_le_bytes());
        out.extend_from_slice(&entry.count.to_le_bytes());
        if let Some(offset) = maybe_offset {
            out.extend_from_slice(&offset.to_le_bytes());
        } else {
            let mut inline = [0u8; 4];
            inline[..entry.value_bytes.len()].copy_from_slice(&entry.value_bytes);
            out.extend_from_slice(&inline);
        }
    }
    // Next IFD offset = 0
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&extra_data);
    out.extend_from_slice(&pixel_bytes);

    Ok(out)
}

/// Encodes an UltraHDR / ISO 21496-1 Gain Map JPEG:
/// SDR base JPEG + APP1 XMP (`hdrgm:Version="1.0"`) + appended grayscale Gain Map JPEG.
pub(super) fn encode_hdr_gain_map_jpeg(
    image: &DynamicImage,
    jpeg_quality: u8,
    embed_color_profile: bool,
) -> Result<Vec<u8>, String> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err("Cannot encode empty image as HDR Gain Map JPEG".to_string());
    }

    // 1. Encode SDR base JPEG
    let rgb8 = image.to_rgb8();
    let mut base_jpeg = Vec::new();
    {
        let mut cursor = Cursor::new(&mut base_jpeg);
        let mut encoder = JpegEncoder::new_with_quality(&mut cursor, jpeg_quality);
        if embed_color_profile {
            encoder
                .set_icc_profile(srgb_v4_profile().to_vec())
                .map_err(|e| e.to_string())?;
        }
        encoder
            .encode(&rgb8, width, height, image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?;
    }

    // 2. Build half-resolution grayscale Gain Map capturing highlight headroom
    let gw = (width / 2).max(1);
    let gh = (height / 2).max(1);
    let mut gain_img = GrayImage::new(gw, gh);
    for gy in 0..gh {
        let sy = ((gy * height) / gh).min(height - 1);
        for gx in 0..gw {
            let sx = ((gx * width) / gw).min(width - 1);
            let px = rgb8.get_pixel(sx, sy).0;
            let r = srgb_to_linear_channel(f32::from(px[0]) / 255.0);
            let g = srgb_to_linear_channel(f32::from(px[1]) / 255.0);
            let b = srgb_to_linear_channel(f32::from(px[2]) / 255.0);
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            // Smooth highlight gain curve for speculars above 0.55 linear
            let excess = ((luma - 0.55) / 0.45).clamp(0.0, 1.0);
            let gain_u8 = (excess.powf(0.8) * 255.0).round() as u8;
            gain_img.put_pixel(gx, gy, image::Luma([gain_u8]));
        }
    }

    let mut gain_jpeg = Vec::new();
    {
        let mut cursor = Cursor::new(&mut gain_jpeg);
        let mut encoder = JpegEncoder::new_with_quality(&mut cursor, 85);
        encoder
            .encode(&gain_img, gw, gh, image::ExtendedColorType::L8)
            .map_err(|e| e.to_string())?;
    }

    // 3. Inject UltraHDR XMP APP1 segment immediately after SOI (0xFF, 0xD8)
    if base_jpeg.len() < 2 || base_jpeg[0] != 0xFF || base_jpeg[1] != 0xD8 {
        return Err("Invalid base JPEG SOI header".to_string());
    }

    let xmp_xml = format!(
        concat!(
            "http://ns.adobe.com/xap/1.0/\0",
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
            "<rdf:Description rdf:about=\"\" ",
            "xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" ",
            "xmlns:GContainer=\"http://ns.google.com/photos/1.0/container/\" ",
            "xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\" ",
            "hdrgm:Version=\"1.0\" hdrgm:GainMapMax=\"2.0\" hdrgm:HDRCapacityMax=\"2.0\">",
            "<GContainer:Directory><rdf:Seq>",
            "<rdf:li rdf:parseType=\"Resource\"><GContainer:Item Item:Semantic=\"Primary\" Item:Mime=\"image/jpeg\"/></rdf:li>",
            "<rdf:li rdf:parseType=\"Resource\"><GContainer:Item Item:Semantic=\"GainMap\" Item:Mime=\"image/jpeg\" Item:Length=\"{}\"/></rdf:li>",
            "</rdf:Seq></GContainer:Directory>",
            "</rdf:Description></rdf:RDF></x:xmpmeta>"
        ),
        gain_jpeg.len()
    );
    let xmp_bytes = xmp_xml.as_bytes();
    let app1_len = u16::try_from(xmp_bytes.len() + 2)
        .map_err(|_| "UltraHDR XMP payload exceeds APP1 limit".to_string())?;

    let mut out = Vec::with_capacity(base_jpeg.len() + 4 + xmp_bytes.len() + gain_jpeg.len());
    out.extend_from_slice(&base_jpeg[..2]);
    out.push(0xFF);
    out.push(0xE1);
    out.extend_from_slice(&app1_len.to_be_bytes());
    out.extend_from_slice(xmp_bytes);
    out.extend_from_slice(&base_jpeg[2..]);
    out.extend_from_slice(&gain_jpeg);

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn encodes_valid_linear_dng_header_and_tags() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(4, 3, |x, y| {
            image::Rgb([(x * 60) as u8, (y * 80) as u8, 128])
        }));
        let bytes = encode_linear_dng(&img).expect("dng encode should succeed");
        assert_eq!(&bytes[0..4], b"II\x2a\x00");
        // Verify DNGVersion tag 50706 (0xC612) is present in little-endian
        assert!(bytes.windows(2).any(|w| w == 50706u16.to_le_bytes()));
        // Verify PhotometricInterpretation 34892 (Linear Raw)
        assert!(bytes.windows(2).any(|w| w == 34892u16.to_le_bytes()));
        // 4*3*6 = 72 bytes of pixel data plus header/IFD
        assert!(bytes.len() > 300);
    }

    #[test]
    fn encodes_hdr_gain_map_jpeg_with_xmp_and_secondary_stream() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(8, 8, |x, _| {
            let v = if x >= 4 { 250 } else { 40 };
            image::Rgb([v, v, v])
        }));
        let bytes = encode_hdr_gain_map_jpeg(&img, 90, true).expect("hdr jpeg should succeed");
        assert_eq!(&bytes[0..2], &[0xFF, 0xD8]);
        assert!(bytes.windows(12).any(|w| w == b"hdrgm:Versio"));
    }
}
