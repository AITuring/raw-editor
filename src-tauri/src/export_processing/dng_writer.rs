//! Spec-compliant Linear DNG 1.4 writer and UltraHDR (Gain Map) JPEG writer.
//!
//! Produces standard uncompressed 16-bit Linear DNG files readable by Adobe
//! Camera Raw, Lightroom, and standard TIFF-EP parsers without external C++
//! SDK dependencies, as well as Ultra HDR Gain Map JPEGs.

use crate::color_management::{srgb_to_linear_channel, srgb_v4_profile};
use image::DynamicImage;
use image::GenericImageView;
use image::GrayImage;
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;
use std::io::Write;

struct IfdEntry {
    tag: u16,
    ty: u16,
    count: u32,
    value_bytes: Vec<u8>,
}

#[inline]
pub(super) fn append_linear_rgb(bytes: &mut Vec<u8>, rgb: &[f32]) {
    debug_assert_eq!(rgb.len(), 3);
    for &c in rgb {
        let v = (c.clamp(0.0, 1.0) * 65535.0).round() as u16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
}

/// Already materialized images, e.g. mask exports and in-memory encoders.
pub(super) fn encode_linear_dng(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let (width, height) = image.dimensions();
    let mut bytes = linear_dng_header(width, height)?;
    bytes.reserve(width as usize * height as usize * 6);
    match image {
        DynamicImage::ImageRgb32F(buf) => {
            for p in buf.pixels() {
                append_linear_rgb(&mut bytes, &p.0);
            }
        }
        DynamicImage::ImageRgba32F(buf) => {
            for p in buf.pixels() {
                append_linear_rgb(&mut bytes, &p.0[..3]);
            }
        }
        DynamicImage::ImageRgb16(buf) => {
            for p in buf.pixels() {
                for c in p.0 {
                    let lin = srgb_to_linear_channel(f32::from(c) / 65535.0);
                    let v = (lin * 65535.0).round() as u16;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        _ => {
            let rgb8 = image.to_rgb8();
            for p in rgb8.pixels() {
                for c in p.0 {
                    let lin = srgb_to_linear_channel(f32::from(c) / 255.0);
                    let v = (lin * 65535.0).round() as u16;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    Ok(bytes)
}

/// Write a single uncompressed strip without staging the full RGB16 image.
pub(super) fn encode_streaming_linear_dng(
    output: &mut impl Write,
    width: u32,
    height: u32,
    render: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>,
) -> Result<(), String> {
    let header = linear_dng_header(width, height)?;
    output
        .write_all(&header)
        .map_err(|e| format!("Failed to write DNG header: {e}"))?;
    let mut rows = 0;
    render(&mut |row| {
        if rows >= height || row.len() != width as usize * 6 {
            return Err(format!("Invalid DNG RGB16 row at index {rows}"));
        }
        output
            .write_all(row)
            .map_err(|e| format!("Failed to write DNG row {rows}: {e}"))?;
        rows += 1;
        Ok(())
    })?;
    if rows != height {
        return Err(format!("Received {rows} of {height} DNG rows"));
    }
    Ok(())
}

fn linear_dng_header(width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("Cannot encode empty image as DNG".to_string());
    }
    let strip_byte_count_u32 = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(6))
        .ok_or_else(|| "Image exceeds 4GB classic DNG limit".to_string())?;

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
    pixel_offset
        .checked_add(strip_byte_count_u32)
        .ok_or_else(|| "Image and header exceed 4GB classic DNG limit".to_string())?;

    // Patch StripOffsets tag (273)
    for entry in &mut entries {
        if entry.tag == 273 {
            entry.value_bytes = pixel_offset.to_le_bytes().to_vec();
        }
    }

    let mut out = Vec::with_capacity(pixel_offset as usize);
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
    debug_assert_eq!(out.len(), pixel_offset as usize);

    Ok(out)
}

/// Encode the SDR rendition and its log-gain map as a two-image Ultra HDR JPEG.
pub(super) fn encode_hdr_gain_map_jpeg(
    image: &DynamicImage,
    gain: &GrayImage,
    jpeg_quality: u8,
    embed_color_profile: bool,
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    if image.width() == 0 || image.height() == 0 || gain.width() == 0 || gain.height() == 0 {
        return Err("Cannot encode an empty HDR rendition or gain map".to_string());
    }

    let mut base_jpeg = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut base_jpeg, jpeg_quality);
    if embed_color_profile {
        encoder
            .set_icc_profile(srgb_v4_profile().to_vec())
            .map_err(|error| error.to_string())?;
    }
    if let Some(exif) = exif {
        encoder
            .set_exif_metadata(exif.to_vec())
            .map_err(|error| error.to_string())?;
    }
    encoder
        .encode_image(&image.to_rgb8())
        .map_err(|error| error.to_string())?;

    let mut gain_jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut gain_jpeg, 90)
        .encode(
            gain.as_raw(),
            gain.width(),
            gain.height(),
            image::ExtendedColorType::L8,
        )
        .map_err(|error| error.to_string())?;

    // The shader stores four stops in [0, 255] with equal 1/64 offsets on both renditions.
    let gain_xmp = concat!(
        "http://ns.adobe.com/xap/1.0/\0",
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
        "<rdf:Description rdf:about=\"\" xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" ",
        "hdrgm:Version=\"1.0\" hdrgm:GainMapMin=\"0\" hdrgm:GainMapMax=\"4\" hdrgm:Gamma=\"1\" ",
        "hdrgm:OffsetSDR=\"0.015625\" hdrgm:OffsetHDR=\"0.015625\" ",
        "hdrgm:HDRCapacityMin=\"0\" hdrgm:HDRCapacityMax=\"4\" hdrgm:BaseRenditionIsHDR=\"False\"/>",
        "</rdf:RDF></x:xmpmeta>",
    );
    let mut gain_container = Vec::with_capacity(gain_jpeg.len() + gain_xmp.len() + 4);
    gain_container.extend_from_slice(&gain_jpeg[..2]);
    append_jpeg_segment(&mut gain_container, 0xE1, gain_xmp.as_bytes())?;
    gain_container.extend_from_slice(&gain_jpeg[2..]);

    let base_xmp = format!(
        concat!(
            "http://ns.adobe.com/xap/1.0/\0",
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
            "<rdf:Description rdf:about=\"\" ",
            "xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" ",
            "xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" ",
            "xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\" hdrgm:Version=\"1.0\">",
            "<Container:Directory><rdf:Seq>",
            "<rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"Primary\" Item:Mime=\"image/jpeg\"/></rdf:li>",
            "<rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"GainMap\" Item:Mime=\"image/jpeg\" Item:Length=\"{}\"/></rdf:li>",
            "</rdf:Seq></Container:Directory>",
            "</rdf:Description></rdf:RDF></x:xmpmeta>"
        ),
        gain_container.len()
    );

    let mut out = Vec::with_capacity(base_jpeg.len() + base_xmp.len() + 94 + gain_container.len());
    out.extend_from_slice(&base_jpeg[..2]);
    append_jpeg_segment(&mut out, 0xE1, base_xmp.as_bytes())?;
    let index = gain_map_mpf_index(out.len(), base_jpeg.len() - 2, gain_container.len())?;
    append_jpeg_segment(&mut out, 0xE2, &index)?;
    out.extend_from_slice(&base_jpeg[2..]);
    out.extend_from_slice(&gain_container);
    Ok(out)
}

fn append_jpeg_segment(out: &mut Vec<u8>, marker: u8, payload: &[u8]) -> Result<(), String> {
    let length = u16::try_from(payload.len() + 2)
        .map_err(|_| "Ultra HDR JPEG segment exceeds the marker limit".to_owned())?;
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

fn gain_map_mpf_index(
    marker_start: usize,
    base_remaining: usize,
    secondary_size: usize,
) -> Result<Vec<u8>, String> {
    const MP_ENTRIES_OFFSET: u32 = 50;
    const INDEX_PAYLOAD_SIZE: usize = 4 + MP_ENTRIES_OFFSET as usize + 32;
    let primary_size = marker_start + 4 + INDEX_PAYLOAD_SIZE + base_remaining;
    let tiff_start = marker_start + 8;
    let write_u32 = |out: &mut Vec<u8>, value: usize| {
        let value =
            u32::try_from(value).map_err(|_| "Ultra HDR JPEG exceeds MPF limits".to_owned())?;
        out.extend_from_slice(&value.to_be_bytes());
        Ok::<_, String>(())
    };

    let mut index = Vec::with_capacity(INDEX_PAYLOAD_SIZE);
    index.extend_from_slice(b"MPF\0MM\0\x2a\0\0\0\x08");
    index.extend_from_slice(&3u16.to_be_bytes());
    // MPF Version (UNDEFINED), Number of Images (LONG), MP Entry array (UNDEFINED).
    index.extend_from_slice(b"\xb0\0\0\x07\0\0\0\x040100");
    index.extend_from_slice(b"\xb0\x01\0\x04\0\0\0\x01\0\0\0\x02");
    index.extend_from_slice(b"\xb0\x02\0\x07\0\0\0\x20");
    index.extend_from_slice(&MP_ENTRIES_OFFSET.to_be_bytes());
    index.extend_from_slice(&0u32.to_be_bytes());
    index.extend_from_slice(&0x2003_0000u32.to_be_bytes());
    write_u32(&mut index, primary_size)?;
    index.extend_from_slice(&[0; 8]);
    index.extend_from_slice(&0u32.to_be_bytes());
    write_u32(&mut index, secondary_size)?;
    write_u32(&mut index, primary_size - tiff_start)?;
    index.extend_from_slice(&[0; 4]);
    debug_assert_eq!(index.len(), INDEX_PAYLOAD_SIZE);
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn dng_stream_matches_float_image_and_rejects_invalid_strips() {
        let pixels = image::Rgba32FImage::from_pixel(3, 2, image::Rgba([0.25, 1.2, -0.5, 0.4]));
        let encoded = encode_linear_dng(&DynamicImage::ImageRgba32F(pixels)).unwrap();
        let row = [0, 64, 255, 255, 0, 0].repeat(3);
        let mut streamed = vec![];
        encode_streaming_linear_dng(&mut streamed, 3, 2, |send| {
            send(&row)?;
            send(&row)
        })
        .unwrap();
        assert_eq!(streamed, encoded);
        for (w, h) in [(0, 1), (1, 0), (u32::MAX, 1), (u32::MAX / 6, 1)] {
            let mut output = vec![];
            assert!(encode_streaming_linear_dng(&mut output, w, h, |_| unreachable!()).is_err());
            assert!(output.is_empty());
        }
        for (count, length) in [(1, 18), (3, 18), (2, 17), (2, 19)] {
            let result = encode_streaming_linear_dng(&mut vec![], 3, 2, |send| {
                for _ in 0..count {
                    send(&vec![0; length])?;
                }
                Ok(())
            });
            assert!(result.is_err());
        }
        let err = encode_streaming_linear_dng(&mut vec![], 3, 2, |send| {
            send(&row)?;
            Err("cancelled".to_string())
        });
        assert_eq!(err.unwrap_err(), "cancelled");
    }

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
        let gain = GrayImage::from_fn(4, 4, |x, _| image::Luma([if x < 2 { 0 } else { 220 }]));
        let bytes =
            encode_hdr_gain_map_jpeg(&img, &gain, 90, true, None).expect("hdr jpeg should succeed");
        assert_eq!(&bytes[0..2], &[0xFF, 0xD8]);
        let mpf_offset = bytes.windows(4).position(|part| part == b"MPF\0").unwrap() + 4;
        let mp_entries = mpf_offset + 50;
        let read_u32 =
            |offset| u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let base_size = read_u32(mp_entries + 4);
        let gain_size = read_u32(mp_entries + 20);
        let gain_offset = mpf_offset + read_u32(mp_entries + 24);
        assert_eq!(base_size, gain_offset);
        assert_eq!(gain_offset + gain_size, bytes.len());
        let primary = &bytes[..base_size];
        let secondary = &bytes[gain_offset..];
        assert_eq!(
            image::load_from_memory(primary).unwrap().dimensions(),
            (8, 8)
        );
        assert!(
            secondary
                .windows(b"hdrgm:Gamma=\"1\"".len())
                .any(|part| part == b"hdrgm:Gamma=\"1\"")
        );
        let recovered_gain = image::load_from_memory(secondary).unwrap().into_luma8();
        assert_eq!(recovered_gain.dimensions(), (4, 4));
        assert!(recovered_gain.get_pixel(0, 0).0[0] < 8);
        assert!(recovered_gain.get_pixel(3, 0).0[0] > 210);
    }
}
