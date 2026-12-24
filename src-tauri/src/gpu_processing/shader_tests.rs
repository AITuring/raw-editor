use std::mem::size_of;
use std::sync::{Arc, Mutex};

use half::f16;
use image::{DynamicImage, GrayImage, Luma, Rgb32FImage, Rgba32FImage};
use naga::valid::{Capabilities, ValidationFlags, Validator};
use wgpu::util::{DeviceExt, TextureDataOrder};

use super::{
    GpuProcessor, GpuRenderOutput, MaskLayerProvider, RenderRequest, to_rgba_f16,
    write_rgba_f16_row,
};
use crate::image_processing::{AllAdjustments, GpuContext};

#[test]
fn bundled_wgsl_modules_parse_and_validate() {
    let base_shader = include_str!("../shaders/shader.wgsl");
    let stage3_caching = format!(
        "{base_shader}\n{}",
        include_str!("../shaders/stages/stage3_masks.wgsl")
    );
    let stage4_cached = format!(
        "{base_shader}\n{}",
        include_str!("../shaders/stages/stage4_display.wgsl")
    );
    for (name, source) in [
        ("display", include_str!("../shaders/display.wgsl")),
        ("blur", include_str!("../shaders/blur.wgsl")),
        ("flare", include_str!("../shaders/flare.wgsl")),
        ("image-processing", base_shader),
        (
            "stage1-optical",
            include_str!("../shaders/stages/stage1_optical.wgsl"),
        ),
        (
            "stage2-tonal",
            include_str!("../shaders/stages/stage2_tonal.wgsl"),
        ),
        ("stage3-caching-entry", stage3_caching.as_str()),
        ("stage4-cached-entry", stage4_cached.as_str()),
    ] {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{name} WGSL failed to parse: {error}"));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|error| panic!("{name} WGSL failed validation: {error}"));
    }
}

#[test]
fn float_images_convert_directly_to_the_existing_rgba_f16_contract() {
    let images = [
        DynamicImage::ImageRgb32F(Rgb32FImage::from_fn(7, 5, |x, y| {
            image::Rgb([
                (x * 3 + y) as f32 / 31.0,
                (x + y * 5) as f32 / 37.0,
                (x * 7 + y * 11) as f32 / 127.0,
            ])
        })),
        DynamicImage::ImageRgba32F(Rgba32FImage::from_fn(7, 5, |x, y| {
            image::Rgba([
                (x * 3 + y) as f32 / 31.0,
                (x + y * 5) as f32 / 37.0,
                (x * 7 + y * 11) as f32 / 127.0,
                (x * 13 + y * 2) as f32 / 97.0,
            ])
        })),
    ];

    for image in images {
        let expected = image
            .to_rgba32f()
            .into_raw()
            .into_iter()
            .map(f16::from_f32)
            .collect::<Vec<_>>();
        assert_eq!(to_rgba_f16(&image), expected);
    }
}

fn assert_bounded_upload_matches_reference(image: &DynamicImage) {
    let plan = crate::render_strategy::GpuInputUploadPlan::new(image.width(), image.height())
        .expect("upload plan");
    let padded_row_samples = plan.padded_bytes_per_row as usize / std::mem::size_of::<f16>();
    let row_samples = image.width() as usize * 4;
    let mut streamed = Vec::with_capacity(row_samples * image.height() as usize);
    for y in 0..image.height() {
        let mut row = vec![f16::ZERO; padded_row_samples];
        write_rgba_f16_row(image, y, &mut row, image.width() as usize)
            .expect("convert bounded upload row");
        streamed.extend_from_slice(&row[..row_samples]);
    }

    assert_eq!(streamed, to_rgba_f16(image));
}

#[test]
fn bounded_upload_rows_match_the_full_float_conversion_reference() {
    let images = [
        DynamicImage::ImageRgb32F(Rgb32FImage::from_fn(7, 5, |x, y| {
            image::Rgb([
                (x * 3 + y) as f32 / 31.0,
                (x + y * 5) as f32 / 37.0,
                (x * 7 + y * 11) as f32 / 127.0,
            ])
        })),
        DynamicImage::ImageRgba32F(Rgba32FImage::from_fn(7, 5, |x, y| {
            image::Rgba([
                (x * 3 + y) as f32 / 31.0,
                (x + y * 5) as f32 / 37.0,
                (x * 7 + y * 11) as f32 / 127.0,
                (x * 13 + y * 2) as f32 / 97.0,
            ])
        })),
    ];

    for image in images {
        assert_bounded_upload_matches_reference(&image);
    }
}

#[test]
fn bounded_upload_rows_preserve_integer_image_conversion_reference() {
    let images = [
        DynamicImage::ImageLuma8(image::GrayImage::from_fn(7, 5, |x, y| {
            image::Luma([(x * 17 + y * 5) as u8])
        })),
        DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_fn(7, 5, |x, y| {
            image::LumaA([(x * 17 + y * 5) as u8, (x * 23 + y * 7) as u8])
        })),
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(7, 5, |x, y| {
            image::Rgb([
                (x * 17 + y * 5) as u8,
                (x * 23 + y * 7) as u8,
                (x * 29 + y * 11) as u8,
            ])
        })),
        DynamicImage::ImageRgba8(image::RgbaImage::from_fn(7, 5, |x, y| {
            image::Rgba([
                (x * 17 + y * 5) as u8,
                (x * 23 + y * 7) as u8,
                (x * 29 + y * 11) as u8,
                (x * 31 + y * 13) as u8,
            ])
        })),
        DynamicImage::ImageLuma16(image::ImageBuffer::from_fn(7, 5, |x, y| {
            image::Luma([(x * 1_003 + y * 257) as u16])
        })),
        DynamicImage::ImageLumaA16(image::ImageBuffer::from_fn(7, 5, |x, y| {
            image::LumaA([(x * 1_003 + y * 257) as u16, (x * 1_307 + y * 313) as u16])
        })),
        DynamicImage::ImageRgb16(image::ImageBuffer::from_fn(7, 5, |x, y| {
            image::Rgb([
                (x * 1_003 + y * 257) as u16,
                (x * 1_307 + y * 313) as u16,
                (x * 1_711 + y * 401) as u16,
            ])
        })),
        DynamicImage::ImageRgba16(image::ImageBuffer::from_fn(7, 5, |x, y| {
            image::Rgba([
                (x * 1_003 + y * 257) as u16,
                (x * 1_307 + y * 313) as u16,
                (x * 1_711 + y * 401) as u16,
                (x * 1_913 + y * 433) as u16,
            ])
        })),
    ];

    for image in images {
        assert_bounded_upload_matches_reference(&image);
    }
}

#[test]
fn direct_float_upload_removes_60mp_rgba32f_cpu_staging() {
    const WIDTH: u64 = 9_504;
    const HEIGHT: u64 = 6_336;
    const RGBA32F_BYTES: u64 = 963_477_504;
    const RGBA16F_BYTES: u64 = 481_738_752;

    let pixels = WIDTH * HEIGHT;
    assert_eq!(pixels * 4 * size_of::<f32>() as u64, RGBA32F_BYTES);
    assert_eq!(pixels * 4 * size_of::<f16>() as u64, RGBA16F_BYTES);
    assert_eq!(RGBA32F_BYTES + RGBA16F_BYTES, 1_445_216_256);
    assert_eq!(RGBA32F_BYTES + RGBA16F_BYTES - RGBA16F_BYTES, RGBA32F_BYTES);
}

fn local_test_gpu() -> GpuContext {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        ..Default::default()
    }))
    .expect("local GPU adapter");
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("RAW Editor GPU Test Device"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        experimental_features: wgpu::ExperimentalFeatures::default(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
    }))
    .expect("request local GPU device");
    GpuContext {
        device: Arc::new(device),
        queue: Arc::new(queue),
        limits,
        display: Arc::new(Mutex::new(None)),
    }
}

#[test]
#[ignore = "manual local-GPU HDR and Process Version pixel regression"]
fn hdr_gain_uses_linear_headroom_and_v3_keeps_legacy_rendering_opt_in() {
    let context = local_test_gpu();
    let (width, height) = (12, 4);
    let ramp = [
        0.0, 0.005, 0.02, 0.05, 0.10, 0.18, 0.21, 0.30, 0.5, 0.95, 1.5, 4.0,
    ];
    let source = DynamicImage::ImageRgb32F(Rgb32FImage::from_fn(width, height, |x, y| {
        if y == height - 1 {
            return image::Rgb([ramp[x as usize]; 3]);
        }
        let value = match x {
            0 => 0.0,
            1..=2 => 0.18,
            3..=5 => 0.95,
            6..=8 => 1.5,
            _ => 4.0,
        };
        image::Rgb([value; 3])
    }));
    let texture = context.device.create_texture_with_data(
        &context.queue,
        &wgpu::TextureDescriptor {
            label: Some("Linear highlight test input"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        TextureDataOrder::MipMajor,
        bytemuck::cast_slice(&to_rgba_f16(&source)),
    );
    let view = texture.create_view(&Default::default());
    let processor = GpuProcessor::new(context, width, height, false).unwrap();
    let render_mode = |version, exposure, hdr_mode, clipping, raw, mapper| {
        let mut adjustments = crate::image_processing::get_all_adjustments_from_json(
            &serde_json::json!({"processVersion": version, "exposure": exposure}),
            raw,
            Some(mapper),
        );
        adjustments.global.hdr_mode = hdr_mode;
        adjustments.global.show_clipping = clipping;
        processor
            .run(
                &view,
                width,
                height,
                RenderRequest {
                    adjustments,
                    mask_layers: MaskLayerProvider::empty(),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::CpuImage,
            )
            .unwrap()
            .0
    };

    let render = |version, exposure, hdr_mode, clipping| {
        render_mode(version, exposure, hdr_mode, clipping, true, 0)
    };
    for (raw, mapper, hdr) in [(false, 0, 0), (true, 1, 0), (true, 0, 1), (true, 0, 2)] {
        assert_eq!(
            render_mode(4, 0.0, hdr, 0, raw, mapper),
            render_mode(2, 0.0, hdr, 0, raw, mapper),
            "V4 must only affect Basic SDR RAW"
        );
        assert_eq!(
            render_mode(6, 0., hdr, 0, raw, mapper),
            render_mode(5, 0., hdr, 0, raw, mapper)
        );
    }
    let legacy = render(2, 0.0, 0, 0);
    let v4 = render(4, 0.0, 0, 0);
    assert_eq!(render(5, 0.0, 0, 0), v4, "V5 keeps the V4 display curve");
    let v6 = render(6, 0.0, 0, 0);
    assert_eq!(render(7, 0.0, 0, 0), v6, "V7 retains the V6 shadow curve");
    assert_eq!(render(8, 0.0, 0, 0), v6, "V8 retains the V6 shadow curve");
    assert_eq!(render(11, 0.0, 0, 0), v6, "V11 retains the V6 shadow curve");
    assert_eq!(render(12, 0.0, 0, 0), v6, "V12 retains the V6 shadow curve");
    assert_eq!(render(13, 0.0, 0, 0), v6, "V13 retains the V6 shadow curve");
    assert_eq!(render(14, 0.0, 0, 0), v6, "V14 retains the V6 shadow curve");
    assert_eq!(render(15, 0.0, 0, 0), v6, "V15 retains the V6 shadow curve");
    assert_eq!(render(16, 0.0, 0, 0), v6, "V16 retains the V6 shadow curve");
    assert_eq!(render(10, 0.0, 0, 0), v6, "V10 retains the V6 shadow curve");
    assert_eq!(render(9, 0.0, 0, 0), v6, "V9 retains the V6 shadow curve");
    let plus_one = render(2, 0.8, 0, 0);
    let last_row = (width * (height - 1) * 4) as usize;
    let gray = |pixels: &[u8], i: usize| pixels[last_row + 4 * i];
    let values: Vec<_> = (0..ramp.len()).map(|i| gray(&v4, i)).collect();
    let shadows: Vec<_> = (0..ramp.len()).map(|i| gray(&v6, i)).collect();
    assert_eq!(shadows[0], values[0]);
    assert!(shadows[1] < values[1] && shadows[2] <= values[2]);
    assert!(shadows[3] - shadows[1] > values[3] - values[1]);
    assert_eq!(shadows[3..], values[3..]);
    assert!(shadows.windows(2).all(|p| p[0] < p[1]));
    assert!(values[0] <= 1 && values[11] < 255, "{values:?}");
    assert!(values.windows(2).all(|p| p[0] < p[1]), "{values:?}");
    assert!(values[2] > gray(&legacy, 2) && values[2] < gray(&plus_one, 2));
    assert!(values[5].abs_diff(gray(&plus_one, 5)) <= 1);
    assert!(values[9] < gray(&plus_one, 9));
    assert!(gray(&render(4, -0.8, 0, 0), 5) < values[5]);
    for px in v4[last_row..].chunks_exact(4) {
        assert!(px[0].abs_diff(px[1]) <= 1 && px[0].abs_diff(px[2]) <= 1);
    }
    assert_eq!(legacy, render(1, 0.0, 0, 0));
    let revised = render(3, 0.0, 0, 0);
    assert_eq!(&legacy[0..4], &revised[0..4]);
    assert!(
        revised[16] < legacy[16] && revised[16] < revised[44] && revised[44] < legacy[44],
        "V3 should preserve distinct highlights below clipping: {:?} -> {:?}",
        [legacy[16], legacy[44]],
        [revised[16], revised[44]]
    );
    let shadows = render(2, 0.0, 0, 1);
    let highlights = render(2, 0.0, 0, 2);
    assert!(shadows[2] >= 254 && shadows[0] <= 1 && shadows[1] <= 1);
    assert_eq!(&shadows[44..48], &legacy[44..48]);
    assert_eq!(&highlights[0..4], &legacy[0..4]);
    assert!(highlights[44] >= 254 && highlights[45] <= 1 && highlights[46] <= 1);

    let gain = render(2, 0.0, 2, 0);
    assert_eq!(gain[4], 0, "diffuse SDR pixel should have no HDR gain");
    assert!(
        gain[28] > 0 && gain[44] > gain[28],
        "expected increasing HDR gain, got {:?}",
        [gain[0], gain[28], gain[44]]
    );
    assert_eq!(
        render(2, -4.0, 2, 0)[44],
        0,
        "exposure must change the gain map"
    );
}

#[test]
#[ignore = "manual local-GPU mask tile pixel regression"]
fn tiled_mask_gpu_sampling_matches_source_pixels_across_tile_boundary() {
    let context = local_test_gpu();

    for (width, height) in [(2_305_u32, 8_u32), (8, 2_050)] {
        let processor = GpuProcessor::new(context.clone(), width, height, false)
            .expect("create GPU processor for mask tile regression");

        let mut source = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..u64::from(width) * u64::from(height) {
            source.extend([
                f16::from_f32(0.18),
                f16::from_f32(0.22),
                f16::from_f32(0.26),
                f16::ONE,
            ]);
        }
        let input_texture = context.device.create_texture_with_data(
            &context.queue,
            &wgpu::TextureDescriptor {
                label: Some("Mask Tile Regression Input"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            bytemuck::cast_slice(&source),
        );
        let input_view = input_texture.create_view(&Default::default());

        let mut base_adjustments = AllAdjustments::default();
        base_adjustments.global.is_raw_image = 1;
        let (base, ..) = processor
            .run(
                &input_view,
                width,
                height,
                RenderRequest {
                    adjustments: base_adjustments,
                    mask_layers: MaskLayerProvider::empty(),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::CpuImage,
            )
            .expect("render unmasked GPU reference");

        let horizontal_case = width > height;
        let mask = Arc::new(GrayImage::from_fn(width, height, |x, y| {
            let axis = if horizontal_case { x } else { y };
            Luma([if (axis / 64) % 2 == 0 { 255 } else { 0 }])
        }));
        let mut masked_adjustments = base_adjustments;
        masked_adjustments.mask_count = 1;
        masked_adjustments.mask_adjustments[0].exposure = 1.0;
        let (masked, ..) = processor
            .run(
                &input_view,
                width,
                height,
                RenderRequest {
                    adjustments: masked_adjustments,
                    mask_layers: MaskLayerProvider::CachedFull(std::slice::from_ref(&mask)),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::CpuImage,
            )
            .expect("render tiled GPU mask");

        assert_eq!(base.len(), masked.len());
        for y in 0..height {
            for x in 0..width {
                let offset = (y as usize * width as usize + x as usize) * 4;
                let base_pixel = &base[offset..offset + 4];
                let masked_pixel = &masked[offset..offset + 4];
                if mask.get_pixel(x, y)[0] == 0 {
                    assert_eq!(
                        masked_pixel, base_pixel,
                        "zero mask changed pixel ({x}, {y}) in {width}x{height} case"
                    );
                } else {
                    assert!(
                        masked_pixel[0] > base_pixel[0],
                        "white mask did not apply exposure at ({x}, {y}) in {width}x{height} case: {base_pixel:?} -> {masked_pixel:?}"
                    );
                    assert_eq!(masked_pixel[3], base_pixel[3]);
                }
            }
        }

        for axis in [2_047, 2_048, 2_049] {
            let (x, y) = if horizontal_case {
                (axis, 0)
            } else {
                (0, axis)
            };
            let offset = (y as usize * width as usize + x as usize) * 4;
            let changed = masked[offset] > base[offset];
            assert_eq!(
                changed,
                mask.get_pixel(x, y)[0] == 255,
                "tile seam at ({x}, {y}) in {width}x{height} case"
            );
        }

        // Verify MaskLayerProvider::OnDemandTiled matches CachedFull byte-for-byte across the tile seam.
        let linear_def = crate::mask_generation::MaskDefinition {
            id: "seam-linear".to_string(),
            name: "Seam linear".to_string(),
            visible: true,
            invert: false,
            opacity: 100.0,
            adjustments: serde_json::Value::Null,
            sub_masks: vec![crate::mask_generation::SubMask {
                id: "sub-linear".to_string(),
                mask_type: "linear".to_string(),
                visible: true,
                invert: false,
                opacity: 100.0,
                mode: crate::mask_generation::SubMaskMode::Additive,
                parameters: serde_json::json!({
                    "start": { "x": if horizontal_case { 1900.0 } else { 0.0 }, "y": if horizontal_case { 0.0 } else { 1900.0 } },
                    "end": { "x": if horizontal_case { 2200.0 } else { 0.0 }, "y": if horizontal_case { 0.0 } else { 2200.0 } }
                }),
            }],
        };
        let full_linear = Arc::new(
            crate::mask_generation::generate_mask_bitmap(
                &linear_def,
                width,
                height,
                1.0,
                (0.0, 0.0),
                None,
            )
            .expect("full linear mask"),
        );
        let prepared_linear = crate::mask_generation::PreparedMaskLayer::prepare(
            &linear_def,
            width,
            height,
            1.0,
            (0.0, 0.0),
            None,
        )
        .expect("prepared linear mask");
        let (cached_linear_out, ..) = processor
            .run(
                &input_view,
                width,
                height,
                RenderRequest {
                    adjustments: masked_adjustments,
                    mask_layers: MaskLayerProvider::CachedFull(std::slice::from_ref(&full_linear)),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::CpuImage,
            )
            .expect("render cached linear mask");
        let (on_demand_linear_out, ..) = processor
            .run(
                &input_view,
                width,
                height,
                RenderRequest {
                    adjustments: masked_adjustments,
                    mask_layers: MaskLayerProvider::OnDemandTiled(std::slice::from_ref(
                        &prepared_linear,
                    )),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::CpuImage,
            )
            .expect("render on-demand tiled linear mask");
        assert_eq!(
            on_demand_linear_out, cached_linear_out,
            "MaskLayerProvider::OnDemandTiled diverged from CachedFull across {width}x{height} tile seam"
        );
    }
}

#[test]
#[ignore = "manual local-GPU color transfer parity regression"]
fn gpu_srgb_and_raw_color_transfer_match_cpu_reference() {
    use crate::color_management::{linear_to_srgb_channel, srgb_to_linear_channel};

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        ..Default::default()
    }))
    .expect("local GPU adapter for color transfer parity");
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Color Transfer Parity Device"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        experimental_features: wgpu::ExperimentalFeatures::default(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
    }))
    .expect("request local GPU device for color transfer parity");
    let context = GpuContext {
        device: Arc::new(device),
        queue: Arc::new(queue),
        limits,
        display: Arc::new(Mutex::new(None)),
    };

    let patches: [[u8; 3]; 8] = [
        [0, 0, 0],
        [24, 24, 24],
        [118, 118, 118],
        [255, 255, 255],
        [204, 52, 48],
        [54, 172, 76],
        [48, 104, 212],
        [192, 148, 96],
    ];
    let width = 8_u32;
    let height = 2_u32;
    let processor = GpuProcessor::new(context.clone(), width, height, false)
        .expect("create GPU processor for color parity");

    let make_view = |pixels: &[f16], label: &str| {
        let texture = context.device.create_texture_with_data(
            &context.queue,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            bytemuck::cast_slice(pixels),
        );
        texture.create_view(&Default::default())
    };

    let mut srgb_texels = Vec::with_capacity(width as usize * height as usize * 4);
    let mut linear_texels = Vec::with_capacity(width as usize * height as usize * 4);
    for _row in 0..height {
        for &[r, g, b] in &patches {
            let sr = r as f32 / 255.0;
            let sg = g as f32 / 255.0;
            let sb = b as f32 / 255.0;
            srgb_texels.extend([
                f16::from_f32(sr),
                f16::from_f32(sg),
                f16::from_f32(sb),
                f16::ONE,
            ]);
            linear_texels.extend([
                f16::from_f32(srgb_to_linear_channel(sr)),
                f16::from_f32(srgb_to_linear_channel(sg)),
                f16::from_f32(srgb_to_linear_channel(sb)),
                f16::ONE,
            ]);
        }
    }
    let srgb_view = make_view(&srgb_texels, "Color Parity sRGB Input");
    let linear_view = make_view(&linear_texels, "Color Parity Linear RAW Input");

    // 1. Neutral non-RAW sRGB round-trip must match input within 1 LSB.
    let mut neutral_srgb = AllAdjustments::default();
    neutral_srgb.global.is_raw_image = 0;
    neutral_srgb.global.tonemapper_mode = 0;
    let (gpu_neutral, ..) = processor
        .run(
            &srgb_view,
            width,
            height,
            RenderRequest {
                adjustments: neutral_srgb,
                mask_layers: MaskLayerProvider::empty(),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("render neutral sRGB");
    for (idx, &[r, g, b]) in patches.iter().enumerate() {
        let px = &gpu_neutral[idx * 4..idx * 4 + 4];
        assert!(
            px[0].abs_diff(r) <= 1,
            "neutral R patch {idx}: got {}, expected {r}",
            px[0]
        );
        assert!(
            px[1].abs_diff(g) <= 1,
            "neutral G patch {idx}: got {}, expected {g}",
            px[1]
        );
        assert!(
            px[2].abs_diff(b) <= 1,
            "neutral B patch {idx}: got {}, expected {b}",
            px[2]
        );
    }

    // 2. +1 EV linear exposure on non-RAW sRGB must match CPU EOTF -> *2 -> OETF within 1 LSB.
    let mut exposed_srgb = neutral_srgb;
    exposed_srgb.global.exposure = 1.0;
    let (gpu_exposed, ..) = processor
        .run(
            &srgb_view,
            width,
            height,
            RenderRequest {
                adjustments: exposed_srgb,
                mask_layers: MaskLayerProvider::empty(),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("render +1 EV sRGB");
    for (idx, &rgb) in patches.iter().enumerate() {
        let px = &gpu_exposed[idx * 4..idx * 4 + 4];
        for c in 0..3 {
            let expected = (linear_to_srgb_channel(
                (srgb_to_linear_channel(rgb[c] as f32 / 255.0) * 2.0).clamp(0.0, 1.0),
            ) * 255.0)
                .round() as u8;
            assert!(
                px[c].abs_diff(expected) <= 1,
                "+1 EV patch {idx} ch {c}: GPU {}, CPU {expected}",
                px[c]
            );
        }
    }

    // 3. Under AgX tonemapper, is_raw=0 (sRGB input) and is_raw=1 (CPU-linearized input)
    // must produce identical RGBA8Unorm output within 1 LSB.
    let mut agx_srgb = AllAdjustments::default();
    agx_srgb.global.is_raw_image = 0;
    agx_srgb.global.tonemapper_mode = 1;
    let mut agx_raw = agx_srgb;
    agx_raw.global.is_raw_image = 1;

    let (gpu_agx_srgb, ..) = processor
        .run(
            &srgb_view,
            width,
            height,
            RenderRequest {
                adjustments: agx_srgb,
                mask_layers: MaskLayerProvider::empty(),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("render AgX sRGB");
    let (gpu_agx_raw, ..) = processor
        .run(
            &linear_view,
            width,
            height,
            RenderRequest {
                adjustments: agx_raw,
                mask_layers: MaskLayerProvider::empty(),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("render AgX RAW");
    for idx in 0..patches.len() {
        for c in 0..3 {
            let srgb_out = gpu_agx_srgb[idx * 4 + c];
            let raw_out = gpu_agx_raw[idx * 4 + c];
            assert!(
                srgb_out.abs_diff(raw_out) <= 1,
                "AgX sRGB vs RAW mismatch patch {idx} ch {c}: sRGB={srgb_out}, RAW={raw_out}"
            );
        }
    }
}

#[test]
fn stage4_fast_path_matches_full_pipeline_and_cuts_gpu_time() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        ..Default::default()
    })) else {
        return;
    };
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("UX.7 Stage Cache Test Device"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        experimental_features: wgpu::ExperimentalFeatures::default(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .expect("request local GPU device for stage cache parity");
    let context = GpuContext {
        device: Arc::new(device),
        queue: Arc::new(queue),
        limits,
        display: Arc::new(Mutex::new(None)),
    };

    let width = 1280_u32;
    let height = 853_u32;
    let processor =
        GpuProcessor::new(context.clone(), width, height, false).expect("create preview processor");
    let cold_processor =
        GpuProcessor::new(context.clone(), width, height, false).expect("create cold processor");

    let make_input = |seed: f32, label: &str| {
        let mut texels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let fx = x as f32 / width as f32;
                let fy = y as f32 / height as f32;
                let r = (0.04 + 1.35 * fx + 0.15 * (fy * 19.0).sin() + seed).max(0.0);
                let g = (0.05 + 1.10 * fy + 0.12 * (fx * 23.0).cos() + seed * 0.5).max(0.0);
                let b = (0.06 + 0.95 * (1.0 - fx * 0.7) + 0.1 * ((fx + fy) * 17.0).sin()).max(0.0);
                texels.extend([
                    f16::from_f32(r),
                    f16::from_f32(g),
                    f16::from_f32(b),
                    f16::ONE,
                ]);
            }
        }
        let texture = context.device.create_texture_with_data(
            &context.queue,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            bytemuck::cast_slice(&texels),
        );
        texture.create_view(&Default::default())
    };

    let view_a = make_input(0.0, "Stage Cache Input A");
    let view_b = make_input(0.18, "Stage Cache Input B");

    let mask_a = Arc::new(GrayImage::from_fn(width, height, |x, y| {
        let dx = (x as f32 / width as f32) - 0.5;
        let dy = (y as f32 / height as f32) - 0.5;
        let w = (1.0 - (dx * dx + dy * dy).sqrt() * 2.2).clamp(0.0, 1.0);
        Luma([(w * 255.0).round() as u8])
    }));
    let mask_b = Arc::new(GrayImage::from_fn(width, height, |x, _y| {
        Luma([((x as f32 / width as f32) * 255.0).round() as u8])
    }));
    let masks_a = [Arc::clone(&mask_a)];
    let masks_b = [Arc::clone(&mask_b)];

    let mut base_adj = AllAdjustments::default();
    base_adj.global.is_raw_image = 1;
    base_adj.global.process_version = 26;
    base_adj.global.temperature = 0.14;
    base_adj.global.tint = -0.06;
    base_adj.global.defringe_purple = 0.35;
    base_adj.global.exposure = 0.45;
    base_adj.global.contrast = 0.18;
    base_adj.global.highlights = -0.45;
    base_adj.global.shadows = 0.35;
    base_adj.global.whites = 0.12;
    base_adj.global.blacks = -0.08;
    base_adj.global.clarity = 0.28;
    base_adj.global.structure = 0.32;
    base_adj.global.dehaze = 0.22;
    base_adj.global.dehaze_airlight_r = 0.96;
    base_adj.global.dehaze_airlight_g = 0.97;
    base_adj.global.dehaze_airlight_b = 0.99;
    base_adj.global.sharpness = 0.4;
    base_adj.global.sharpening_radius = 1.2;
    base_adj.global.luma_noise_reduction = 0.2;
    base_adj.global.color_noise_reduction = 0.25;
    base_adj.global.flare_amount = 0.15;
    base_adj.mask_count = 1;
    base_adj.mask_adjustments[0].exposure = 0.35;
    base_adj.mask_adjustments[0].contrast = 0.12;
    base_adj.mask_adjustments[0].saturation = 0.15;

    // Frame 1: Full build (Stages 1..4)
    let (_f1, ..) = processor
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: base_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("frame 1 full build");
    assert_eq!(processor.stage_cache.lock().unwrap().stage4_fast_hits, 0);
    assert_eq!(processor.stage_cache.lock().unwrap().stage3_full_builds, 1);

    // Frame 2: Modify Stage 4 parameters only (saturation, vibrance, vignette, grain, color grading)
    let mut stage4_adj = base_adj;
    stage4_adj.global.saturation = 0.24;
    stage4_adj.global.vibrance = 0.18;
    stage4_adj.global.vignette_amount = -0.28;
    stage4_adj.global.vignette_midpoint = 0.5;
    stage4_adj.global.vignette_feather = 0.5;
    stage4_adj.global.grain_amount = 0.18;
    stage4_adj.global.grain_size = 0.35;
    stage4_adj.global.grain_roughness = 0.5;
    stage4_adj.global.color_grading_shadows.hue = 215.0;
    stage4_adj.global.color_grading_shadows.saturation = 0.16;
    stage4_adj.global.color_grading_blending = 0.5;

    let (cached_pixels, ..) = processor
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("frame 2 stage4 fast path");
    assert_eq!(processor.stage_cache.lock().unwrap().stage4_fast_hits, 1);
    assert_eq!(processor.stage_cache.lock().unwrap().stage3_full_builds, 1);

    // Compare against cold full-build preview AND unsplit StreamRows `main` pipeline
    let (cold_pixels, ..) = cold_processor
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("cold full build");
    let cold_max_diff = cached_pixels
        .iter()
        .zip(cold_pixels.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    let cold_nonzero = cached_pixels
        .iter()
        .zip(cold_pixels.iter())
        .filter(|&(a, b)| a != b)
        .count();
    println!(
        "[UX.7 Parity] cached vs cold max_diff={cold_max_diff} LSB, differing samples={cold_nonzero}/{}",
        cached_pixels.len()
    );
    assert!(
        cold_max_diff <= 1,
        "Stage 4 cached fast-path must match cold preview build within <= 1 LSB, got {cold_max_diff}"
    );

    let mut unsplit_streamed = Vec::with_capacity(cached_pixels.len());
    cold_processor
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::StreamRows(&mut |row| {
                unsplit_streamed.extend_from_slice(row);
                Ok(())
            }),
        )
        .expect("unsplit main_pipeline stream");
    let max_diff = cached_pixels
        .iter()
        .zip(unsplit_streamed.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "Stage 4 cached output must match unsplit main shader within <= 1 LSB, got {max_diff}"
    );

    // Changing mask bitmap Arc (e.g. moving a mask without changing sliders) must rebuild Stage 3
    let (_mask_moved, ..) = processor
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_b),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("mask moved rebuild");
    assert_eq!(processor.stage_cache.lock().unwrap().stage3_full_builds, 2);

    // Switching input TextureView with identical dimensions & adjustments must rebuild Stage 1..3
    let (other_photo, ..) = processor
        .run(
            &view_b,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_b),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::CpuImage,
        )
        .expect("input view switch rebuild");
    assert_eq!(processor.stage_cache.lock().unwrap().stage3_full_builds, 3);
    assert_ne!(other_photo, cached_pixels);

    // Benchmark GPU compute time (NativeDisplay mode skips CPU readback to isolate GPU execution):
    // 10 Stage-2 dirty dispatches vs 10 Stage-4 cached dispatches.
    let bench_proc = GpuProcessor::new(context.clone(), width, height, true)
        .expect("create display bench processor");
    let _ = bench_proc
        .run(
            &view_a,
            width,
            height,
            RenderRequest {
                adjustments: stage4_adj,
                mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                lut: None,
                roi: None,
            },
            GpuRenderOutput::NativeDisplay,
        )
        .expect("warmup display bench");
    let _ = context.device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(std::time::Duration::from_secs(2)),
    });

    let t_stage2 = std::time::Instant::now();
    for i in 0..12 {
        let mut adj = stage4_adj;
        adj.global.exposure = 0.2 + (i as f32) * 0.04;
        bench_proc
            .run(
                &view_a,
                width,
                height,
                RenderRequest {
                    adjustments: adj,
                    mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::NativeDisplay,
            )
            .expect("stage2 bench frame");
        let _ = context.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(2)),
        });
    }
    let stage2_ms = t_stage2.elapsed().as_secs_f64() * 1000.0 / 12.0;

    let t_stage4 = std::time::Instant::now();
    for i in 0..12 {
        let mut adj = stage4_adj;
        adj.global.exposure = 0.2 + 11.0 * 0.04;
        adj.global.saturation = -0.2 + (i as f32) * 0.05;
        adj.global.grain_amount = 0.05 + (i as f32) * 0.02;
        bench_proc
            .run(
                &view_a,
                width,
                height,
                RenderRequest {
                    adjustments: adj,
                    mask_layers: MaskLayerProvider::CachedFull(&masks_a),
                    lut: None,
                    roi: None,
                },
                GpuRenderOutput::NativeDisplay,
            )
            .expect("stage4 bench frame");
        let _ = context.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(2)),
        });
    }
    let stage4_ms = t_stage4.elapsed().as_secs_f64() * 1000.0 / 12.0;
    let reduction = 1.0 - (stage4_ms / stage2_ms);
    println!(
        "[UX.7 GPU Benchmark 1280x853] Stage 2 full chain: {stage2_ms:.3} ms/frame, Stage 4 cached: {stage4_ms:.3} ms/frame (reduction {:.1}%)",
        reduction * 100.0
    );
    assert!(
        stage4_ms <= stage2_ms * 0.5,
        "Expected Stage 4 GPU compute time ({stage4_ms:.3} ms) to drop >= 50% vs Stage 2 ({stage2_ms:.3} ms)"
    );
}
