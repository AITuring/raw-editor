//! Linear, straight-alpha RGBA32F from the GPU to the final quantizer.
//! Only the resize filter, sharpening window and watermark need storage beyond a row.
use std::collections::VecDeque;
use zenresize::{Filter, PixelDescriptor, ResizeConfig, StreamingResize};

use super::{
    WatermarkSettings,
    watermark::{load_watermark_image, watermark_layout},
};
use crate::color_management::{OutputColorSpace, srgb_to_linear_channel};

struct Mark {
    premultiplied: image::Rgba32FImage,
    x: i64,
    y: i64,
}

impl Mark {
    fn new((w, h): (u32, u32), settings: &WatermarkSettings) -> Result<Option<Self>, String> {
        let mut image = load_watermark_image(&settings.path)?.into_rgba32f();
        let Some((mw, mh, x, y)) = watermark_layout(w, h, image.width(), image.height(), settings)
        else {
            return Ok(None);
        };
        let opacity = (settings.opacity / 100.).clamp(0., 1.);
        for p in image.pixels_mut() {
            let a = p[3] * opacity;
            for c in &mut p.0[..3] {
                *c = srgb_to_linear_channel(*c) * a;
            }
            p[3] = a;
        }
        let premultiplied =
            image::imageops::resize(&image, mw, mh, image::imageops::FilterType::Lanczos3);
        Ok(Some(Self {
            premultiplied,
            x,
            y,
        }))
    }

    fn blend(&self, row: &mut [f32], y: u32) {
        let my = y as i64 - self.y;
        if !(0..self.premultiplied.height() as i64).contains(&my) {
            return;
        }
        let start = self.x.max(0);
        let end = (self.x + self.premultiplied.width() as i64).min((row.len() / 4) as i64);
        for x in start..end {
            let mark = self.premultiplied.get_pixel((x - self.x) as u32, my as u32);
            if mark[3] <= 0.0 {
                continue;
            }
            let dst = &mut row[x as usize * 4..][..4];
            let weight = dst[3].clamp(0., 1.) * (1. - mark[3]);
            let alpha = weight + mark[3];
            for c in 0..3 {
                dst[c] = (mark[c].min(mark[3]) + dst[c] * weight) / alpha;
            }
            dst[3] = alpha;
        }
    }
}

// A separable Gaussian on premultiplied samples avoids color fringes at
// transparent boundaries. The original straight alpha is never sharpened.
struct Sharpen {
    weights: Vec<f32>,
    rows: VecDeque<(Vec<f32>, Vec<f32>)>,
    first: usize,
    next: usize,
}

impl Sharpen {
    fn new(sigma: f32) -> Self {
        let radius = (3. * sigma).ceil() as i32;
        let weights = (-radius..=radius)
            .map(|x| (-0.5 * (x as f32 / sigma).powi(2)).exp())
            .collect();
        Self {
            weights,
            rows: VecDeque::new(),
            first: 0,
            next: 0,
        }
    }

    fn push(&mut self, row: &[f32]) {
        let radius = self.weights.len() / 2;
        let mut horizontal = vec![0.; row.len()];
        let width = row.len() / 4;
        for (x, out) in horizontal.chunks_exact_mut(4).enumerate() {
            for (k, w) in self.weights.iter().enumerate() {
                let index = (x + k).saturating_sub(radius).min(width - 1) * 4;
                let p = &row[index..index + 4];
                let weight = w * p[3].clamp(0., 1.);
                for c in 0..3 {
                    out[c] += p[c] * weight;
                }
                out[3] += weight;
            }
        }
        self.rows.push_back((row.to_vec(), horizontal));
    }

    fn drain(
        &mut self,
        finish: bool,
        emit: &mut impl FnMut(&[f32]) -> Result<(), String>,
    ) -> Result<(), String> {
        let radius = self.weights.len() / 2;
        let end = self.first + self.rows.len();
        while self.next < end && (finish || self.next + radius < end) {
            let index = self.next - self.first;
            let mut out = std::mem::take(&mut self.rows[index].0);
            for (x, p) in out.chunks_exact_mut(4).enumerate() {
                if p[3] <= 0. {
                    continue;
                }
                let mut sum = [0.; 4];
                for (k, w) in self.weights.iter().enumerate() {
                    let y = (index + k).saturating_sub(radius).min(self.rows.len() - 1);
                    let q = &self.rows[y].1[x * 4..][..4];
                    for c in 0..4 {
                        sum[c] += q[c] * w;
                    }
                }
                if sum[3] > 1e-7 {
                    for c in 0..3 {
                        let delta = p[c] - sum[c] / sum[3];
                        if delta.abs() > 2. / 255. {
                            p[c] += delta;
                        }
                    }
                }
            }
            emit(&out)?;
            self.next += 1;
            if self.next - self.first > radius {
                self.rows.pop_front();
                self.first += 1;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum FloatRowFormat {
    EncodedRgba(OutputColorSpace, u8),
    // The edited SDR image is already linear-light sRGB at GPU readback.
    // DNG stores these three channels directly, little-endian, without alpha.
    LinearDng,
}

pub(super) fn transform_float_rows(
    source: (u32, u32),
    target: (u32, u32),
    watermark: Option<&WatermarkSettings>,
    sigma: f32,
    format: FloatRowFormat,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    render: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>,
) -> Result<(), String> {
    let (sw, sh) = source;
    let (tw, th) = target;
    if [sw, sh, tw, th].contains(&0) {
        return Err("Invalid float export dimensions".into());
    }
    let bytes_per_pixel = match format {
        FloatRowFormat::EncodedRgba(_, 8) => 4,
        FloatRowFormat::EncodedRgba(_, 16) => 8,
        FloatRowFormat::EncodedRgba(..) => return Err("Invalid float export depth".into()),
        FloatRowFormat::LinearDng => 6,
    };
    let mark = watermark
        .map(|m| Mark::new(target, m))
        .transpose()?
        .flatten();
    let mut work = Vec::new();
    let mut bytes = Vec::with_capacity(tw as usize * bytes_per_pixel);
    let mut written = 0;
    let mut emit = |row: &[f32]| {
        if row.len() != tw as usize * 4 || written >= th {
            return Err("Invalid float export output row".into());
        }
        let samples = if let Some(m) = &mark {
            work.clear();
            work.extend_from_slice(row);
            m.blend(&mut work, written);
            &work[..]
        } else {
            row
        };
        bytes.clear();
        match format {
            FloatRowFormat::LinearDng => {
                for p in samples.chunks_exact(4) {
                    super::dng_writer::append_linear_rgb(&mut bytes, &p[..3]);
                }
            }
            FloatRowFormat::EncodedRgba(space, depth) => {
                for p in samples.chunks_exact(4) {
                    let [r, g, b] = space.encode_linear_rgb([p[0], p[1], p[2]]);
                    for v in [r, g, b, p[3].clamp(0., 1.)] {
                        if depth == 16 {
                            bytes.extend_from_slice(&((v * 65535.).round() as u16).to_be_bytes());
                        } else {
                            bytes.push((v * 255.).round() as u8);
                        }
                    }
                }
            }
        }
        sink(&bytes)?;
        written += 1;
        Ok(())
    };
    let mut sharp = (sigma > 0.).then(|| Sharpen::new(sigma));
    let mut output = |row: &[f32]| {
        if let Some(s) = &mut sharp {
            s.push(row);
            s.drain(false, &mut emit)
        } else {
            emit(row)
        }
    };
    let mut resize = (source != target).then(|| {
        StreamingResize::new(
            &ResizeConfig::builder(sw, sh, tw, th)
                .filter(Filter::Lanczos)
                .format(PixelDescriptor::RGBAF32_LINEAR)
                .build(),
        )
    });
    let mut read = 0;
    let mut aligned = vec![0f32; sw as usize * 4];
    render(&mut |row| {
        if row.len() != sw as usize * 16 || read >= sh {
            return Err("Invalid GPU float row".into());
        }
        read += 1;
        // GPU readback is byte-addressed and need not be aligned for f32.
        bytemuck::cast_slice_mut(&mut aligned).copy_from_slice(row);
        if let Some(r) = &mut resize {
            r.push_row_f32(&aligned)
                .map_err(|e| format!("Float resize failed: {e}"))?;
            while let Some(line) = r.next_output_row_f32() {
                output(line)?;
            }
            Ok(())
        } else {
            output(&aligned)
        }
    })?;
    if read != sh {
        return Err(format!("Received {read} of {sh} GPU rows"));
    }
    if let Some(r) = &mut resize {
        r.finish();
        while let Some(line) = r.next_output_row_f32() {
            output(line)?;
        }
    }
    if let Some(s) = &mut sharp {
        s.drain(true, &mut emit)?;
    }
    if written != th {
        return Err(format!("Encoded {written} of {th} float rows"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_processing::WatermarkAnchor;

    #[test]
    fn resize_sharpen_and_watermark_keep_float_precision_and_straight_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mark.png");
        image::ImageBuffer::from_pixel(1, 1, image::Rgba([65535u16, 0, 0, 32768]))
            .save(&path)
            .unwrap();
        let mark = WatermarkSettings {
            path: path.to_string_lossy().into_owned(),
            anchor: WatermarkAnchor::TopLeft,
            scale: 25.,
            spacing: 0.,
            opacity: 50.,
        };
        let row: Vec<f32> = (0..2048)
            .flat_map(|i| [0., i as f32 / 2047., 0., 0.5])
            .collect();
        let mut rows = vec![];
        transform_float_rows(
            (2048, 24),
            (1024, 12),
            Some(&mark),
            1.15,
            FloatRowFormat::EncodedRgba(OutputColorSpace::Srgb, 16),
            &mut |bytes| {
                rows.push(
                    bytes
                        .chunks_exact(2)
                        .map(|v| u16::from_be_bytes([v[0], v[1]]))
                        .collect::<Vec<_>>(),
                );
                Ok(())
            },
            |send| {
                for _ in 0..24 {
                    send(bytemuck::cast_slice(&row))?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(rows[0].len(), 4096);
        assert!(rows[0][3].abs_diff(40960) <= 2);
        assert!(
            rows[0][0].abs_diff(
                (crate::color_management::linear_to_srgb_channel(0.4) * 65535.).round() as u16
            ) <= 2
        );
        // A half-alpha input lands exactly between 32767 and 32768. Lanczos
        // accumulation at the edge can round to either neighboring sample.
        for (a, b) in rows[3].iter().zip(&rows[11]) {
            assert!(a.abs_diff(*b) <= 1, "row mismatch {a} vs {b}");
        }
        let mut last = 0;
        for px in rows[11].chunks_exact(4) {
            assert!(px[1] > last);
            assert!(px[3].abs_diff(32768) <= 1);
            last = px[1];
        }

        // The same resize, sharpening and semi-transparent watermark must
        // reach DNG before the display transfer function and alpha packing.
        let mut expected = rows.iter();
        transform_float_rows(
            (2048, 24),
            (1024, 12),
            Some(&mark),
            1.15,
            FloatRowFormat::LinearDng,
            &mut |bytes| {
                let reference = expected.next().unwrap();
                assert_eq!(bytes.len(), 1024 * 6);
                for (px, encoded) in bytes.chunks_exact(6).zip(reference.chunks_exact(4)) {
                    for (v, c) in px.chunks_exact(2).zip(encoded) {
                        let linear = srgb_to_linear_channel(f32::from(*c) / 65535.);
                        let actual = u16::from_le_bytes([v[0], v[1]]);
                        assert!(actual.abs_diff((linear * 65535.).round() as u16) <= 2);
                    }
                }
                Ok(())
            },
            |send| {
                for _ in 0..24 {
                    send(bytemuck::cast_slice(&row))?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(expected.next().is_none());
    }

    #[test]
    fn transparent_neighbors_do_not_pollute_resized_sharpened_edges() {
        let row = [1f32, 0., 0., 0., 0., 0., 1., 1.].repeat(16);
        transform_float_rows(
            (32, 1),
            (8, 1),
            None,
            2.2,
            FloatRowFormat::EncodedRgba(OutputColorSpace::Srgb, 16),
            &mut |bytes| {
                for px in bytes.chunks_exact(8) {
                    assert_eq!(&px[..6], &[0, 0, 0, 0, 255, 255]);
                }
                Ok(())
            },
            |send| send(bytemuck::cast_slice(&row)),
        )
        .unwrap();
    }

    #[test]
    fn float_rows_reject_short_input_and_propagate_cancellation() {
        let row = [0f32; 4];
        for fail in [false, true] {
            let err = transform_float_rows(
                (1, 2),
                (1, 2),
                None,
                0.,
                FloatRowFormat::EncodedRgba(OutputColorSpace::Srgb, 16),
                &mut |_| {
                    if fail {
                        Err("cancelled".into())
                    } else {
                        Ok(())
                    }
                },
                |send| send(bytemuck::cast_slice(&row)),
            )
            .unwrap_err();
            assert_eq!(
                err,
                if fail {
                    "cancelled"
                } else {
                    "Received 1 of 2 GPU rows"
                }
            );
        }
    }
}
