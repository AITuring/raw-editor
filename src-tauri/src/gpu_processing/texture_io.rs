//! Texture uploads and readbacks.
//!
//! Converts CPU images row by row to RGBA16F or RGBA32F, uploads GPU inputs in bounded
//! row bands and reads processed texture regions back as packed RGBA rows.

use crate::render_strategy::GPU_INPUT_UPLOAD_BAND_ROWS;
use crate::render_strategy::GpuInputUploadPlan;
use half::f16;
use image::DynamicImage;
use image::GenericImageView;

use super::GpuInputSource;

// Reuse one readback allocation for this frame. Only copy the tile interior,
// never its halo, and unpack directly into the destination band.
#[derive(Default)]
pub(super) struct TileReadback(Option<wgpu::Buffer>);

impl TileReadback {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn copy_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        origin: wgpu::Origin3d,
        size: wgpu::Extent3d,
        destination: &mut [u8],
        stride: usize,
    ) -> Result<(), String> {
        let row = texture
            .format()
            .block_copy_size(None)
            .ok_or("Unsupported GPU readback format")?
            * size.width;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let pitch = row.div_ceil(align) * align;
        let bytes = u64::from(pitch) * u64::from(size.height);
        if self.0.as_ref().is_none_or(|b| b.size() < bytes) {
            self.0 = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Tile readback"),
                size: bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
        }
        let buffer = self.0.as_ref().unwrap();
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(size.height),
                },
            },
            size,
        );
        let commands = encoder.finish();
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let slot = crate::export_timing::gpu_slot(false);
        let index = queue.submit(Some(commands));
        let slice = buffer.slice(..bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let timeout = std::time::Duration::from_secs(60);
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: Some(timeout),
            })
            .map_err(|e| format!("Polling GPU readback: {e}"))?;
        rx.recv_timeout(timeout)
            .map_err(|e| format!("Receiving GPU map: {e}"))?
            .map_err(|e| format!("Mapping GPU tile: {e}"))?;
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        drop(slot);
        {
            let mapped = slice.get_mapped_range().map_err(|e| e.to_string())?;
            for (y, src) in mapped.chunks_exact(pitch as usize).enumerate() {
                let offset = y * stride;
                destination[offset..offset + row as usize].copy_from_slice(&src[..row as usize]);
            }
        }
        buffer.unmap();
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn to_rgba_f16(img: &DynamicImage) -> Vec<f16> {
    match img {
        DynamicImage::ImageRgb32F(rgb) => {
            let mut output = Vec::with_capacity(rgb.as_raw().len() / 3 * 4);
            for pixel in rgb.as_raw().chunks_exact(3) {
                output.extend_from_slice(&[
                    f16::from_f32(pixel[0]),
                    f16::from_f32(pixel[1]),
                    f16::from_f32(pixel[2]),
                    f16::ONE,
                ]);
            }
            output
        }
        DynamicImage::ImageRgba32F(rgba) => {
            rgba.as_raw().iter().copied().map(f16::from_f32).collect()
        }
        _ => img
            .to_rgba32f()
            .into_raw()
            .into_iter()
            .map(f16::from_f32)
            .collect(),
    }
}

#[inline]
pub(super) fn write_rgba_pixel<S: super::GpuSample>(
    output: &mut [S],
    pixel_index: usize,
    rgba: [f32; 4],
) {
    let offset = pixel_index * 4;
    output[offset] = S::from_channel(rgba[0]);
    output[offset + 1] = S::from_channel(rgba[1]);
    output[offset + 2] = S::from_channel(rgba[2]);
    output[offset + 3] = S::from_channel(rgba[3]);
}

pub(super) fn write_rgba_row_from_samples<T, S: super::GpuSample>(
    source: &[T],
    y: u32,
    output: &mut [S],
    width: usize,
    channels: usize,
    max_value: f32,
) -> Result<(), String>
where
    T: Copy + Into<f32>,
{
    let row_samples = width
        .checked_mul(4)
        .ok_or_else(|| "GPU input row exceeds the addressable buffer size".to_string())?;
    if output.len() < row_samples {
        return Err("GPU input row staging buffer is too small".to_string());
    }
    if !(1..=4).contains(&channels) {
        return Err("GPU input row has an unsupported channel count".to_string());
    }

    let source_row_samples = width
        .checked_mul(channels)
        .ok_or_else(|| "GPU input source row exceeds the addressable buffer size".to_string())?;
    let start = (y as usize)
        .checked_mul(source_row_samples)
        .ok_or_else(|| "GPU input source row offset overflow".to_string())?;
    let end = start
        .checked_add(source_row_samples)
        .ok_or_else(|| "GPU input source row end overflow".to_string())?;
    let row = source
        .get(start..end)
        .ok_or_else(|| "GPU input source row is outside the source image".to_string())?;

    for (pixel_index, pixel) in row.chunks_exact(channels).enumerate() {
        let red = pixel[0].into() / max_value;
        let green = if channels >= 3 {
            pixel[1].into() / max_value
        } else {
            red
        };
        let blue = if channels >= 3 {
            pixel[2].into() / max_value
        } else {
            red
        };
        let alpha = match channels {
            2 => pixel[1].into() / max_value,
            4 => pixel[3].into() / max_value,
            _ => 1.0,
        };
        write_rgba_pixel(output, pixel_index, [red, green, blue, alpha]);
    }

    Ok(())
}

pub(super) fn write_rgba_row<S: super::GpuSample>(
    image: &DynamicImage,
    y: u32,
    output: &mut [S],
    width: usize,
) -> Result<(), String> {
    let max_u8 = u8::MAX as f32;
    let max_u16 = u16::MAX as f32;

    match image {
        DynamicImage::ImageLuma8(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 1, max_u8)?;
        }
        DynamicImage::ImageLumaA8(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 2, max_u8)?;
        }
        DynamicImage::ImageRgb8(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 3, max_u8)?;
        }
        DynamicImage::ImageRgba8(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 4, max_u8)?;
        }
        DynamicImage::ImageLuma16(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 1, max_u16)?;
        }
        DynamicImage::ImageLumaA16(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 2, max_u16)?;
        }
        DynamicImage::ImageRgb16(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 3, max_u16)?;
        }
        DynamicImage::ImageRgba16(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 4, max_u16)?;
        }
        DynamicImage::ImageRgb32F(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 3, 1.0)?;
        }
        DynamicImage::ImageRgba32F(source) => {
            write_rgba_row_from_samples(source.as_raw(), y, output, width, 4, 1.0)?;
        }
        _ => {
            for x in 0..width as u32 {
                let pixel = image.get_pixel(x, y);
                write_rgba_pixel(
                    output,
                    x as usize,
                    [
                        f32::from(pixel[0]) / max_u8,
                        f32::from(pixel[1]) / max_u8,
                        f32::from(pixel[2]) / max_u8,
                        f32::from(pixel[3]) / max_u8,
                    ],
                );
            }
        }
    }

    Ok(())
}

pub(super) fn write_rgba_f16_row(
    image: &DynamicImage,
    y: u32,
    output: &mut [f16],
    width: usize,
) -> Result<(), String> {
    write_rgba_row(image, y, output, width)
}

pub(super) fn upload_source_to_texture_bounded(
    export_device: Option<&wgpu::Device>,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    source: &dyn GpuInputSource,
) -> Result<GpuInputUploadPlan, String> {
    let (width, height) = source.dimensions();
    let float = texture.format() == wgpu::TextureFormat::Rgba32Float;
    let plan = if float {
        GpuInputUploadPlan::with_pixel_bytes(width, height, 16)
    } else {
        GpuInputUploadPlan::new(width, height)
    }
    .ok_or_else(|| format!("Cannot upload invalid GPU input dimensions {width}x{height}"))?;
    // f32 backing guarantees alignment for either upload format.
    let mut staging = vec![0.0f32; plan.max_staging_bytes / 4];

    let mut pending = 0;
    for band_start in (0..height).step_by(GPU_INPUT_UPLOAD_BAND_ROWS as usize) {
        let band_height = (height - band_start).min(plan.band_rows);
        let stride = plan.padded_bytes_per_row as usize / 4;
        let band = &mut staging[..stride * band_height as usize];
        if float {
            use rayon::prelude::*;
            band.par_chunks_exact_mut(stride)
                .enumerate()
                .try_for_each(|(row, dst)| {
                    source
                        .write_rgba_f32_row(band_start + row as u32, &mut dst[..width as usize * 4])
                })?;
        } else {
            source.write_rgba_f16_band(
                band_start,
                band_height,
                stride * 2,
                bytemuck::cast_slice_mut(band),
            )?;
        }

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: band_start,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(band),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(plan.padded_bytes_per_row),
                rows_per_image: Some(band_height),
            },
            wgpu::Extent3d {
                width,
                height: band_height,
                depth_or_array_layers: 1,
            },
        );
        // write_texture retains staging data until submission. Bound the
        // pending copy volume even if the next render is still far away.
        if let Some(device) = export_device {
            pending += std::mem::size_of_val(band);
            if pending >= 32 * 1024 * 1024 {
                queue.submit([]);
                device
                    .poll(wgpu::PollType::Poll)
                    .map_err(|e| e.to_string())?;
                pending = 0;
            }
        }
    }

    Ok(plan)
}
