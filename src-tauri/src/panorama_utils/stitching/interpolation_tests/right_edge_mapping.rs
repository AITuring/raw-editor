//! 2B.14: the blended local/global source mapping must stay monotone at the
//! source border. A right-edge vertical band whose local model lies left of
//! the global model used to switch from the blend to the bare local sample as
//! soon as the global sample left the source, folding the map backwards.

use super::*;

fn right_edge_sampling(local_offset_px: f64) -> FocusSourceSampling {
    let info = geometry_test_image(0, None);
    // Band homography maps source -> world. Translating by +offset makes the
    // band inverse return `world - offset`, i.e. the local sample sits
    // `offset` source pixels left of the global one.
    let warp = FocusLayerWarp {
        bands: vec![crate::panorama_stitching::FocusWarpBand {
            homographies: HashMap::from([(
                0,
                Matrix3::new(1.0, 0.0, local_offset_px, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0),
            )]),
            source_ranges: HashMap::from([(0, (0.0, 1.0))]),
            source_x_ranges: HashMap::from([(0, (0.96, 1.0))]),
            relax_foreground_seam: false,
            foreground_only: false,
            physical_edge: true,
        }],
    };
    FocusSourceSampling::for_test(&info, &Matrix3::identity(), Projection::Planar, Some(&warp))
}

fn row(sampling: &FocusSourceSampling, y: f64) -> Vec<(f64, Option<Point2<f64>>)> {
    (900..1_060)
        .map(|x| {
            let x = f64::from(x);
            (x, sampling.source_point(Point3::new(x, y, 1.0)))
        })
        .collect()
}

#[test]
fn right_edge_band_blend_is_monotone_after_the_global_sample_leaves_the_source() {
    // 8 px offset over a 20 px half ramp keeps the in-band blend slope at
    // 1 - 8/20 = 0.6, so any non-positive step below is the border switch.
    let sampling = right_edge_sampling(8.0);
    let samples = row(&sampling, 400.0);
    let mapped = samples
        .iter()
        .filter_map(|(x, point)| point.map(|point| (*x, point)))
        .collect::<Vec<_>>();
    assert!(
        mapped.iter().any(|(x, _)| *x >= 1_000.0),
        "blend must still cover targets past the global border"
    );
    for pair in mapped.windows(2) {
        let ((x0, p0), (x1, p1)) = (pair[0], pair[1]);
        if x1 - x0 != 1.0 {
            continue;
        }
        let step = p1.x - p0.x;
        assert!(
            (0.5..=2.0).contains(&step),
            "source x must advance smoothly: target {x0}->{x1} source {}->{} (step {step})",
            p0.x,
            p1.x
        );
        assert!((p1.y - 400.0).abs() < 1e-9);
    }
    // Once the blended sample leaves the source the mapping ends; it must not
    // re-enter through the bare local sample.
    let first_gap = samples
        .iter()
        .position(|(x, point)| *x > 950.0 && point.is_none())
        .expect("mapping must end at the source border");
    assert!(
        samples[first_gap..]
            .iter()
            .all(|(_, point)| point.is_none())
    );
}

#[test]
fn band_corrections_within_the_limit_keep_the_original_blend_bits() {
    // Ramp half-width 0.02 * 1000 = 20 px, so the limit is 5 px. A 4 px
    // correction is inside it and must use the original expression.
    let sampling = right_edge_sampling(4.0);
    let target = Point3::new(975.0, 300.0, 1.0);
    let global = 975.0;
    let local = 971.0;
    // Same expressions as `FocusSourceSampling::mapping`.
    let normalized = local / 1_000.0;
    let span = (1.0f64 - 0.96).max(1e-6);
    let center = (0.96f64 + 1.0) * 0.5;
    let strength = (1.0 - (normalized - center).abs() / (span * 0.5)).clamp(0.0, 1.0);
    let expected = global * (1.0 - strength) + local * strength;
    let point = sampling.source_point(target).unwrap();
    assert_eq!(point.x.to_bits(), expected.to_bits());
    assert_eq!(point.y, 300.0);
    // No band touches the interior: the global inverse alone.
    assert_eq!(
        sampling.source_point(Point3::new(500.0, 300.0, 1.0)),
        Some(Point2::new(500.0, 300.0))
    );
}

#[test]
fn large_band_corrections_are_limited_to_a_quarter_of_the_ramp_half_width() {
    // A 40 px correction over a 20 px half ramp used to compress the map
    // by 1 - 40/20 < 0, i.e. fold it. Limited to 5 px it cannot compress
    // the global scale by more than a quarter.
    assert_eq!(
        super::super::focus_layers::MAXIMUM_BAND_CORRECTION_PER_RAMP_HALF_WIDTH,
        0.25
    );
    let sampling = right_edge_sampling(40.0);
    let limit = 0.25 * 0.02 * 1_000.0;
    let mapped = (900..1_100)
        .filter_map(|x| {
            let x = f64::from(x);
            sampling
                .source_point(Point3::new(x, 250.0, 1.0))
                .map(|point| (x, point))
        })
        .collect::<Vec<_>>();
    assert!(mapped.iter().any(|(x, _)| *x > 960.0));
    for (x, point) in &mapped {
        assert!(
            *x - point.x <= limit + 1e-9,
            "correction at {x} exceeds the limit"
        );
        assert!(point.x <= *x + 1e-9);
    }
    for pair in mapped.windows(2) {
        let ((x0, p0), (x1, p1)) = (pair[0], pair[1]);
        if x1 - x0 != 1.0 {
            continue;
        }
        let step = p1.x - p0.x;
        assert!(step >= 0.75 - 1e-9, "target {x0}->{x1}: source step {step}");
    }
}
