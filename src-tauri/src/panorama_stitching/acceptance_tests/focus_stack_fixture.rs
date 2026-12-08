//! The real focus-stack fixture harness run by tests/focus-stack-regression.mjs, its layered
//! native acceptance check, and the tests that read the alignment cache it writes.

use super::*;

fn verify_layered_native_acceptance(report: &stack_report::StackReport) -> Result<(), String> {
    use stack_report::{ClosureStatus, QualityGateVerdict, SelectedPath, ToneStatus};
    if report.selected_path != SelectedPath::LayeredVirtualTile {
        return Ok(());
    }
    if report.station_relations.connectivity.components != 1
        || report.closure.status != ClosureStatus::Converged
    {
        return Err("native station geometry is not connected and converged".into());
    }
    let criteria = &report.quality_gate.criteria;
    if report.quality_gate.verdict != QualityGateVerdict::Pass
        || criteria.len() != quality_gate::QUALITY_CRITERIA.len()
    {
        return Err("native output did not pass the complete quality gate".into());
    }
    for name in quality_gate::QUALITY_CRITERIA {
        let matches = criteria
            .iter()
            .filter(|criterion| criterion.name == name)
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(format!("missing or duplicate quality criterion: {name}"));
        }
        let criterion = matches[0];
        let criterion_specific_content_only = matches!(
            name,
            "mtf50_normalized" | "noise_sigma_ratio" | "boundary_stroke_alignment"
        ) && criterion.verdict
            == QualityGateVerdict::NotApplicable
            && criterion.technical_unmeasurable_count == 0;
        let accepted =
            criterion.verdict == QualityGateVerdict::Pass || criterion_specific_content_only;
        if !accepted {
            return Err(format!("native quality criterion failed: {name}"));
        }
    }
    let maximum = report.tone.boundary_delta_e.max;
    // C4 option C (2026-12-01): a degraded tone with a finite, recorded
    // boundary maximum is handed to the user's D4 review instead of being a
    // hard rejection. Identity/not-run tone and non-finite values still fail.
    let tone_review = report.tone.status == ToneStatus::Degraded
        && maximum.is_finite()
        && maximum > stack_report::TONE_BOUNDARY_DELTA_E_THRESHOLD;
    if tone_review {
        println!(
            "NATIVE_TONE_REVIEW_REQUIRED max={maximum:.6} boundaries={} threshold={}",
            report.tone.boundary_delta_e.violations.len(),
            stack_report::TONE_BOUNDARY_DELTA_E_THRESHOLD
        );
        return Ok(());
    }
    if report.tone.status != ToneStatus::Applied
        || !maximum.is_finite()
        || maximum > stack_report::TONE_BOUNDARY_DELTA_E_THRESHOLD
    {
        return Err(format!(
            "native tone boundary failed: {maximum:.6} Delta E00"
        ));
    }
    Ok(())
}

#[test]
fn native_acceptance_sends_degraded_tone_to_review_and_rejects_missing_tone() {
    let mut report = stack_report::StackReport::default();
    report.station_relations.connectivity.components = 1;
    report.closure.status = stack_report::ClosureStatus::Converged;
    report.quality_gate.verdict = stack_report::QualityGateVerdict::Pass;
    report.quality_gate.criteria = quality_gate::QUALITY_CRITERIA
        .iter()
        .map(|name| stack_report::QualityGateCriterionRecord {
            name: (*name).into(),
            verdict: stack_report::QualityGateVerdict::Pass,
            ..Default::default()
        })
        .collect();
    report.tone.status = stack_report::ToneStatus::Applied;
    assert!(verify_layered_native_acceptance(&report).is_ok());
    // C4 option C: a recorded degraded boundary is a D4 review item.
    report.tone.status = stack_report::ToneStatus::Degraded;
    report.tone.boundary_delta_e.max = 9.8;
    assert!(verify_layered_native_acceptance(&report).is_ok());
    // Non-finite evidence and tone that never ran are still rejections.
    report.tone.boundary_delta_e.max = f64::NAN;
    assert!(
        verify_layered_native_acceptance(&report)
            .unwrap_err()
            .contains("tone boundary failed")
    );
    for status in [
        stack_report::ToneStatus::Identity,
        stack_report::ToneStatus::NotRun,
    ] {
        report.tone.status = status;
        report.tone.boundary_delta_e.max = 0.0;
        assert!(
            verify_layered_native_acceptance(&report)
                .unwrap_err()
                .contains("tone boundary failed")
        );
    }
    // An applied tone above the threshold is inconsistent and still fails.
    report.tone.status = stack_report::ToneStatus::Applied;
    report.tone.boundary_delta_e.max = 2.0;
    assert!(verify_layered_native_acceptance(&report).is_err());
    report.tone.status = stack_report::ToneStatus::Applied;
    report.tone.boundary_delta_e.max = 0.0;
    let mtf = report
        .quality_gate
        .criteria
        .iter_mut()
        .find(|c| c.name == "mtf50_normalized")
        .unwrap();
    mtf.verdict = stack_report::QualityGateVerdict::NotApplicable;
    assert!(verify_layered_native_acceptance(&report).is_ok());
    report
        .quality_gate
        .criteria
        .iter_mut()
        .find(|c| c.name == "mtf50_normalized")
        .unwrap()
        .technical_unmeasurable_count = 1;
    assert!(verify_layered_native_acceptance(&report).is_err());

    // Content-specific NotApplicable is allowed by requirement 11.14(c),
    // but a diagnostic render cannot establish native resolution acceptance.
    report
        .quality_gate
        .criteria
        .iter_mut()
        .find(|c| c.name == "mtf50_normalized")
        .unwrap()
        .technical_unmeasurable_count = 0;
    for name in ["local_scale_median", "local_scale_pixel_ratio"] {
        let local = report
            .quality_gate
            .criteria
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap();
        local.diagnostic = true;
        local.verdict = stack_report::QualityGateVerdict::NotApplicable;
        assert!(
            verify_layered_native_acceptance(&report)
                .unwrap_err()
                .contains(name)
        );
        let local = report
            .quality_gate
            .criteria
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap();
        local.diagnostic = false;
        local.verdict = stack_report::QualityGateVerdict::Pass;
    }
}

#[test]
#[ignore = "renders one real station from the saved source alignment for native diagnostics"]
fn real_saved_capture_station_from_env() {
    use crate::formats::is_raw_file;
    use crate::panorama_utils::stack_pipeline::{focus_fuser, intra_station, tone};

    let _scope = degradation::begin_run_scope();
    // Match the production run boundary. Acquiring the scope serializes access;
    // it does not clear evidence left by an earlier diagnostic in this process.
    degradation::reset_run_ledger();
    intra_station::reset_run_records();
    focus_fuser::reset_run_records();
    stitching::reset_final_world_owner_oracle();
    residual_warp::reset_run_records();
    tone::reset_run_records();
    tone::reset_run_topology();
    topology::reset_run_topology();
    let started = Instant::now();
    let alignment_path =
        PathBuf::from(std::env::var("RAW_EDITOR_NATIVE_STATION_ALIGNMENT").unwrap());
    let cache: serde_json::Value =
        serde_json::from_slice(&fs::read(&alignment_path).unwrap()).unwrap();
    let station: usize = std::env::var("RAW_EDITOR_NATIVE_STATION_INDEX")
        .unwrap()
        .parse()
        .unwrap();
    let output = PathBuf::from(std::env::var("RAW_EDITOR_NATIVE_STATION_OUTPUT").unwrap());
    let skip_artifacts =
        std::env::var("RAW_EDITOR_NATIVE_STATION_SKIP_ARTIFACTS").is_ok_and(|value| value == "1");
    let production_normalization =
        std::env::var("RAW_EDITOR_NATIVE_STATION_PRODUCTION_NORMALIZATION")
            .is_ok_and(|value| value == "1");
    if production_normalization {
        for incompatible in [
            "RAW_EDITOR_SKIP_STACK_RAW_EXPOSURE_NORMALIZATION",
            "RAW_EDITOR_STACK_RAW_FIXED_GAIN",
            "RAW_EDITOR_DISABLE_SHARED_RAW_NORMALIZATION",
        ] {
            assert!(
                std::env::var_os(incompatible).is_none(),
                "production-normalized station diagnostics require the default shared policy; unset {incompatible}"
            );
        }
    }
    let native_prefilter_disabled =
        std::env::var_os("RAW_EDITOR_STACK_DISABLE_NATIVE_PREFILTER").is_some();
    let diagnostic_output = std::env::var_os("RAW_EDITOR_NATIVE_STATION_DIAGNOSTIC_JSON")
        .map(PathBuf::from)
        .unwrap_or_else(|| output.with_extension("diagnostic.json"));
    crate::sidecar_storage::initialize(
        PathBuf::from("/private/tmp/raw-editor-stack-sidecars").as_path(),
    )
    .unwrap();
    let all_paths = cache["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["filename"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    let settings = AppSettings::default();
    let exposure = stack_raw_exposure_reference(&all_paths);
    let group = &cache["capture_groups"][station];
    let ids = group["member_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap() as usize)
        .collect::<Vec<_>>();
    let matrix = |value: &serde_json::Value| {
        let coefficients = value
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>();
        Matrix3::from_row_slice(&coefficients)
    };
    let global = cache["global_homographies"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, h)| (id.parse::<usize>().unwrap(), matrix(h)))
        .collect::<HashMap<_, _>>();
    let anchor = group["anchor_id"].as_u64().unwrap() as usize;
    let inverse_anchor = global[&anchor].try_inverse().unwrap();
    let local = ids
        .iter()
        .map(|&id| {
            (
                id,
                normalized_homography(&(inverse_anchor * global[&id])).unwrap(),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut warp = FocusLayerWarp {
        bands: cache["focus_warp"]
            .as_array()
            .unwrap()
            .iter()
            .map(|band| {
                let ranges = |key: &str| {
                    band[key]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(id, r)| {
                            (
                                id.parse::<usize>().unwrap(),
                                (r[0].as_f64().unwrap(), r[1].as_f64().unwrap()),
                            )
                        })
                        .collect::<HashMap<_, _>>()
                };
                FocusWarpBand {
                    homographies: band["homographies"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(id, h)| {
                            (
                                id.parse::<usize>().unwrap(),
                                normalized_homography(&(inverse_anchor * matrix(h))).unwrap(),
                            )
                        })
                        .collect(),
                    source_ranges: ranges("source_ranges"),
                    source_x_ranges: ranges("source_x_ranges"),
                    foreground_only: band["foreground_only"].as_bool().unwrap(),
                    relax_foreground_seam: band["relax_foreground_seam"].as_bool().unwrap(),
                    physical_edge: band["physical_edge"].as_bool().unwrap(),
                }
            })
            .collect(),
    };
    if std::env::var_os("RAW_EDITOR_NATIVE_STATION_NO_GENERIC_WARP").is_some() {
        warp.bands.retain(|band| band.physical_edge);
    }
    // The production shared gain depends on all selected sources, including
    // sources in other stations. Decode each preparation source once and retain
    // only this station's small analysis planes, never all nine native images.
    let preparation_ids = if production_normalization {
        cache["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| source["id"].as_u64().unwrap() as usize)
            .collect::<Vec<_>>()
    } else {
        ids.clone()
    };
    let mut display_highs = Vec::new();
    let mut source_display_highs = Vec::new();
    let mut images = Vec::new();
    for &id in &preparation_ids {
        let source = cache["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"].as_u64().unwrap() as usize == id)
            .unwrap();
        let path = source["filename"].as_str().unwrap().to_string();
        let prepared = load_prepared_stack_source(&path, &settings, exposure.as_ref()).unwrap();
        if production_normalization {
            let raw = is_raw_file(&path);
            let high = raw
                .then(|| raw_display_channel_percentile(&prepared.image))
                .flatten();
            display_highs.extend(high);
            source_display_highs.push(serde_json::json!({
                "id": id,
                "filename": path,
                "is_raw": raw,
                "display_channel_percentile_97": high,
                "display_channel_percentile_97_f32_bits": high.map(f32::to_bits),
            }));
            if !ids.contains(&id) {
                continue;
            }
        }
        let (w, h, scale) = processing::calculate_downscale_dimensions_capped(
            prepared.image.width(),
            prepared.image.height(),
            2400,
        );
        let alignment_image = prepared
            .image
            .resize_exact(w, h, image::imageops::FilterType::Triangle)
            .to_luma8();
        let foreground_range = detect_foreground_range(&alignment_image);
        images.push(ImageInfo {
            id,
            filename: path,
            width: prepared.image.width(),
            height: prepared.image.height(),
            scale_factor: scale,
            focal_length_35mm: prepared.focal_length_35mm,
            source_footprint: prepared.source_footprint,
            overview_reference: false,
            features: Vec::new(),
            top_features: Vec::new(),
            foreground_mask: build_foreground_mask(&alignment_image, foreground_range),
            foreground_range,
            horizontal_edge_rows: horizontal_edge_row_candidates(
                &alignment_image,
                foreground_range,
            ),
            vertical_edge_columns: detect_vertical_edge_columns(&alignment_image, foreground_range),
            alignment_image,
            full_image: None,
        });
    }
    // Preserve saved member ordering even when all-source normalization made
    // preparation visit sources in the selection's original order.
    images.sort_by_key(|info| ids.iter().position(|id| *id == info.id).unwrap());
    let shared_display_gain = production_normalization
        .then(|| shared_stack_raw_display_gain(&display_highs))
        .flatten();
    if std::env::var_os("RAW_EDITOR_NATIVE_STATION_EDGE_DIAGNOSTICS").is_some() {
        for info in &images {
            println!(
                "Station physical candidates {} H {:?} V {:?}",
                info.id, info.horizontal_edge_rows, info.vertical_edge_columns
            );
            for row in &info.horizontal_edge_rows {
                println!(
                    "Physical curve samples H {} {} {:?}",
                    info.id,
                    row,
                    horizontal_edge_line_samples(info, &local[&info.id], *row)
                );
                println!(
                    "Station horizontal fit {} {} {:?}",
                    info.id,
                    row,
                    fit_focus_horizontal_edge_line(info, &local[&info.id], *row)
                );
            }
            for column in &info.vertical_edge_columns {
                println!(
                    "Physical curve samples V {} {} {:?}",
                    info.id,
                    column,
                    vertical_edge_line_samples(info, &local[&info.id], *column, None)
                );
                println!(
                    "Station vertical fit {} {} {:?}",
                    info.id,
                    column,
                    fit_focus_vertical_edge_line(info, &local[&info.id], *column, None)
                );
            }
        }
        let h = build_focus_horizontal_edge_bands(&images, &local);
        let v = build_focus_vertical_edge_bands_in_region(&images, &local, false);
        println!("Station physical bands H={} V={}", h.len(), v.len());
    }
    let references = images.iter().collect::<Vec<_>>();
    let mut load = |info: &ImageInfo| {
        load_prepared_stack_source(&info.filename, &settings, exposure.as_ref()).map(|p| {
            let mut rendered = p.image.to_rgb32f();
            if production_normalization && is_raw_file(&info.filename) {
                if let Some(gain) = shared_display_gain {
                    rendered
                        .as_mut()
                        .par_iter_mut()
                        .for_each(|channel| *channel = (*channel * gain).clamp(0.0, 1.0));
                } else {
                    // Match production's default-policy fallback when none of
                    // the prepared sources supplies a usable channel percentile.
                    normalize_stack_raw_display_exposure(&mut rendered);
                }
            }
            rendered
        })
    };
    let app = tauri::test::mock_app();
    let preparation_seconds = started.elapsed().as_secs_f64();
    let render_started = Instant::now();
    let rendered = stitching::focus_stack_stitcher_unfilled(
        &references,
        &local,
        Projection::Planar,
        (!warp.bands.is_empty()).then_some(&warp),
        None,
        station,
        false,
        app.handle().clone(),
        "station-native-diagnostic",
        &mut load,
    )
    .unwrap();
    let render_seconds = render_started.elapsed().as_secs_f64();
    let native_dimensions = rendered.image.dimensions();
    let mask_evidence = rendered.masks.as_ref().map(|masks| {
        let mut source_refinement_ids =
            masks.source_refinements.keys().copied().collect::<Vec<_>>();
        source_refinement_ids.sort_unstable();
        serde_json::json!({
            "dimensions": masks.coverage.dimensions(),
            "covered_pixels": masks.coverage.covered_pixels(),
            "covered_bounds": masks.coverage.covered_bounds(),
            "owner_legend": masks.ownership.legend(),
            "owned_pixel_counts": masks.ownership.owned_pixel_counts(),
            "source_refinement_ids": source_refinement_ids,
        })
    });
    let diagnostic = serde_json::json!({
        "schema": 1,
        "diagnostic_only": true,
        "quality_gate": {
            "verdict": "not_run",
            "reason": "single_station_registration_diagnostic",
        },
        "alignment_path": alignment_path,
        "source_identities": {
            "provenance": "saved_alignment_metadata",
            "sha256_verified": false,
            "sources": cache["sources"],
        },
        "station": {
            "index": station,
            "capture_group": group,
            "projection": "planar",
            "alignment_long_side_limit": 2400,
            "focus_warp_band_count": warp.bands.len(),
            "physical_edge_band_count": warp.bands.iter().filter(|band| band.physical_edge).count(),
            "generic_warp_removed": std::env::var_os("RAW_EDITOR_NATIVE_STATION_NO_GENERIC_WARP").is_some(),
            "prepared_sources": images.iter().map(|info| serde_json::json!({
                "id": info.id,
                "filename": info.filename,
                "width": info.width,
                "height": info.height,
                "scale_factor": info.scale_factor,
            })).collect::<Vec<_>>(),
        },
        "normalization": {
            "pixel_loader": "load_prepared_stack_source",
            "physical_exposure_reference": exposure.as_ref().map(|reference| reference.describe()),
            "production_normalization_requested": production_normalization,
            "preparation_source_count": preparation_ids.len(),
            "source_display_highs": source_display_highs,
            "shared_display_gain_applied": shared_display_gain.is_some(),
            "shared_display_gain": shared_display_gain,
            "shared_display_gain_f32_bits": shared_display_gain.map(f32::to_bits),
            "display_gain_clamp_applied": shared_display_gain.is_some(),
            "per_source_display_fallback_enabled": production_normalization && shared_display_gain.is_none(),
            "production_pixel_equivalence": false,
            "production_pixel_equivalence_status": "not_verified",
            "scope": "single_station_saved_alignment_replay_without_production_caches_or_full_pixel_comparison",
        },
        "native_prefilter": {
            "disable_test_environment_variable_present": native_prefilter_disabled,
            "active_policy": if native_prefilter_disabled { "point_sample" } else { "area_2x2_spacing_2" },
            "scope": "intra_station_native_control_points",
            "coarse_spacing_native_px": 2.0,
            "area_sample_offsets_native_px": if native_prefilter_disabled { None } else { Some([-0.5, 0.5]) },
            "spacing_1_policy": "unchanged_point_sample",
            "legacy_mosaic_policy": "unchanged_point_sample",
        },
        "render": {
            "dimensions": native_dimensions,
            "sampling_origin": rendered.sampling_origin,
            "mask_evidence": mask_evidence,
            "artifacts_skipped": skip_artifacts,
            "requested_artifact_path": output,
        },
        "timing": {
            "preparation_seconds": preparation_seconds,
            "render_seconds": render_seconds,
        },
        "intra_station": intra_station::run_records_snapshot(),
        "focus_fuser": focus_fuser::run_records_snapshot(),
        "degradation": degradation::run_ledger_snapshot(),
    });
    // Persist evidence before optional large artifacts, so an export failure
    // cannot discard the registrar result. This is not a Stack_Report/QG pass.
    fs::write(
        &diagnostic_output,
        serde_json::to_vec_pretty(&diagnostic).unwrap(),
    )
    .unwrap();
    println!(
        "Native station diagnostic JSON: {}",
        diagnostic_output.display()
    );
    println!(
        "Native station diagnostic only: {}x{} origin {:?}; {} generic/physical bands",
        native_dimensions.0,
        native_dimensions.1,
        rendered.sampling_origin,
        warp.bands.len()
    );
    if skip_artifacts {
        return;
    }
    if let Some(masks) = rendered.masks.as_ref() {
        let (width, height) = masks.coverage.dimensions();
        image::GrayImage::from_raw(width, height, masks.coverage.covered().to_vec())
            .unwrap()
            .save(output.with_extension("coverage.png"))
            .unwrap();
    }
    if let (Some(roi), Some(masks)) = (
        std::env::var("RAW_EDITOR_NATIVE_STATION_ROI").ok(),
        rendered.masks.as_ref(),
    ) {
        let r = roi
            .split(',')
            .map(|v| v.parse::<u32>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(r.len(), 4);
        let owner =
            image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_fn(r[2], r[3], |x, y| {
                image::Luma([masks.ownership.owner_at(r[0] + x, r[1] + y)])
            });
        owner.save(output.with_extension("roi-owners.png")).unwrap();
        for info in &images {
            let Some(refinement) = masks.source_refinements.get(&info.id) else {
                continue;
            };
            let source = load(info).unwrap();
            let patch = image::Rgb32FImage::from_fn(r[2], r[3], |x, y| {
                let point = refinement
                    .inverse_canvas_point(Point2::new((r[0] + x) as f64, (r[1] + y) as f64));
                refinement
                    .source_sampling
                    .as_ref()
                    .and_then(|s| {
                        s.source_point(Point3::new(
                            point.x + rendered.sampling_origin.0,
                            point.y + rendered.sampling_origin.1,
                            1.0,
                        ))
                    })
                    .map_or(image::Rgb([0.0; 3]), |p| {
                        stitching::get_high_quality_interpolated_pixel(&source, p.x, p.y)
                    })
            });
            DynamicImage::ImageRgb32F(patch)
                .to_rgb16()
                .save(output.with_extension(format!("roi-source-{}.png", info.id)))
                .unwrap();
        }
    }
    let canonical = crate::image_stack::canonicalize_image_stack_result(DynamicImage::ImageRgb32F(
        rendered.image,
    ));
    canonical.save(&output).unwrap();
    canonical
        .resize(1800, 1800, image::imageops::FilterType::Lanczos3)
        .save(output.with_extension("preview.jpg"))
        .unwrap();
}

/// Task 22 cooperative-cancellation probe for the real-material harness.
///
/// `RAW_EDITOR_STACK_TEST_CANCEL_ON_PROGRESS` names a substring of a progress
/// message (for example `Finding image matches`).  When that message is first
/// emitted, the probe publishes a newer image-stack generation, the same signal
/// the app's `cancel_image_stack` command sends.  The run then has to stop at
/// its next checkpoint.  Timing is written to
/// `RAW_EDITOR_STACK_TEST_CANCEL_PROBE_JSON` (JSON).  Without the variable the
/// harness behaves exactly as before.
struct CancelProbe {
    trigger: String,
    report_path: PathBuf,
    started: std::time::Instant,
    requested_at: std::sync::Arc<std::sync::Mutex<Option<(f64, String)>>>,
}

impl CancelProbe {
    fn install(app: &tauri::AppHandle<tauri::test::MockRuntime>, event: &str) -> Option<Self> {
        use tauri::Listener;
        let trigger = std::env::var("RAW_EDITOR_STACK_TEST_CANCEL_ON_PROGRESS")
            .ok()
            .filter(|value| !value.trim().is_empty())?;
        let report_path = std::env::var_os("RAW_EDITOR_STACK_TEST_CANCEL_PROBE_JSON")
            .map(PathBuf::from)
            .expect("RAW_EDITOR_STACK_TEST_CANCEL_PROBE_JSON must name the probe JSON path");
        // Generation zero is the direct path without an external cancellation
        // source; own generation 1 so a newer generation cancels this run.
        let owned_generation = degradation::active_run_generation().max(1);
        degradation::set_active_run_generation(owned_generation);
        let started = std::time::Instant::now();
        let requested_at = std::sync::Arc::new(std::sync::Mutex::new(None));
        let listener_requested = std::sync::Arc::clone(&requested_at);
        let listener_trigger = trigger.clone();
        app.listen(event, move |message| {
            let payload = message.payload();
            if !payload.contains(listener_trigger.as_str()) {
                return;
            }
            let mut requested = listener_requested
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if requested.is_none() {
                degradation::set_active_run_generation(owned_generation + 1);
                *requested = Some((started.elapsed().as_secs_f64(), payload.to_string()));
            }
        });
        Some(Self {
            trigger,
            report_path,
            started,
            requested_at,
        })
    }

    fn finish(&self, error: Option<&String>) {
        let returned_seconds = self.started.elapsed().as_secs_f64();
        let requested = self
            .requested_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let probe = serde_json::json!({
            "schema": 1,
            "trigger": self.trigger,
            "requested": requested.is_some(),
            "requested_seconds": requested.as_ref().map(|(seconds, _)| *seconds),
            "requested_message": requested.as_ref().map(|(_, message)| message.clone()),
            "returned_seconds": returned_seconds,
            "stop_seconds": requested.as_ref().map(|(seconds, _)| returned_seconds - seconds),
            "returned_error": error.cloned(),
        });
        if let Some(parent) = self.report_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(
            &self.report_path,
            serde_json::to_vec_pretty(&probe).expect("serialize cancel probe"),
        )
        .expect("write cancel probe report");
    }
}

#[test]
#[ignore = "requires user-provided focus-stack paths and writes a large temporary output"]
fn real_focus_stack_fixture_from_env() {
    stitching::set_test_tone_capture_directory(
        std::env::var_os("RAW_EDITOR_TONE_DIAGNOSTICS_DIR").map(PathBuf::from),
    );
    let encoded_paths = std::env::var_os("RAW_EDITOR_FOCUS_STACK_PATHS")
        .expect("RAW_EDITOR_FOCUS_STACK_PATHS must contain platform-separated image paths");
    let paths: Vec<String> = std::env::split_paths(&encoded_paths)
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    assert!(
        paths.len() >= 2,
        "at least two focus-stack paths are required"
    );

    let alignment_name = std::env::var("RAW_EDITOR_STACK_ACCEPTANCE_ALIGNMENT")
        .unwrap_or_else(|_| "auto".to_string())
        .to_ascii_lowercase();
    let alignment_mode = AlignmentMode::from_wire(&alignment_name);
    let blend_mode = match std::env::var("RAW_EDITOR_STACK_ACCEPTANCE_BLEND")
        .unwrap_or_else(|_| "focus-stack".to_string())
        .to_ascii_lowercase()
        .as_str()
    {
        "panorama" => BlendMode::Panorama,
        _ => BlendMode::FocusStack,
    };
    let app = tauri::test::mock_app();
    crate::sidecar_storage::initialize(
        PathBuf::from("/private/tmp/raw-editor-stack-sidecars").as_path(),
    )
    .expect("test sidecar storage should initialize once");
    let input_paths = paths.clone();
    let cancel_probe = CancelProbe::install(app.handle(), "test-image-stack-progress");
    let stitched = stitch_images_with_options(
        paths,
        app.handle().clone(),
        alignment_mode,
        blend_mode,
        "test-image-stack-progress",
    );
    if let Some(probe) = cancel_probe.as_ref() {
        probe.finish(stitched.as_ref().err());
    }
    let StitchOutcome {
        image: stitched_image,
        coverage: stitched_coverage,
        ordered_paths: stitched_order,
        stack_report_path,
        ..
    } = stitched.expect("the provided focus-stack images should align and blend");

    let output_path = std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(format!(
                "/private/tmp/raw-editor-focus-stack-{alignment_name}.tiff"
            ))
        });
    // Production writes the Coverage_Mask as alpha; the harness keeps the
    // historical opaque RGB form unless a run asks for the same alpha.
    let canonical = if std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_COVERAGE_ALPHA").is_some() {
        crate::image_stack::canonicalize_image_stack_result_with_coverage(
            stitched_image,
            stitched_coverage.as_ref(),
        )
    } else {
        crate::image_stack::canonicalize_image_stack_result(stitched_image)
    };
    let preview_only = std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_PREVIEW_ONLY").is_some();
    let preview_edge = std::env::var("RAW_EDITOR_STACK_ACCEPTANCE_PREVIEW_EDGE")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&value| value >= 256)
        .unwrap_or(1800);
    let preview = DynamicImage::ImageRgb8(
        canonical
            .resize(
                preview_edge,
                preview_edge,
                image::imageops::FilterType::Lanczos3,
            )
            .to_rgb8(),
    );
    let preview_path = output_path.with_extension("preview.jpg");
    preview
        .save_with_format(&preview_path, ImageFormat::Jpeg)
        .expect("focus-stack preview should be writable");
    if std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_CROPS").is_some() {
        let (width, height) = canonical.dimensions();
        let crop_width = (width / 3).max(1);
        let crop_height = (height / 2).max(1);
        for (name, x, y) in [
            ("top-left", 0, 0),
            ("top-center", width.saturating_sub(crop_width) / 2, 0),
            ("top-right", width.saturating_sub(crop_width), 0),
            ("bottom-left", 0, height.saturating_sub(crop_height)),
            (
                "bottom-center",
                width.saturating_sub(crop_width) / 2,
                height.saturating_sub(crop_height),
            ),
            (
                "bottom-right",
                width.saturating_sub(crop_width),
                height.saturating_sub(crop_height),
            ),
        ] {
            let crop = DynamicImage::ImageRgb8(
                canonical
                    .crop_imm(x, y, crop_width.min(width - x), crop_height.min(height - y))
                    .resize(
                        preview_edge,
                        preview_edge,
                        image::imageops::FilterType::Lanczos3,
                    )
                    .to_rgb8(),
            );
            crop.save_with_format(
                output_path.with_file_name(format!(
                    "{}.{}.jpg",
                    output_path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("focus-stack"),
                    name
                )),
                ImageFormat::Jpeg,
            )
            .expect("focus-stack crop preview should be writable");
        }
    }
    let app_jpeg_path = output_path.with_extension("app.jpg");
    if !preview_only {
        // Keep visual diagnostics even if a later large export runs out
        // of disk space. Export failure still fails this acceptance run.
        crate::image_stack::write_srgb_tiff_for_acceptance(
            &canonical,
            &output_path,
            stack_report_path.as_deref(),
        )
        .unwrap_or_else(|error| panic!("native artifact export/validation failed: {error}"));
        crate::image_stack::write_srgb_jpeg(&canonical, &app_jpeg_path)
            .expect("full-resolution application JPEG should be writable");
    }

    // Regression metrics (tests/focus-stack-regression.mjs): input order
    // completeness, tile sharpness and, with a reference rendering, the
    // registered per-tile sharpness ratio. Measurement only.
    if let Some(metrics_path) =
        std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_METRICS").map(PathBuf::from)
    {
        let reference =
            std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_METRICS_REFERENCE").map(PathBuf::from);
        let analysis_long_side = std::env::var("RAW_EDITOR_STACK_ACCEPTANCE_METRICS_LONG_SIDE")
            .ok()
            .and_then(|value| value.parse::<u32>().ok());
        let metrics = crate::panorama_stitching::acceptance_metrics::write_acceptance_metrics(
            &crate::panorama_stitching::acceptance_metrics::AcceptanceMetricsRequest {
                image: &canonical,
                coverage: stitched_coverage.as_ref(),
                input_paths: &input_paths,
                ordered_paths: &stitched_order,
                reference: reference.as_deref(),
                analysis_long_side,
            },
            &metrics_path,
        )
        .expect("acceptance metrics should be measurable and writable");
        println!(
            "acceptance metrics: {} (reference ratio median {:?})",
            metrics_path.display(),
            metrics["reference"]["ratio"]["median"]
        );
    }

    if !preview_only
        && let Some(reference_path) =
            std::env::var_os("RAW_EDITOR_FOCUS_STACK_REFERENCE_JPEG").map(PathBuf::from)
    {
        let actual = fs::read(&app_jpeg_path)
            .expect("read the full-resolution application JPEG for comparison");
        let reference =
            fs::read(&reference_path).expect("read the user-provided Photoshop reference JPEG");
        assert!(
            actual == reference,
            "application JPEG does not match the Photoshop reference byte for byte: {} ({} bytes) vs {} ({} bytes)",
            app_jpeg_path.display(),
            actual.len(),
            reference_path.display(),
            reference.len()
        );
        println!(
            "Photoshop parity: byte-identical to {}",
            reference_path.display()
        );
    }
    println!(
        "focus-stack result: {}x{}\nfull: {}\napp JPEG: {}\npreview: {}",
        canonical.width(),
        canonical.height(),
        output_path.display(),
        app_jpeg_path.display(),
        preview_path.display()
    );
    // Save diagnostics first, but successful file writes cannot establish
    // acceptance. A degraded tone report is reported for D4 review (C4).
    if let Some(path) = stack_report_path {
        let report: stack_report::StackReport = serde_json::from_slice(
            &fs::read(&path).expect("native acceptance report should be readable"),
        )
        .expect("native acceptance report should match its schema");
        if std::env::var_os("RAW_EDITOR_TEST_TONE_CAPTURE_ONLY").is_some() {
            println!(
                "test-only tone capture: skipping native acceptance verdict for {}",
                path.display()
            );
        } else {
            verify_layered_native_acceptance(&report)
                .unwrap_or_else(|error| panic!("{error}; report: {}", path.display()));
        }
    }
}

#[test]
#[ignore = "reads an alignment cache emitted by real_focus_stack_fixture_from_env"]
fn real_focus_stack_alignment_cache_contract() {
    let cache_path = std::env::var_os("RAW_EDITOR_STACK_ALIGNMENT_CACHE")
        .map(PathBuf::from)
        .expect("RAW_EDITOR_STACK_ALIGNMENT_CACHE must point to an alignment cache");
    let bytes = fs::read(&cache_path).expect("alignment cache should be readable");
    let cache: serde_json::Value =
        serde_json::from_slice(&bytes).expect("alignment cache should be valid JSON");
    assert_eq!(
        cache.get("schema").and_then(|value| value.as_u64()),
        Some(2)
    );
    let sources = cache
        .get("sources")
        .and_then(|value| value.as_array())
        .expect("alignment cache should contain source records");
    assert!(sources.len() >= 2, "alignment cache should contain a stack");
    let source_ids = sources
        .iter()
        .filter_map(|source| source.get("id").and_then(|value| value.as_u64()))
        .collect::<HashSet<_>>();
    let capture_groups = cache
        .get("capture_groups")
        .and_then(|value| value.as_array())
        .expect("focus alignment cache should contain capture groups");
    assert!(
        !capture_groups.is_empty(),
        "capture groups should not be empty"
    );
    let mut grouped_source_ids = HashSet::new();
    for group in capture_groups {
        let members = group
            .get("member_ids")
            .and_then(|value| value.as_array())
            .expect("capture group should list member ids");
        assert!(!members.is_empty(), "capture group should have members");
        for member in members {
            let member_id = member
                .as_u64()
                .expect("capture group member id should be numeric");
            assert!(
                grouped_source_ids.insert(member_id),
                "a source must belong to only one capture group"
            );
        }
        for metric in ["median_center_drift_px", "maximum_center_drift_px"] {
            let value = group
                .get(metric)
                .and_then(|value| value.as_f64())
                .expect("capture group drift should be numeric");
            assert!(value.is_finite(), "capture group drift should be finite");
        }
    }
    assert_eq!(grouped_source_ids, source_ids);
    let homographies = cache
        .get("global_homographies")
        .and_then(|value| value.as_object())
        .expect("alignment cache should contain global homographies");
    for source in sources {
        let id = source
            .get("id")
            .and_then(|value| value.as_u64())
            .expect("source record should have an id");
        let matrix = homographies
            .get(&id.to_string())
            .and_then(|value| value.as_array())
            .expect("every source should have a global homography");
        assert_eq!(matrix.len(), 9, "homography {id} should have nine values");
    }
    let matches = cache
        .get("matches")
        .and_then(|value| value.as_array())
        .expect("alignment cache should contain pair diagnostics");
    assert!(
        !matches.is_empty(),
        "alignment cache should retain at least one verified pair"
    );
    for pair in matches {
        assert!(
            pair.get("source_id")
                .and_then(|value| value.as_u64())
                .is_some()
                && pair
                    .get("target_id")
                    .and_then(|value| value.as_u64())
                    .is_some(),
            "pair diagnostics should identify both sources"
        );
        assert_eq!(
            pair.get("direct_homography")
                .and_then(|value| value.as_array())
                .map(Vec::len),
            Some(9),
            "pair diagnostics should retain the measured transform"
        );
        assert!(
            pair.get("global_disagreement_px")
                .and_then(|value| value.as_f64())
                .is_some(),
            "pair diagnostics should report pose disagreement"
        );
    }
    let canvas = cache
        .get("canvas")
        .and_then(|value| value.as_object())
        .expect("alignment cache should contain canvas dimensions");
    assert!(
        canvas
            .get("width")
            .and_then(|value| value.as_u64())
            .unwrap_or(0)
            > 0
    );
    assert!(
        canvas
            .get("height")
            .and_then(|value| value.as_u64())
            .unwrap_or(0)
            > 0
    );
    println!(
        "alignment cache contract passed: {} sources, {} bytes, {}",
        sources.len(),
        bytes.len(),
        cache_path.display()
    );
}

/// Writes every source of `RAW_EDITOR_PREPARED_DUMP_PATHS` (colon separated)
/// as the stitcher prepares it (decoded, exposure-normalised, lens-corrected)
/// in grey at `RAW_EDITOR_PREPARED_DUMP_SCALE` (default 0.25) to
/// `RAW_EDITOR_PREPARED_DUMP_DIR/<stem>.png`, so pose residuals can be
/// measured offline on the geometry the global poses refer to.
#[test]
#[ignore = "dumps prepared real sources for offline pose diagnostics"]
fn dump_prepared_sources_from_env() {
    let paths = std::env::var("RAW_EDITOR_PREPARED_DUMP_PATHS")
        .expect("RAW_EDITOR_PREPARED_DUMP_PATHS is required")
        .split(':')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let directory = PathBuf::from(
        std::env::var_os("RAW_EDITOR_PREPARED_DUMP_DIR")
            .expect("RAW_EDITOR_PREPARED_DUMP_DIR is required"),
    );
    let scale = std::env::var("RAW_EDITOR_PREPARED_DUMP_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.25);
    fs::create_dir_all(&directory).unwrap();
    crate::sidecar_storage::initialize(
        PathBuf::from("/private/tmp/raw-editor-stack-sidecars").as_path(),
    )
    .unwrap();
    let settings = AppSettings::default();
    let exposure = stack_raw_exposure_reference(&paths);
    paths.par_iter().for_each(|path| {
        let stem = Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let target = directory.join(format!("{stem}.png"));
        if target.exists() {
            return;
        }
        let prepared = load_prepared_stack_source(path, &settings, exposure.as_ref()).unwrap();
        let grey = prepared.image.to_luma8();
        let width = ((f64::from(grey.width()) * scale).round() as u32).max(1);
        let height = ((f64::from(grey.height()) * scale).round() as u32).max(1);
        image::imageops::resize(&grey, width, height, image::imageops::FilterType::Triangle)
            .save(&target)
            .unwrap();
        println!("dumped {stem} {}x{}", grey.width(), grey.height());
    });
}
