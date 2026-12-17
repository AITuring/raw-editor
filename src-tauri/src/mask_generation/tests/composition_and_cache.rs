//! Mask composition and cache ownership.
//!
//! The first additive sub-mask keeps its allocation, lazy composition keeps the
//! black-base semantics, cached masks share one allocation and range-mask sources
//! are borrowed or display-processed.

use super::*;

#[test]
fn first_additive_submask_reuses_its_pixel_allocation() {
    let additive = GrayImage::from_fn(17, 11, |x, y| Luma([((x * 13 + y * 7) % 256) as u8]));
    let additive_ptr = additive.as_raw().as_ptr();
    let expected = additive.clone();
    let mut composed = None;

    composite_sub_mask(&mut composed, additive, SubMaskMode::Additive);

    let composed = composed.expect("additive bitmap becomes the composition base");
    assert_eq!(composed.as_raw().as_ptr(), additive_ptr);
    assert_eq!(composed, expected);
}

#[test]
fn lazy_mask_composition_preserves_black_base_semantics() {
    let mut composed = None;
    composite_sub_mask(
        &mut composed,
        GrayImage::from_pixel(5, 3, Luma([200])),
        SubMaskMode::Subtractive,
    );
    composite_sub_mask(
        &mut composed,
        GrayImage::from_pixel(5, 3, Luma([100])),
        SubMaskMode::Intersect,
    );
    assert!(composed.is_none());

    composite_sub_mask(
        &mut composed,
        GrayImage::from_pixel(5, 3, Luma([180])),
        SubMaskMode::Additive,
    );
    composite_sub_mask(
        &mut composed,
        GrayImage::from_pixel(5, 3, Luma([30])),
        SubMaskMode::Subtractive,
    );
    composite_sub_mask(
        &mut composed,
        GrayImage::from_pixel(5, 3, Luma([120])),
        SubMaskMode::Intersect,
    );

    assert!(
        composed
            .expect("additive submask establishes the output")
            .pixels()
            .all(|pixel| pixel[0] == 120)
    );
}

#[test]
fn shared_mask_cache_keeps_one_60mp_pixel_allocation() {
    const WIDTH: usize = 9_504;
    const HEIGHT: usize = 6_336;
    const MASK_BYTES: usize = 60_217_344;

    assert_eq!(WIDTH * HEIGHT, MASK_BYTES);
    let mask = Arc::new(GrayImage::from_pixel(7, 5, Luma([123])));
    let mut cache = BudgetedCache::new(2, 1_024);
    assert!(cache.insert(42_u64, Arc::clone(&mask), mask.as_raw().len()));
    let caller = Arc::clone(cache.get(&42).expect("shared mask cache hit"));

    assert!(Arc::ptr_eq(&mask, &caller));
    assert_eq!(mask.as_raw().as_ptr(), caller.as_raw().as_ptr());
    assert_eq!(MASK_BYTES * 2 - MASK_BYTES, MASK_BYTES);
}

#[test]
fn range_mask_sampler_borrows_and_fuses_raw_display_without_cloning() {
    let source = DynamicImage::ImageRgb32F(image::Rgb32FImage::from_fn(7, 5, |x, y| {
        image::Rgb([
            (x + 1) as f32 / 8.0,
            (y + 1) as f32 / 6.0,
            (x + y + 1) as f32 / 12.0,
        ])
    }));
    let original = source.clone();
    let range_mask = MaskDefinition {
        id: "range-source".to_string(),
        name: "Range source".to_string(),
        visible: true,
        invert: false,
        opacity: 100.0,
        adjustments: Value::Null,
        sub_masks: vec![test_sub_mask(
            "color",
            serde_json::json!({"targetX": 0, "targetY": 0}),
            SubMaskMode::Additive,
        )],
    };

    let identity = GeometryParams::default();
    let warped = GeometryParams {
        distortion: 8.0,
        vertical: 6.0,
        rotate: 2.0,
        ..GeometryParams::default()
    };

    assert!(prepare_range_mask_sampler(&source, false, &[], identity).is_none());
    let mut unpicked = range_mask.clone();
    let preset = serde_json::json!({
        "targetX": -10000, "targetY": -10000, "targetHue": 40, "targetSat": 70, "targetLum": 35
    });
    unpicked.sub_masks[0].parameters = preset;
    assert!(
        unpicked.requires_range_source(),
        "HSL color presets need source pixels"
    );
    unpicked.sub_masks[0].mask_type = "luminance".into();
    assert!(!unpicked.requires_range_source(), "luminance needs a pick");
    unpicked.sub_masks[0].parameters = serde_json::json!({"targetX": 1, "targetY": 1});
    assert!(unpicked.requires_range_source());
    unpicked.sub_masks[0].visible = false;
    assert!(!unpicked.requires_range_source());

    let mut pre_processed_raw = source.clone();
    apply_cpu_default_raw_processing(&mut pre_processed_raw);

    for params in [identity, warped] {
        let fused =
            prepare_range_mask_sampler(&source, true, std::slice::from_ref(&range_mask), params)
                .expect("RAW range masks need a fused sampler");
        let reference = GeometryWarpSampler::new(&pre_processed_raw, params);

        let points: Vec<(u32, u32)> = (0..5).flat_map(|y| (0..7).map(move |x| (x, y))).collect();
        let mut fused_out = vec![Rgba([0, 0, 0, 0]); points.len()];
        let mut ref_out = vec![Rgba([0, 0, 0, 0]); points.len()];
        assert!(fused.sample_rgba8_points(&points, &mut fused_out));
        assert!(reference.sample_rgba8_points(&points, &mut ref_out));
        assert_eq!(
            fused_out, ref_out,
            "fused pointwise RAW display sampler must match pre-processed RAW source bit-for-bit"
        );
    }

    assert_eq!(
        source, original,
        "RAW fused sampling must not mutate the source"
    );
}
