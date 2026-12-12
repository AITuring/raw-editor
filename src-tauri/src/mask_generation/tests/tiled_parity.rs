//! Tiled mask generation against full-frame generation.
//!
//! Programmatic, brush, flow, geometry, sampled-color, luminance and AI masks match
//! across tile seams with exact halos; routing tiles only supported non-empty
//! sub-masks.

use super::*;

fn grayscale_png_data_url(image: &GrayImage) -> String {
    let mut encoded = Cursor::new(Vec::new());
    image
        .write_to(&mut encoded, ImageFormat::Png)
        .expect("encode deterministic AI mask fixture");
    format!(
        "data:image/png;base64,{}",
        general_purpose::STANDARD.encode(encoded.get_ref())
    )
}

fn brush_parameters(flow: bool) -> Value {
    let first_line = if flow {
        serde_json::json!({
            "tool": "brush",
            "brushSize": 29.0,
            "feather": 0.37,
            "flow": 42.0,
            "points": [{ "x": 8.0, "y": 12.0 }, { "x": 128.0, "y": 91.0 }]
        })
    } else {
        serde_json::json!({
            "tool": "brush",
            "brushSize": 29.0,
            "feather": 0.37,
            "points": [{ "x": 8.0, "y": 12.0 }, { "x": 128.0, "y": 91.0 }]
        })
    };
    let eraser_line = if flow {
        serde_json::json!({
            "tool": "eraser",
            "brushSize": 17.0,
            "feather": 0.61,
            "flow": 73.0,
            "points": [{ "x": 76.0, "y": 5.0 }, { "x": 65.0, "y": 104.0 }]
        })
    } else {
        serde_json::json!({
            "tool": "eraser",
            "brushSize": 17.0,
            "feather": 0.61,
            "points": [{ "x": 76.0, "y": 5.0 }, { "x": 65.0, "y": 104.0 }]
        })
    };
    serde_json::json!({ "lines": [first_line, eraser_line] })
}

#[test]
fn tiled_programmatic_and_brush_composition_matches_full_frame_across_seams() {
    const WIDTH: u32 = 141;
    const HEIGHT: u32 = 109;
    const TEST_TILE_EDGE: u32 = 64;
    const SCALE: f32 = 1.25;
    const CROP_OFFSET: (f32, f32) = (11.5, 7.25);

    let cases = [
        (
            "radial",
            serde_json::json!({
                "centerX": 61.0,
                "centerY": 47.0,
                "radiusX": 54.0,
                "radiusY": 31.0,
                "rotation": 23.0,
                "feather": 0.41
            }),
        ),
        (
            "linear",
            serde_json::json!({
                "startX": 17.0,
                "startY": 19.0,
                "endX": 119.0,
                "endY": 88.0,
                "range": 38.0
            }),
        ),
        ("brush", brush_parameters(false)),
        ("clone", brush_parameters(false)),
        ("heal", brush_parameters(false)),
        ("flow", brush_parameters(true)),
        ("all", serde_json::json!({})),
    ];
    let modes = [
        SubMaskMode::Additive,
        SubMaskMode::Subtractive,
        SubMaskMode::Intersect,
    ];

    for (mask_type, parameters) in cases {
        for mode in modes {
            let sub_mask = test_sub_mask(mask_type, parameters.clone(), mode);
            let base = GrayImage::from_fn(WIDTH, HEIGHT, |x, y| {
                Luma([x.wrapping_mul(11).wrapping_add(y * 7) as u8])
            });

            let mut expected = (mode != SubMaskMode::Additive).then(|| base.clone());
            let mut full_sub_mask =
                generate_sub_mask_bitmap(&sub_mask, WIDTH, HEIGHT, SCALE, CROP_OFFSET, None)
                    .expect("test mask type should rasterize");
            apply_sub_mask_modifiers(&mut full_sub_mask, &sub_mask);
            composite_sub_mask(&mut expected, full_sub_mask, mode);

            let mut actual = (mode != SubMaskMode::Additive).then_some(base);
            composite_sub_mask_tiled_with_edge(
                &mut actual,
                &sub_mask,
                WIDTH,
                HEIGHT,
                SCALE,
                CROP_OFFSET,
                None,
                TEST_TILE_EDGE,
            );

            let actual = actual.expect("tiled composition output");
            let expected = expected.expect("full-frame composition output");
            let first_difference = actual
                .as_raw()
                .iter()
                .zip(expected.as_raw())
                .position(|(actual, expected)| actual != expected)
                .map(|index| {
                    (
                        index as u32 % WIDTH,
                        index as u32 / WIDTH,
                        actual.as_raw()[index],
                        expected.as_raw()[index],
                    )
                });
            assert_eq!(
                first_difference, None,
                "{mask_type} {mode:?} changed at a tile boundary"
            );
        }
    }
}

#[test]
fn first_brush_and_flow_submasks_match_full_frame_when_generated_in_tiles() {
    const WIDTH: u32 = 141;
    const HEIGHT: u32 = 109;

    for (mask_type, parameters) in [
        ("brush", brush_parameters(false)),
        ("flow", brush_parameters(true)),
    ] {
        let sub_mask = test_sub_mask(mask_type, parameters, SubMaskMode::Additive);
        let mut expected_sub_mask =
            generate_sub_mask_bitmap(&sub_mask, WIDTH, HEIGHT, 1.0, (0.0, 0.0), None)
                .expect("brush-like test mask should rasterize");
        apply_sub_mask_modifiers(&mut expected_sub_mask, &sub_mask);

        let mut actual = None;
        composite_sub_mask_tiled_with_edge(
            &mut actual,
            &sub_mask,
            WIDTH,
            HEIGHT,
            1.0,
            (0.0, 0.0),
            None,
            64,
        );

        assert_eq!(actual, Some(expected_sub_mask), "{mask_type}");
    }
}

#[test]
fn tiled_geometry_sampled_color_and_luminance_masks_match_full_frame_with_exact_halo() {
    const WIDTH: u32 = 141;
    const HEIGHT: u32 = 109;
    const TEST_TILE_EDGE: u32 = 37;
    const SCALE: f32 = 1.25;
    const CROP_OFFSET: (f32, f32) = (11.5, 7.25);

    let source_image = DynamicImage::ImageRgba8(RgbaImage::from_fn(181, 137, |x, y| {
        Rgba([
            x.wrapping_mul(17).wrapping_add(y * 3) as u8,
            x.wrapping_mul(5).wrapping_add(y * 19) as u8,
            x.wrapping_mul(11).wrapping_add(y * 7) as u8,
            255,
        ])
    }));
    let geometry_params = crate::image_processing::GeometryParams {
        distortion: 8.0,
        projection: 14.0,
        vertical: 9.0,
        horizontal: -7.0,
        rotate: 2.0,
        aspect: 3.0,
        scale: 98.0,
        x_offset: 1.0,
        y_offset: -1.0,
        lens_dist_k1: 0.008,
        tca_vr: 1.001,
        tca_vb: 0.999,
        vig_k1: -0.04,
        ..crate::image_processing::GeometryParams::default()
    };
    let warped = crate::image_processing::warp_image_geometry(&source_image, geometry_params);
    let range_source = GeometryWarpSampler::new(&source_image, geometry_params);
    let cases = [
        (
            "color",
            serde_json::json!({
                "targetX": 72.0,
                "targetY": 58.0,
                "tolerance": 72.0,
                "grow": 100.0,
                "feather": 100.0,
                "rotation": 17.0,
                "flipHorizontal": true,
                "flipVertical": false,
                "orientationSteps": 1
            }),
        ),
        (
            "luminance",
            serde_json::json!({
                "targetX": 113.0,
                "targetY": 41.0,
                "tolerance": 32.0,
                "grow": -100.0,
                "feather": 100.0,
                "rotation": -13.0,
                "flipHorizontal": false,
                "flipVertical": true,
                "orientationSteps": 2
            }),
        ),
    ];

    for (mask_type, parameters) in cases {
        for mode in [
            SubMaskMode::Additive,
            SubMaskMode::Subtractive,
            SubMaskMode::Intersect,
        ] {
            let sub_mask = test_sub_mask(mask_type, parameters.clone(), mode);
            let base = GrayImage::from_fn(WIDTH, HEIGHT, |x, y| {
                Luma([x.wrapping_mul(11).wrapping_add(y * 7) as u8])
            });

            let mut expected = (mode != SubMaskMode::Additive).then(|| base.clone());
            let mut full_sub_mask = generate_sub_mask_bitmap(
                &sub_mask,
                WIDTH,
                HEIGHT,
                SCALE,
                CROP_OFFSET,
                Some(&warped),
            )
            .expect("range mask should rasterize");
            let first_pixel = full_sub_mask.get_pixel(0, 0)[0];
            assert!(
                full_sub_mask.pixels().any(|pixel| pixel[0] != first_pixel),
                "{mask_type} fixture must exercise non-uniform pixels"
            );
            apply_sub_mask_modifiers(&mut full_sub_mask, &sub_mask);
            composite_sub_mask(&mut expected, full_sub_mask, mode);

            let mut actual = (mode != SubMaskMode::Additive).then_some(base);
            assert!(composite_sub_mask_tiled_with_edge(
                &mut actual,
                &sub_mask,
                WIDTH,
                HEIGHT,
                SCALE,
                CROP_OFFSET,
                Some(&range_source),
                TEST_TILE_EDGE,
            ));

            let actual = actual.expect("tiled composition output");
            let expected = expected.expect("full-frame composition output");
            let first_difference = actual
                .as_raw()
                .iter()
                .zip(expected.as_raw())
                .position(|(actual, expected)| actual != expected)
                .map(|index| {
                    (
                        index as u32 % WIDTH,
                        index as u32 / WIDTH,
                        actual.as_raw()[index],
                        expected.as_raw()[index],
                    )
                });
            assert_eq!(
                first_difference, None,
                "{mask_type} {mode:?} changed at an overlap seam"
            );
        }
    }
}

#[test]
fn tiled_ai_masks_match_full_frame_with_exact_halo_and_one_decoded_source() {
    const WIDTH: u32 = 141;
    const HEIGHT: u32 = 109;
    const TEST_TILE_EDGE: u32 = 37;
    const SCALE: f32 = 1.25;
    const CROP_OFFSET: (f32, f32) = (11.5, 7.25);

    let full_mask = GrayImage::from_fn(181, 137, |x, y| {
        Luma([x.wrapping_mul(17).wrapping_add(y.wrapping_mul(13)) as u8])
    });
    let data_url = grayscale_png_data_url(&full_mask);
    let binary_parameters = serde_json::json!({
        "startX": 12.0,
        "startY": 9.0,
        "endX": 128.0,
        "endY": 96.0,
        "maskDataBase64": data_url,
        "grow": 100.0,
        "feather": 100.0,
        "rotation": 17.0,
        "flipHorizontal": true,
        "flipVertical": false,
        "orientationSteps": 1
    });
    let cases = vec![
        ("ai-subject", binary_parameters.clone()),
        ("ai-foreground", binary_parameters.clone()),
        ("ai-sky", binary_parameters.clone()),
        ("quick-eraser", binary_parameters),
        (
            "ai-depth",
            serde_json::json!({
                "maskDataBase64": grayscale_png_data_url(&full_mask),
                "minDepth": 18.0,
                "maxDepth": 82.0,
                "minFade": 11.0,
                "maxFade": 9.0,
                "grow": -100.0,
                "feather": 60.0,
                "rotation": -13.0,
                "flipHorizontal": false,
                "flipVertical": true,
                "orientationSteps": 2
            }),
        ),
    ];

    for (mask_type, parameters) in cases {
        for mode in [
            SubMaskMode::Additive,
            SubMaskMode::Subtractive,
            SubMaskMode::Intersect,
        ] {
            let sub_mask = test_sub_mask(mask_type, parameters.clone(), mode);
            let base = GrayImage::from_fn(WIDTH, HEIGHT, |x, y| {
                Luma([x.wrapping_mul(11).wrapping_add(y * 7) as u8])
            });

            let mut expected = (mode != SubMaskMode::Additive).then(|| base.clone());
            let mut full_sub_mask =
                generate_sub_mask_bitmap(&sub_mask, WIDTH, HEIGHT, SCALE, CROP_OFFSET, None)
                    .expect("AI mask should decode and rasterize");
            let first_pixel = full_sub_mask.get_pixel(0, 0)[0];
            assert!(
                full_sub_mask.pixels().any(|pixel| pixel[0] != first_pixel),
                "{mask_type} fixture must exercise non-uniform pixels"
            );
            apply_sub_mask_modifiers(&mut full_sub_mask, &sub_mask);
            composite_sub_mask(&mut expected, full_sub_mask, mode);

            let mut actual = (mode != SubMaskMode::Additive).then_some(base);
            assert!(composite_sub_mask_tiled_with_edge(
                &mut actual,
                &sub_mask,
                WIDTH,
                HEIGHT,
                SCALE,
                CROP_OFFSET,
                None,
                TEST_TILE_EDGE,
            ));

            let actual = actual.expect("tiled AI composition output");
            let expected = expected.expect("full-frame AI composition output");
            let first_difference = actual
                .as_raw()
                .iter()
                .zip(expected.as_raw())
                .position(|(actual, expected)| actual != expected)
                .map(|index| {
                    (
                        index as u32 % WIDTH,
                        index as u32 / WIDTH,
                        actual.as_raw()[index],
                        expected.as_raw()[index],
                    )
                });
            assert_eq!(
                first_difference, None,
                "{mask_type} {mode:?} changed at an overlap seam"
            );
        }
    }
}

#[test]
fn tiled_generation_routes_supported_nonempty_submasks() {
    let radial = test_sub_mask("radial", serde_json::json!({}), SubMaskMode::Additive);
    assert!(!should_generate_sub_mask_in_tiles(&radial, false, 100, 80));
    assert!(should_generate_sub_mask_in_tiles(&radial, true, 100, 80));

    let brush = test_sub_mask("brush", brush_parameters(false), SubMaskMode::Additive);
    assert!(should_generate_sub_mask_in_tiles(&brush, false, 100, 80));

    let mut empty_brush = brush.clone();
    empty_brush.parameters = serde_json::json!({ "lines": [] });
    assert!(!should_generate_sub_mask_in_tiles(
        &empty_brush,
        false,
        100,
        80
    ));

    let mut hidden_brush = brush;
    hidden_brush.visible = false;
    assert!(!should_generate_sub_mask_in_tiles(
        &hidden_brush,
        true,
        100,
        80
    ));

    let color = test_sub_mask("color", serde_json::json!({}), SubMaskMode::Additive);
    assert!(!should_generate_sub_mask_in_tiles(&color, true, 100, 80));

    let mut color = test_sub_mask(
        "color",
        serde_json::json!({
            "targetX": 0.0,
            "targetY": 0.0,
            "grow": 0.0,
            "feather": 0.0
        }),
        SubMaskMode::Additive,
    );
    assert!(!should_generate_sub_mask_in_tiles(
        &color, false, 9_504, 6_336
    ));
    assert!(should_generate_sub_mask_in_tiles(
        &color, true, 9_504, 6_336
    ));
    color.parameters["feather"] = serde_json::json!(35.0);
    assert!(should_generate_sub_mask_in_tiles(
        &color, false, 9_504, 6_336
    ));

    let mut ai_subject = test_sub_mask(
        "ai-subject",
        serde_json::json!({ "grow": 0.0, "feather": 0.0 }),
        SubMaskMode::Additive,
    );
    assert!(!should_generate_sub_mask_in_tiles(
        &ai_subject,
        false,
        9_504,
        6_336
    ));
    assert!(should_generate_sub_mask_in_tiles(
        &ai_subject,
        true,
        9_504,
        6_336
    ));
    ai_subject.parameters["grow"] = serde_json::json!(50.0);
    assert!(should_generate_sub_mask_in_tiles(
        &ai_subject,
        false,
        9_504,
        6_336
    ));

    let ai_depth = test_sub_mask(
        "ai-depth",
        serde_json::json!({ "grow": 0.0, "feather": 15.0 }),
        SubMaskMode::Additive,
    );
    assert!(should_generate_sub_mask_in_tiles(
        &ai_depth, false, 9_504, 6_336
    ));
}

#[test]
fn prepared_mask_layer_on_demand_tiles_match_full_frame_byte_for_byte() {
    const WIDTH: u32 = 139;
    const HEIGHT: u32 = 107;
    const TILE: u32 = 41;
    const SCALE: f32 = 1.0;
    const CROP_OFFSET: (f32, f32) = (9.0, 5.0);

    let source_image = DynamicImage::ImageRgb8(image::RgbImage::from_fn(160, 128, |x, y| {
        image::Rgb([
            ((x * 11 + y * 5) % 256) as u8,
            ((x * 3 + y * 13) % 256) as u8,
            ((x * 7 + y * 9) % 256) as u8,
        ])
    }));
    let range_source = GeometryWarpSampler::new(
        &source_image,
        crate::image_processing::GeometryParams::default(),
    );

    let mask_def = MaskDefinition {
        id: "on-demand-composite".to_string(),
        name: "On-demand composite".to_string(),
        visible: true,
        invert: true,
        opacity: 82.0,
        adjustments: Value::Null,
        sub_masks: vec![
            test_sub_mask(
                "radial",
                serde_json::json!({
                    "center": { "x": 64.0, "y": 51.0 },
                    "radiusX": 46.0,
                    "radiusY": 32.0,
                    "feather": 35.0,
                    "rotation": 0.35
                }),
                SubMaskMode::Additive,
            ),
            test_sub_mask(
                "color",
                serde_json::json!({
                    "targetX": 52.0,
                    "targetY": 44.0,
                    "hueRange": 45.0,
                    "satRange": 55.0,
                    "lumRange": 50.0,
                    "falloff": 25.0,
                    "grow": 30.0,
                    "feather": 40.0
                }),
                SubMaskMode::Additive,
            ),
            test_sub_mask(
                "linear",
                serde_json::json!({
                    "start": { "x": 12.0, "y": 14.0 },
                    "end": { "x": 118.0, "y": 90.0 }
                }),
                SubMaskMode::Subtractive,
            ),
        ],
    };

    let expected = generate_mask_bitmap(
        &mask_def,
        WIDTH,
        HEIGHT,
        SCALE,
        CROP_OFFSET,
        Some(&range_source),
    )
    .expect("full-frame mask reference");

    let prepared = PreparedMaskLayer::prepare(
        &mask_def,
        WIDTH,
        HEIGHT,
        SCALE,
        CROP_OFFSET,
        Some(&range_source),
    )
    .expect("prepared on-demand mask layer");
    assert_eq!(prepared.dimensions(), (WIDTH, HEIGHT));

    let mut reconstructed = GrayImage::new(WIDTH, HEIGHT);
    let mut staging = Vec::new();
    let mut max_staging_capacity = 0usize;
    for ty in (0..HEIGHT).step_by(TILE as usize) {
        let th = (HEIGHT - ty).min(TILE);
        for tx in (0..WIDTH).step_by(TILE as usize) {
            let tw = (WIDTH - tx).min(TILE);
            prepared.rasterize_tile_into(tx, ty, tw, th, &mut staging);
            max_staging_capacity = max_staging_capacity.max(staging.capacity());
            assert_eq!(staging.len(), (tw * th) as usize);
            for row in 0..th {
                for col in 0..tw {
                    reconstructed.put_pixel(
                        tx + col,
                        ty + row,
                        Luma([staging[(row * tw + col) as usize]]),
                    );
                }
            }
        }
    }

    assert!(
        max_staging_capacity <= (TILE * TILE) as usize,
        "staging buffer must stay bounded to one tile: {max_staging_capacity}"
    );
    assert_eq!(
        reconstructed.as_raw(),
        expected.as_raw(),
        "PreparedMaskLayer::rasterize_tile_into must match full-frame generate_mask_bitmap byte-for-byte"
    );
}

#[test]
fn native_resolution_ai_mask_upsamples_smoothly_and_preserves_legacy_rredits_compatibility() {
    // 1. Native-resolution 32x24 mask representing a 160x120 logical canvas.
    let native_mask = GrayImage::from_fn(32, 24, |x, y| Luma([((x * 7 + y * 5) % 256) as u8]));
    let native_data_url = grayscale_png_data_url(&native_mask);
    let native_def = MaskDefinition {
        id: "native-ai".to_string(),
        name: "Native AI".to_string(),
        visible: true,
        invert: false,
        opacity: 100.0,
        adjustments: Value::Null,
        sub_masks: vec![test_sub_mask(
            "ai-foreground",
            serde_json::json!({
                "maskDataBase64": native_data_url,
                "sourceWidth": 160,
                "sourceHeight": 120,
                "rotation": 9.0,
                "flipHorizontal": true,
                "orientationSteps": 1,
                "grow": 25.0,
                "feather": 30.0
            }),
            SubMaskMode::Additive,
        )],
    };

    // Output dimensions after 90-degree rotation of 160x120 -> 120x160.
    let expected = generate_mask_bitmap(&native_def, 120, 160, 1.0, (0.0, 0.0), None)
        .expect("full-frame native AI mask");
    assert!(
        expected.pixels().any(|p| p[0] > 0) && expected.pixels().any(|p| p[0] < 255),
        "upsampled native AI mask must contain non-trivial gradient coverage"
    );

    let prepared = PreparedMaskLayer::prepare(&native_def, 120, 160, 1.0, (0.0, 0.0), None)
        .expect("prepared native AI mask layer");
    let mut reconstructed = GrayImage::new(120, 160);
    let mut staging = Vec::new();
    for ty in (0..160u32).step_by(43) {
        let th = (160 - ty).min(43);
        for tx in (0..120u32).step_by(43) {
            let tw = (120 - tx).min(43);
            prepared.rasterize_tile_into(tx, ty, tw, th, &mut staging);
            for r in 0..th {
                for c in 0..tw {
                    reconstructed.put_pixel(tx + c, ty + r, Luma([staging[(r * tw + c) as usize]]));
                }
            }
        }
    }
    assert_eq!(
        reconstructed.as_raw(),
        expected.as_raw(),
        "tiled PreparedMaskLayer must match full-frame native AI mask byte-for-byte"
    );

    // 2. Legacy .rredits mask WITHOUT sourceWidth/sourceHeight keeps 1:1 bitmap mapping.
    let legacy_mask = GrayImage::from_fn(24, 16, |x, y| {
        Luma([if x < 12 { 220 } else { 40 + y as u8 }])
    });
    // `test_sub_mask` defaults to an inverted 63% sub-mask; use identity
    // composition so the output exposes the raw 1:1 bitmap mapping.
    let mut legacy_sub_mask = test_sub_mask(
        "ai-sky",
        serde_json::json!({
            "maskDataBase64": grayscale_png_data_url(&legacy_mask),
            "grow": 0.0,
            "feather": 0.0
        }),
        SubMaskMode::Additive,
    );
    legacy_sub_mask.invert = false;
    legacy_sub_mask.opacity = 100.0;
    let legacy_def = MaskDefinition {
        id: "legacy-ai".to_string(),
        name: "Legacy AI".to_string(),
        visible: true,
        invert: false,
        opacity: 100.0,
        adjustments: Value::Null,
        sub_masks: vec![legacy_sub_mask],
    };
    let legacy_out = generate_mask_bitmap(&legacy_def, 24, 16, 1.0, (0.0, 0.0), None)
        .expect("legacy full-res AI mask");
    assert_eq!(legacy_out.as_raw(), legacy_mask.as_raw());
}

#[test]
fn preset_hsl_and_manual_picks_agree_across_full_and_tiled_masks() {
    let source = DynamicImage::ImageRgb8(image::RgbImage::from_fn(96, 16, |x, _| {
        image::Rgb([[76, 174, 61], [78, 142, 188], [197, 143, 119]][(x / 32) as usize])
    }));
    for (target, hue, sat, lum, tolerance) in [
        (0, 112, 48, 46, 42),
        (1, 205, 45, 52, 35),
        (2, 18, 40, 62, 24),
    ] {
        for picked in [false, true] {
            let mut params = serde_json::json!({
                "targetHue": hue, "targetSat": sat, "targetLum": lum, "tolerance": tolerance
            });
            if picked || target != 1 {
                params["targetX"] = (if picked { 48 } else { -10000 }).into();
                params["targetY"] = (if picked { 8 } else { -10000 }).into();
            }
            let mask: MaskDefinition = serde_json::from_value(serde_json::json!({
                "id": "range", "visible": true, "name":"range", "invert":false, "adjustments":{},
                "subMasks":[
                    {"id":"base","type":"all","visible":true,"mode":"additive","parameters":{}},
                    {"id":"color","type":"color","visible":true,"mode":"intersect","parameters":params}
                ]
            })).unwrap();
            let full = generate_mask_bitmap(&mask, 96, 16, 1.0, (0., 0.), Some(&source)).unwrap();
            let layer =
                PreparedMaskLayer::prepare(&mask, 96, 16, 1.0, (0., 0.), Some(&source)).unwrap();
            let mut tile = Vec::new();
            layer.rasterize_tile_into(8, 0, 80, 1, &mut tile);
            assert_eq!(tile, &full.as_raw()[8..88]);
            for i in 0..3 {
                let value = tile[8 + i * 32];
                if i == if picked { 1 } else { target } {
                    assert!(value > 220, "{target} {picked} {i} {value}");
                } else if !picked {
                    assert_eq!(value, 0);
                }
            }
        }
    }
}
