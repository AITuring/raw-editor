//! Full-resolution export only. The guide includes unchanged halo rows.
//! No Metal write goes into the caller's RGB until completion is verified.
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_foundation::NSString;
use objc2_metal::*;
use std::{
    ptr::NonNull,
    sync::{Mutex, OnceLock},
};

type Handle<T> = Retained<ProtocolObject<T>>;
type Buffer = Handle<dyn MTLBuffer>;
type Pipeline = Handle<dyn MTLComputePipelineState>;

struct Scratch(Buffer, Buffer);
// SAFETY: Metal shared buffers may move between threads. This private pair
// never exposes its pointers and only returns to the mutex-protected cache
// after the GPU has completed. No concurrent CPU/GPU mapping is permitted.
unsafe impl Send for Scratch {}

#[derive(Copy, Clone, PartialEq)]
enum Pass {
    Chroma,
    Luma,
    Grid,
    Upsample,
    Adaptive,
    Detail,
}

struct Engine {
    device: Handle<dyn MTLDevice>,
    queue: Handle<dyn MTLCommandQueue>,
    chroma: Pipeline,
    luma: Pipeline,
    grid: Pipeline,
    upsample: Pipeline,
    adaptive: Pipeline,
    detail: Pipeline,
    buffers: Option<Scratch>,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Params {
    w: i32,
    h: i32,
    first: i32,
    rows: i32,
    stride: i32,
    gain: f32,
    sigma: f32,
    sharp: f32,
    scale: f32,
    grain: f32,
    fine: f32,
    wavelet: f32,
    version: u32,
    profile: [f32; 7],
    v27_profile: [f32; 7],
}

impl Engine {
    fn new() -> Result<Self, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("No Metal device")?;
        let queue = device.newCommandQueue().ok_or("Missing Metal queue")?;
        let options = MTLCompileOptions::new();
        // Preserve the CPU filter's operation order, including the sums
        // used to estimate very small variances in nearly flat shadows.
        #[allow(deprecated)]
        options.setFastMathEnabled(false);
        let library = device
            .newLibraryWithSource_options_error(
                &NSString::from_str(concat!(
                    include_str!("denoise.metal"),
                    "\n",
                    include_str!("detail.metal")
                )),
                Some(&options),
            )
            .map_err(|e| e.to_string())?;
        let pipeline = |name| -> Result<Pipeline, String> {
            let function = library
                .newFunctionWithName(&NSString::from_str(name))
                .ok_or("Missing filter")?;
            device
                .newComputePipelineStateWithFunction_error(&function)
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            chroma: pipeline("chroma_pass")?,
            luma: pipeline("luma_pass")?,
            grid: pipeline("grid_pass")?,
            upsample: pipeline("upsample_pass")?,
            adaptive: pipeline("adaptive_pass")?,
            detail: pipeline("detail_pass")?,
            device,
            queue,
            buffers: None,
        })
    }

    fn process(
        &mut self,
        pass: Pass,
        src: &[f32],
        dst: &mut [f32],
        p: Params,
    ) -> Result<(), String> {
        let n = size_of_val(src);
        let m = size_of_val(dst);
        let (cols, available) = if pass == Pass::Upsample {
            ((p.w as usize).div_ceil(4), p.h * 4)
        } else {
            (p.w as usize, p.h)
        };
        if n.max(m) > 32 * 1024 * 1024
            || p.w <= 0
            || p.rows <= 0
            || p.first < 0
            || p.first + p.rows > available
            || src.len() != 3 * cols * p.h as usize
            || dst.len() != 3 * p.w as usize * p.rows as usize
        {
            return Err("Invalid Metal strip".into());
        }
        let alloc = |size| {
            self.device
                .newBufferWithLength_options(size, MTLResourceOptions::StorageModeShared)
                .ok_or("Metal strip allocation failed")
        };
        let Scratch(input, output) = match self.buffers.take() {
            Some(Scratch(a, b)) if a.length() >= n && b.length() >= m => Scratch(a, b),
            _ => Scratch(alloc(n)?, alloc(m)?),
        };
        let command = self.queue.commandBuffer().ok_or("Missing command buffer")?;
        let encoder = command
            .computeCommandEncoder()
            .ok_or("Missing compute encoder")?;
        encoder.setComputePipelineState(match pass {
            Pass::Luma => &self.luma,
            Pass::Chroma => &self.chroma,
            Pass::Grid => &self.grid,
            Pass::Upsample => &self.upsample,
            Pass::Adaptive => &self.adaptive,
            Pass::Detail => &self.detail,
        });
        // SAFETY: checked lengths above. Both shared buffers are exclusive
        // under the engine mutex. Metal copies the repr(C) constants here.
        unsafe {
            src.as_ptr()
                .copy_to_nonoverlapping(input.contents().cast().as_ptr(), src.len());
            dst.as_ptr()
                .copy_to_nonoverlapping(output.contents().cast().as_ptr(), dst.len());
            encoder.setBuffer_offset_atIndex(Some(&input), 0, 0);
            encoder.setBuffer_offset_atIndex(Some(&output), 0, 1);
            encoder.setBytes_length_atIndex(NonNull::from(&p).cast(), size_of_val(&p), 2);
        }
        encoder.dispatchThreadgroups_threadsPerThreadgroup(
            MTLSize {
                width: (p.w as usize).div_ceil(16),
                height: (p.rows as usize).div_ceil(8),
                depth: 1,
            },
            MTLSize {
                width: 16,
                height: 8,
                depth: 1,
            },
        );
        encoder.endEncoding();
        command.commit();
        command.waitUntilCompleted();
        if command.status() != MTLCommandBufferStatus::Completed {
            return Err(format!("Metal filter failed: {:?}", command.error()));
        }
        // SAFETY: completion synchronizes the shared storage. Ignore any
        // unused tail in the reusable buffer, especially on the last strip.
        let values = unsafe {
            std::slice::from_raw_parts(output.contents().cast::<f32>().as_ptr(), dst.len())
        };
        if !values.iter().all(|v| v.is_finite()) {
            return Err("Invalid Metal filter output".into());
        }
        dst.copy_from_slice(values);
        self.buffers = Some(Scratch(input, output));
        Ok(())
    }
}

pub(super) struct Filter {
    enabled: bool,
    chroma: u32,
    luma: u32,
    detail: u32,
    failed: bool,
}

impl Filter {
    pub(super) fn new(version: u32) -> Self {
        Self {
            enabled: version >= 16
                && crate::export_timing::active()
                && std::env::var_os("RAW_EDITOR_CPU_RGB").is_none(),
            chroma: 0,
            luma: 0,
            detail: 0,
            failed: false,
        }
    }

    fn run(
        &mut self,
        pass: Pass,
        src: &[f32],
        dst: &mut [f32],
        w: usize,
        first: usize,
        mut p: Params,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        p.w = w as i32;
        p.first = first as i32;
        let cols = if pass == Pass::Upsample {
            w.div_ceil(4)
        } else {
            w
        };
        p.h = (src.len() / (3 * cols)) as i32;
        p.rows = (dst.len() / (3 * w)) as i32;
        static ENGINE: OnceLock<Result<Mutex<Engine>, String>> = OnceLock::new();
        let result = autoreleasepool(|_| {
            let engine = ENGINE
                .get_or_init(|| Engine::new().map(Mutex::new))
                .as_ref()
                .map_err(Clone::clone)?;
            engine
                .lock()
                .map_err(|e| e.to_string())?
                .process(pass, src, dst, p)
        });
        if let Err(e) = result {
            log::warn!("Retrying RGB strip on CPU: {e}");
            self.enabled = false;
            self.failed = true;
            return false;
        }
        if pass == Pass::Detail {
            self.detail += 1;
        } else if pass == Pass::Luma {
            self.luma += 1;
        } else {
            self.chroma += 1;
        }
        true
    }

    pub(super) fn grid(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        cols: usize,
        stride: usize,
        inv: f32,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        // Only the next grid is written. A failed strip allows the complete
        // pass to be recomputed from the immutable previous grid.
        let row = 3 * cols;
        let radius = 2 * stride;
        for (index, chunk) in dst.chunks_mut(128 * row).enumerate() {
            let y = index * 128;
            let start = y.saturating_sub(radius);
            let end = (y + 128 + radius).min(src.len() / row);
            if !self.run(
                Pass::Grid,
                &src[start * row..end * row],
                chunk,
                cols,
                y - start,
                Params {
                    stride: stride as i32,
                    sigma: inv,
                    ..Default::default()
                },
            ) {
                return false;
            }
        }
        true
    }

    pub(super) fn upsample(
        &mut self,
        grid: &[f32],
        rgb: &mut [f32],
        w: usize,
        gain: f32,
        inv: f32,
    ) -> usize {
        if !self.enabled {
            return 0;
        }
        // Align to four-pixel cells, carrying one extra cell on either side.
        let row = 3 * w.div_ceil(4);
        let mut done = 0;
        for chunk in rgb.chunks_mut(128 * w * 3) {
            let start = (done / 4usize).saturating_sub(1);
            let end = ((done + 128) / 4 + 1).min(grid.len() / row);
            if !self.run(
                Pass::Upsample,
                &grid[start * row..end * row],
                chunk,
                w,
                done - start * 4,
                Params {
                    gain,
                    sigma: inv,
                    ..Default::default()
                },
            ) {
                break;
            }
            done += chunk.len() / (3 * w);
        }
        done
    }

    pub(super) fn adaptive(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        w: usize,
        first: usize,
        iso: u32,
        amount: f32,
    ) -> bool {
        self.run(
            Pass::Adaptive,
            src,
            dst,
            w,
            first,
            Params {
                gain: amount * (iso as f32 / 1600.).log2().min(1.),
                scale: (iso as f32 / 6400.).min(2.),
                ..Default::default()
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn chroma(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        w: usize,
        first: usize,
        stride: usize,
        gain: f32,
        sigma: f32,
        sharp: f32,
    ) -> bool {
        self.run(
            Pass::Chroma,
            src,
            dst,
            w,
            first,
            Params {
                stride: stride as i32,
                gain,
                sigma,
                sharp,
                ..Default::default()
            },
        )
    }

    pub(super) fn luma(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        w: usize,
        first: usize,
        iso: u32,
        sharp: f32,
    ) -> bool {
        let stops = (iso as f32 / 400.).log2();
        let grain = (stops - 2.).clamp(0., 1.);
        let scale = (iso as f32 / 6400.).min(2.) * (1. - 0.24 * grain);
        self.run(
            Pass::Luma,
            src,
            dst,
            w,
            first,
            Params {
                gain: (stops / 3.).min(1.),
                sharp,
                scale,
                grain,
                fine: 1.45 + 2.65 * scale.min(1.).powi(2),
                wavelet: ((stops - 1.) * 0.5).clamp(0., 1.),
                ..Default::default()
            },
        )
    }
}

// Construct on the export worker, before Guide::visit enters the Rayon pool.
// The seven signal bins are estimated once from the immutable frame.
pub(super) struct Detail(Filter, Params);

impl Detail {
    pub(super) fn new(
        version: u32,
        iso: u32,
        sharp: f32,
        profile: Option<&super::adaptive::Profile>,
        v27_profile: Option<&super::adaptive::Profile>,
    ) -> Self {
        let mut filter = Filter::new(version);
        filter.enabled &= (19..=27).contains(&version);
        let weight = (iso as f32 / 1600.).log2().min(1.);
        let base_profile = profile.map_or([1.; 7], |v| v.0);
        Self(
            filter,
            Params {
                version,
                gain: (sharp / 0.35).clamp(0., 1.),
                grain: weight,
                scale: (iso as f32 / 6400.).min(2.) * (1. - 0.24 * weight),
                fine: (iso as f32 / 3200.).log2().clamp(0., 1.),
                profile: base_profile,
                v27_profile: v27_profile.map_or(base_profile, |v| v.0),
                ..Default::default()
            },
        )
    }
    pub(super) fn apply(&mut self, src: &[f32], dst: &mut [f32], w: usize, first: usize) -> bool {
        self.0.run(Pass::Detail, src, dst, w, first, self.1)
    }
}

impl Drop for Filter {
    fn drop(&mut self) {
        crate::export_timing::annotate(|p| {
            p.metal_chroma_strips += self.chroma;
            p.metal_luma_strips += self.luma;
            p.metal_detail_strips += self.detail;
            p.rgb_fallback |= self.failed;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_timing::Session;
    use image::{Rgb, Rgb32FImage};
    use std::time::Instant;

    #[test]
    fn missing_device_or_invalid_strip_does_not_touch_the_destination() {
        let session = Session::start(Instant::now());
        let mut filter = Filter::new(26);
        filter.enabled = true;
        let src = vec![0.04; 17 * 3 * 20];
        let mut pixels = vec![0.02; 17 * 3 * 16];
        let before = pixels.clone();
        // Six leading rows plus sixteen output rows cannot fit. The whole
        // strip must still be available to the CPU with the original pixels.
        assert!(!filter.chroma(&src, &mut pixels, 17, 6, 1, 0.5, 0.02, 0.));
        assert_eq!(before, pixels);
        assert!(!filter.enabled);
        drop(filter);
        let profile = session.finish(Instant::now());
        assert!(profile.rgb_fallback);
        assert_eq!(profile.metal_chroma_strips, 0);
    }

    #[test]
    #[ignore = "requires Apple Silicon Metal"]
    fn metal_detail_matches_legacy_recipes_and_skips_experimental() {
        use super::super::{bands::Guide, spatial};
        let mut seed = 142u32;
        let mut original = Vec::new();
        let frame = Rgb32FImage::from_fn(297, 269, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let signal = 0.003 * (1 << (x / 43)) as f32;
            let y0 = signal
                + (seed as i32 as f32 / i32::MAX as f32) * (0.000004 + 0.00085 * signal).sqrt();
            original.push(y0);
            let v = 0.9 * y0 + 0.0001 * ((x + 3 * y) % 13) as f32;
            Rgb([v, v + 0.02, if x == y { 1.3 } else { v - 0.004 }])
        });
        let high_prior = Some(super::super::SensorNoisePrior {
            read: 0.000004,
            shot: 0.00210,
        });
        for (version, prior) in (19..=28).map(|v| (v, None)).chain([(27, high_prior)]) {
            let mut cpu = frame.clone();
            let mut gpu = frame.clone();
            let mut guide = Guide::new(&frame, 128);
            let iso = if version == 23 { 5000 } else { 6400 };
            spatial::refine(&mut cpu, &mut guide, &original, iso, 0.27, version, prior);
            let session = Session::start(Instant::now());
            spatial::refine(&mut gpu, &mut guide, &original, iso, 0.27, version, prior);
            let profile = session.finish(Instant::now());
            assert_eq!(
                profile.metal_detail_strips,
                if version <= 27 { 3 } else { 0 }
            );
            assert!(!profile.rgb_fallback);
            let first = cpu.iter().zip(gpu.iter()).position(|(a, b)| a != b);
            assert_eq!(first, None, "V{version} prior={prior:?}");
        }
    }

    #[test]
    #[ignore = "requires Apple Silicon Metal"]
    fn metal_rgb_matches_cpu() {
        autoreleasepool(|_| {
            Engine::new().unwrap();
        });
        for (w, h, iso, nr, sharp) in [
            (53, 57, 100, 0., 0.35),
            (53, 57, 100, 0.4, 0.),
            (7, 9, 100, 0.4, 0.3),
            (173, 263, 200, 0.4, 0.35),
            (137, 131, 800, 0.4, 0.3),
            (177, 259, 3200, 0., 0.3),
            (193, 391, 6400, 0.35, 0.4),
            (149, 257, 2500, 0.33, 0.),
            (17, 23, 5000, 0.5, 0.2),
            (1031, 1037, 12800, 0.37, 0.3),
        ] {
            let mut seed = 1234u32;
            let mut cpu = Rgb32FImage::from_fn(w, h, |x, y| {
                let base = 0.0001 + ((x / 21 + y / 37) % 8) as f32 * 0.014;
                Rgb(std::array::from_fn(|c| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    if (x + 2 * y) % 43 == 0 {
                        1.2
                    } else {
                        base + (seed >> 8) as f32 / 16777216. * if c == 1 { 0.008 } else { 0.025 }
                    }
                }))
            });
            let mut gpu = cpu.clone();
            let version = if iso <= 1600 { 16 } else { 26 };
            super::super::enhance_sensor_rgb(&mut cpu, nr, sharp, iso, version);
            let session = Session::start(Instant::now());
            super::super::enhance_sensor_rgb(&mut gpu, nr, sharp, iso, version);
            let profile = session.finish(Instant::now());
            assert!(!profile.rgb_fallback);
            assert_eq!(
                profile.metal_chroma_strips,
                if nr == 0. && iso > 400 {
                    0
                } else {
                    if iso <= 400 {
                        h.div_ceil(128)
                    } else {
                        h.div_ceil(128) * (3 + u32::from(iso > 1600 && w >= 13 && h >= 13))
                            + 3 * h.div_ceil(512)
                    }
                }
            );
            assert_eq!(
                profile.metal_luma_strips,
                if iso <= 400 { 0 } else { h.div_ceil(128) }
            );
            assert_eq!(
                profile.metal_detail_strips,
                if iso > 1600 && w > 14 && h > 14 {
                    h.div_ceil(128)
                } else {
                    0
                }
            );
            let different: Vec<_> = cpu
                .as_raw()
                .iter()
                .zip(gpu.as_raw())
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .collect();
            let max = different
                .iter()
                .map(|(_, (a, b))| (*a - *b).abs())
                .fold(0., f32::max);
            eprintln!(
                "ISO {iso} {w}x{h} diff={} max={max} first={:?}",
                different.len(),
                different.first()
            );
            assert_eq!(different.len(), 0);
        }
    }
}
