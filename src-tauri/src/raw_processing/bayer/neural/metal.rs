//! Headless Metal inference. The RAW decoder also runs without a window
//! or a preview GPU context. Reuse one bounded strip on the private device.
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;
use wgpu::BufferUsages as Usage;

// Four header words, weights, then the context radius and three padding words.
const WORDS: usize = 4 + super::WIDE + 4;
const TIMEOUT: Duration = Duration::from_secs(10);

struct Strip {
    src: wgpu::Buffer,
    dst: wgpu::Buffer,
    uniform: wgpu::Buffer,
    readback: wgpu::Buffer,
    group: wgpu::BindGroup,
}

struct Engine {
    strip: Option<Strip>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    failure: Arc<OnceLock<String>>,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Bayer denoising"),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        // wgpu's default handler panics on validation and allocation errors.
        // Retire this private engine on its first error and let the caller
        // recompute the entire strip on the CPU.
        let failure = Arc::new(OnceLock::new());
        let errors = failure.clone();
        device.on_uncaptured_error(Arc::new(move |e| {
            let _ = errors.set(e.to_string());
        }));
        let lost = failure.clone();
        device.set_device_lost_callback(move |reason, message| {
            let _ = lost.set(format!("Metal device lost ({reason:?}): {message}"));
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Bayer residual network"),
            source: wgpu::ShaderSource::Wgsl(include_str!("metal.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Bayer residual inference"),
            layout: None,
            module: &module,
            entry_point: Some("predict"),
            compilation_options: Default::default(),
            cache: None,
        });
        let engine = Self {
            strip: None,
            device,
            queue,
            pipeline,
            failure,
        };
        engine.check()?;
        Ok(engine)
    }

    fn check(&self) -> Result<(), String> {
        match self.failure.get() {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn allocate(&self, src_len: u64, dst_len: u64) -> Result<Strip, String> {
        let buffer = |size, usage| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Bayer strip"),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let src = buffer(src_len, Usage::STORAGE | Usage::COPY_DST);
        let dst = buffer(dst_len, Usage::STORAGE | Usage::COPY_SRC);
        let uniform = buffer(
            size_of::<[u32; WORDS]>() as u64,
            Usage::UNIFORM | Usage::COPY_DST,
        );
        let readback = buffer(dst_len, Usage::COPY_DST | Usage::MAP_READ);
        self.check()?;
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Bayer inference inputs"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: src.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: dst.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        self.check()?;
        Ok(Strip {
            src,
            dst,
            uniform,
            readback,
            group,
        })
    }

    fn run(
        &mut self,
        input: &[f32],
        params: &[u32; WORDS],
        output: &mut [f32],
    ) -> Result<(), String> {
        self.check()?;
        let limits = self.device.limits();
        let nx = params[0].div_ceil(16);
        let ny = params[1].div_ceil(8);
        let src_len = size_of_val(input) as u64;
        let dst_len = size_of_val(output) as u64;
        if nx.max(ny) > limits.max_compute_workgroups_per_dimension
            || src_len
                > limits
                    .max_storage_buffer_binding_size
                    .min(limits.max_buffer_size)
        {
            return Err("Bayer strip exceeds Metal device limits".into());
        }
        // The shader bounds every access by the current dimensions, so a
        // shorter final strip can use the same bindings. Only put buffers
        // back after a successful read and unmap, never after a timeout.
        let strip = match self.strip.take() {
            Some(s) if s.src.size() >= src_len && s.dst.size() >= dst_len => s,
            _ => self.allocate(src_len, dst_len)?,
        };
        let Strip {
            src,
            dst,
            uniform,
            readback,
            group,
        } = &strip;
        self.queue.write_buffer(src, 0, bytemuck::cast_slice(input));
        self.queue
            .write_buffer(uniform, 0, bytemuck::cast_slice(params));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(nx, ny, 1);
        }
        encoder.copy_buffer_to_buffer(dst, 0, readback, 0, dst_len);
        #[cfg(target_arch = "aarch64")]
        let slot = crate::export_timing::gpu_slot(true);
        let index = self.queue.submit([encoder.finish()]);
        self.check()?;
        let slice = readback.slice(..dst_len);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: Some(TIMEOUT),
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(TIMEOUT)
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        #[cfg(target_arch = "aarch64")]
        drop(slot);
        self.check()?;
        {
            let bytes = slice.get_mapped_range().map_err(|e| e.to_string())?;
            let values: &[f32] = bytemuck::try_cast_slice(&bytes).map_err(|e| e.to_string())?;
            if !values.iter().all(|v| v.is_finite()) {
                return Err("Non-finite Metal RAW prediction".into());
            }
            output.copy_from_slice(values);
        }
        readback.unmap();
        // Never retain an oversized workspace from a nonstandard sensor.
        if strip.src.size() <= (super::PIXELS_PER_STRIP * 2 * size_of::<f32>()) as u64 {
            self.strip = Some(strip);
        }
        Ok(())
    }
}

pub(super) fn infer(
    input: &[f32],
    stride: usize,
    rows: usize,
    weights: &[f32],
    shot: f32,
    read: f32,
    output: &mut [f32],
) -> Result<(), String> {
    let halo = super::radius(weights);
    if stride == 0
        || rows == 0
        || input.len() > u32::MAX as usize
        || stride.checked_mul(rows) != Some(output.len())
        || rows
            .checked_add(2 * halo)
            .and_then(|n| n.checked_mul(stride))
            != Some(input.len())
        || !matches!(weights.len(), super::N | super::WIDE)
        || !weights.iter().all(|v| v.is_finite())
        || !shot.is_finite()
        || shot < 0.
        || !read.is_finite()
        || read <= 0.
    {
        return Err("Invalid Metal RAW inference parameters".into());
    }
    let mut params = [0u32; WORDS];
    params[..4].copy_from_slice(&[stride as u32, rows as u32, shot.to_bits(), read.to_bits()]);
    params[4..4 + weights.len()].copy_from_slice(bytemuck::cast_slice(weights));
    params[4 + super::WIDE] = halo as u32;
    // Serializing strips bounds GPU staging memory even in batch exports.
    static ENGINE: OnceLock<Result<Mutex<Engine>, String>> = OnceLock::new();
    let engine = ENGINE
        .get_or_init(|| Engine::new().map(Mutex::new))
        .as_ref()
        .map_err(Clone::clone)?;
    let mut engine = engine.lock().map_err(|e| e.to_string())?;
    engine.run(input, &params, output)
}
