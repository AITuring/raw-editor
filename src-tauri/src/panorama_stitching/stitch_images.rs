//! The stitching pipeline body, `stitch_images_with_options`.
//!
//! One function by design for now: preflight, matching, ordering, station solve,
//! rendering and output run in a fixed order. Splitting it into stages is a
//! separate behaviour-checked refactor.

use super::native_fusion_cache::{FusionStage, NativeFusionCache, native_fusion_cache_max_bytes};
use super::native_fusion_key::NativeFusionSourceKey;
use super::tile_payload;
use crate::app_settings::load_settings_for_runtime;
use crate::formats::is_psd_file;
use crate::formats::is_raw_file;
use crate::panorama_utils::processing;
use crate::panorama_utils::stack_pipeline;
use crate::panorama_utils::stack_pipeline::compositor::StackCompositorChoice;
use crate::panorama_utils::stack_pipeline::compositor::select_and_record_run_path;
use crate::panorama_utils::stack_pipeline::degradation;
use crate::panorama_utils::stack_pipeline::determinism;
use crate::panorama_utils::stack_pipeline::diagnostics::DiagnosticItem;
use crate::panorama_utils::stack_pipeline::diagnostics::DiagnosticsRecorder;
use crate::panorama_utils::stack_pipeline::focus_fuser;
use crate::panorama_utils::stack_pipeline::intra_station;
use crate::panorama_utils::stack_pipeline::quality_gate;
use crate::panorama_utils::stack_pipeline::quality_gate_runner;
use crate::panorama_utils::stack_pipeline::report as stack_report;
use crate::panorama_utils::stack_pipeline::residual_warp;
use crate::panorama_utils::stack_pipeline::resources;
use crate::panorama_utils::stack_pipeline::tone;
use crate::panorama_utils::stack_pipeline::topology;
use crate::panorama_utils::stitching;
use crate::panorama_utils::stitching::Projection;
use image::DynamicImage;
use image::GenericImageView;
use image::GrayImage;
#[cfg(test)]
use image::Rgb32FImage;
use nalgebra::Matrix3;
use nalgebra::Point2;
use nalgebra::Point3;
use rayon::ThreadPoolBuilder;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Runtime;

use super::{
    AlignmentMode, BlendMode, FOCUS_AUTO_ORDER_EXHAUSTIVE_MAX_SOURCES, FocusRssGuard, ImageInfo,
    MAX_STITCH_SOURCE_IMAGES, MatchInfo, PairMatchProgress, SCALE_ROBUST_EXHAUSTIVE_MAX_SOURCES,
    SCALE_ROBUST_EXHAUSTIVE_MIN_SOURCES, STATION_RELATION_MIN_INLIERS,
    STATION_RELATION_MIN_SPATIAL_SUPPORT, SourcePreflight, SourceRenderCache, SourceRenderCacheKey,
    SourceRenderCacheStage, StationEvidence, StitchOutcome, VIRTUAL_TILE_SEED_GLOBAL_COVERAGE,
    VIRTUAL_TILE_SEED_PRIOR_FREE, VIRTUAL_TILE_SEED_SOURCE_MATCH, VirtualTileMatchPyramid,
    VirtualTilePriorProposal, VirtualTilePriorRepair, absolute_source_path,
    add_capture_sequence_bridges, apply_virtual_tile_prior_repair, build_focus_layer_warp,
    build_focus_stack_stitching_order_with_report, build_foreground_mask, build_stitching_order,
    canonical_match_direction, capture_groups_form_singleton_scan, composing_capture_gauge,
    detect_foreground_range, detect_vertical_edge_columns, ensure_focus_memory_available,
    excluded_source_records, filter_flat_artwork_blurry_sources, find_alignment_features,
    find_top_alignment_features, flat_artwork_overlap_render_order, focus_alignment_support,
    focus_anchor_render_frames, focus_capture_groups_with_grouping, focus_overlap_components,
    focus_rescue_match_is_verified, focus_source_order_group_compositor_order,
    focus_stack_cache_key_inputs_from_preflight, focus_stack_cache_pipeline_version,
    focus_stack_source_digests, focus_station_binding_evidence, focus_station_topology,
    focus_unstitched_sources_are_redundant, geometry_disconnected_user_error,
    horizontal_edge_row_candidates, install_virtual_tile_match_planes, is_auxiliary_stitch_file,
    is_generated_stitch_output, load_prepared_stack_source_with_preflight,
    log_virtual_tile_candidate, match_image_pair, matrix3_row_major,
    memory_safe_panorama_render_scale, native_photometric_pairs,
    normalize_stack_raw_display_exposure, oblique_frames, observe_singleton_scan,
    optimize_focus_stack_global_homographies_with_reference,
    order_focus_render_sources_by_capture_group, pairs_to_match_for_images_with_plan,
    patch_guided_match, plan_virtual_tile_prior_repairs_with_centres,
    populate_station_relation_candidate_geometry, pose_predicted_pairs,
    prepare_focus_rescue_image_from_analysis, processing_fingerprint,
    raw_display_channel_percentile, record_residual_warp_for_station_relations,
    recover_focus_component_edges, refine_flat_artwork_tree_poses,
    refine_virtual_tile_joint_geometry, render_virtual_tile_match_plane,
    replace_virtual_tile_candidate_record, scalable_alignment_budget,
    scalable_preparation_worker_count, scaled_render_image_info, scaled_source_render_homographies,
    select_virtual_tile_relation_hypotheses, select_virtual_tile_relation_hypothesis,
    selection_has_mixed_focal_lengths, shared_stack_raw_display_gain,
    solve_virtual_tile_station_poses_with_report, source_digest_hex, source_render_cache_max_bytes,
    source_to_render_rgb32f, stack_raw_exposure_reference, stack_requires_bounded_memory,
    station_graph_components_from_members, transformed_point, undecodable_source_paths,
    virtual_tile_authoritative_pairs, virtual_tile_global_similarity_proposals,
    virtual_tile_measure_prior_relations, virtual_tile_prior_free_candidate_pairs,
    virtual_tile_prior_free_relation, virtual_tile_prior_free_seed_fallback_allowed,
    virtual_tile_prior_repair_is_bounded, virtual_tile_prior_repair_measurements,
    virtual_tile_pyramid_factors, virtual_tile_pyramid_station_match,
    virtual_tile_source_match_proposals,
};
#[cfg(test)]
use super::{
    acceptance_tests, median_canvas_scale, pair_harness_disconnected_focus_geometry,
    source_raw_direct_pair_diagnostics, source_raw_layer_pair_diagnostics, structural_oracle,
    write_alignment_cache,
};

/// A focus stack of at least this many aligned frames goes on without the
/// frames that align with none of the others, when they are at most one in
/// `MAX_SKIPPED_SCAN_SOURCES_DENOMINATOR` of the selection.
const MIN_SCAN_SOURCES_TO_SKIP_UNALIGNED: usize = 20;
const MAX_SKIPPED_SCAN_SOURCES_DENOMINATOR: usize = 20;
/// A focus stack whose sources are at least this share camera RAWs is a
/// camera-RAW stack.
const RAW_STACK_NUMERATOR: usize = 4;

#[cfg(test)]
fn write_unresolved_owner_diagnostics(
    directory: &Path,
    records: &BTreeMap<usize, Vec<serde_json::Value>>,
) -> std::io::Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(directory)?;
    for (station, station_records) in records {
        let payload = serde_json::json!({
            "schema": 1,
            "station": station,
            "record_count": station_records.len(),
            "records": station_records,
        });
        let path = directory.join(format!("station-{station:03}.json"));
        std::fs::write(path, serde_json::to_vec_pretty(&payload)?)?;
    }
    Ok(())
}

#[cfg(test)]
fn apply_test_geometry_sensitivity(
    tile_infos: &[ImageInfo],
    tile_group_indices: &HashMap<usize, usize>,
    group_slices: &[&[&ImageInfo]],
    homographies: &mut HashMap<usize, Matrix3<f64>>,
) {
    let Some(selector) = std::env::var("RAW_EDITOR_TEST_FOCUS_GROUP_SOURCE_ID").ok() else {
        return;
    };
    let Ok(source_id) = selector.parse::<usize>() else {
        return;
    };
    let Ok(factor) = std::env::var("RAW_EDITOR_TEST_FOCUS_GROUP_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .ok_or(())
    else {
        return;
    };
    if !(factor.is_finite() && factor > 0.0 && factor != 1.0) {
        return;
    }
    let Some(group_index) = group_slices
        .iter()
        .position(|members| members.iter().any(|image| image.id == source_id))
    else {
        return;
    };
    let Some((&tile_id, _)) = tile_group_indices
        .iter()
        .find(|(_, index)| **index == group_index)
    else {
        return;
    };
    let Some(info) = tile_infos.iter().find(|info| info.id == tile_id) else {
        return;
    };
    let center_x = f64::from(info.width) * 0.5;
    let center_y = f64::from(info.height) * 0.5;
    let around_center = Matrix3::new(
        factor,
        0.0,
        center_x * (1.0 - factor),
        0.0,
        factor,
        center_y * (1.0 - factor),
        0.0,
        0.0,
        1.0,
    );
    if let Some(pose) = homographies.get_mut(&tile_id) {
        *pose *= around_center;
        println!(
            "  - TEST_GEOMETRY_SENSITIVITY source_id={} tile_id={} factor={factor}",
            source_id, tile_id
        );
    }
}

// The raw display A/B switches are research harness controls. Keep their
// environment reads in test builds so the shipped renderer cannot be changed
// by an experiment artifact left in the parent process environment.
#[cfg(test)]
fn test_stack_raw_fixed_gain() -> Option<f32> {
    std::env::var("RAW_EDITOR_STACK_RAW_FIXED_GAIN")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
}

#[cfg(not(test))]
fn test_stack_raw_fixed_gain() -> Option<f32> {
    None
}

#[cfg(test)]
fn test_skip_stack_raw_exposure_normalization() -> bool {
    std::env::var_os("RAW_EDITOR_SKIP_STACK_RAW_EXPOSURE_NORMALIZATION").is_some()
}

#[cfg(not(test))]
fn test_skip_stack_raw_exposure_normalization() -> bool {
    false
}

#[cfg(test)]
fn test_disable_shared_raw_normalization() -> bool {
    std::env::var_os("RAW_EDITOR_DISABLE_SHARED_RAW_NORMALIZATION").is_some()
}

#[cfg(not(test))]
fn test_disable_shared_raw_normalization() -> bool {
    false
}

#[cfg(test)]
fn test_boundary_debug_region(
    canvas_width: u32,
    canvas_height: u32,
    world_origin: (f64, f64),
    failure_world: Option<(f64, f64)>,
) -> (u32, u32, u32, u32) {
    if canvas_width == 0 || canvas_height == 0 {
        return (0, 0, 0, 0);
    }
    let width = 500u32.min(canvas_width);
    let height = 500u32.min(canvas_height);
    let (center_x, center_y) = failure_world
        .map(|(x, y)| {
            (
                (x - world_origin.0)
                    .round()
                    .clamp(0.0, (canvas_width - 1) as f64) as u32,
                (y - world_origin.1)
                    .round()
                    .clamp(0.0, (canvas_height - 1) as f64) as u32,
            )
        })
        .unwrap_or((width / 2, height / 2));
    (
        center_x.saturating_sub(width / 2).min(canvas_width - width),
        center_y
            .saturating_sub(height / 2)
            .min(canvas_height - height),
        width,
        height,
    )
}

/// Test-only shared station Jacobian correction. The syntax is
/// `station,station,...:factor`; each listed station is scaled around its
/// tile centre while preserving the centre world position.
#[cfg(test)]
fn apply_test_station_jacobian_scale(
    tile_infos: &[ImageInfo],
    homographies: &mut HashMap<usize, Matrix3<f64>>,
) {
    let Some(spec) = std::env::var("RAW_EDITOR_TEST_STATION_JACOBIAN_SCALE").ok() else {
        return;
    };
    let Some((stations, factor_text)) = spec.split_once(':') else {
        return;
    };
    let Ok(factor) = factor_text.parse::<f64>() else {
        return;
    };
    if !(factor.is_finite() && factor > 0.0 && factor != 1.0) {
        return;
    }
    for station_text in stations.split(',') {
        let Ok(station) = station_text.parse::<usize>() else {
            continue;
        };
        let Some(info) = tile_infos.get(station) else {
            continue;
        };
        let center_x = f64::from(info.width) * 0.5;
        let center_y = f64::from(info.height) * 0.5;
        let around_center = Matrix3::new(
            factor,
            0.0,
            center_x * (1.0 - factor),
            0.0,
            factor,
            center_y * (1.0 - factor),
            0.0,
            0.0,
            1.0,
        );
        if let Some(pose) = homographies.get_mut(&info.id) {
            *pose *= around_center;
            println!(
                "  - TEST_STATION_JACOBIAN_SCALE station={} tile_id={} factor={factor}",
                station, info.id
            );
        }
    }
}

#[cfg(not(test))]
fn apply_test_geometry_sensitivity(
    _tile_infos: &[ImageInfo],
    _tile_group_indices: &HashMap<usize, usize>,
    _group_slices: &[&[&ImageInfo]],
    _homographies: &mut HashMap<usize, Matrix3<f64>>,
) {
}

const RAW_STACK_DENOMINATOR: usize = 5;

/// The first attempt of a scan that found frames aligning with none of the
/// others, or frames shot far more obliquely than the rest, ends with this prefix followed by
/// [`LeftOutFrames`] as JSON, and the scan is solved again without them.
const RETRY_WITHOUT_FRAMES_PREFIX: &str = "\u{0}retry-without-frames:";
/// An attempt whose Capture_Stations could not all be related ends with this,
/// and the stack is composed again on its source poses by the streaming
/// source-scan compositor instead of being refused.
const RETRY_AS_SOURCE_SCAN: &str = "\u{0}retry-as-source-scan";

/// Frames the first attempt of a scan found it should be solved without.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct LeftOutFrames {
    unaligned: Vec<String>,
    oblique: Vec<String>,
}

impl LeftOutFrames {
    fn retry_error(self) -> String {
        format!(
            "{RETRY_WITHOUT_FRAMES_PREFIX}{}",
            serde_json::to_string(&self).unwrap_or_default()
        )
    }

    fn contains(&self, path: &str) -> bool {
        self.unaligned
            .iter()
            .chain(&self.oblique)
            .any(|left| left == path)
    }
}

pub(crate) fn stitch_images_with_options<R: Runtime>(
    image_paths: Vec<String>,
    app_handle: AppHandle<R>,
    alignment_mode: AlignmentMode,
    blend_mode: BlendMode,
    progress_event: &str,
) -> Result<StitchOutcome, String> {
    let run_generation = degradation::active_run_generation();
    let _run_scope = degradation::begin_run_scope_for_generation(run_generation).map_err(|_| {
        "image-stack run cancelled by a newer request before it started".to_string()
    })?;
    // Frames that align with nothing are skipped, but while they are part of
    // the solve they still bend it, and so does a frame shot far more
    // obliquely than the rest: with DSC_3910, DSC_3911 and DSC_6708 (aligned
    // nowhere) and DSC_3842 (shot obliquely across 祁序1) in the selection,
    // 祁序's canvas came out nearly rectangular and its inscription doubled
    // at 1:1, though the first three were never rendered. The scan is
    // therefore solved a second time without them, once.
    // A stack whose Capture_Stations do not all relate (睡觉: 45 photos in
    // 15 stations, 5 components after 33 minutes at 1:1) is composed again by
    // the source-scan compositor on its source poses, as Photoshop would
    // still produce an image; the result says so instead of failing.
    let mut left_out: Option<LeftOutFrames> = None;
    let mut as_source_scan = false;
    loop {
        let result = stitch_images_attempt(
            image_paths.clone(),
            &image_paths,
            app_handle.clone(),
            alignment_mode,
            blend_mode,
            progress_event,
            run_generation,
            left_out.as_ref(),
            as_source_scan,
        );
        let Err(message) = &result else {
            return result;
        };
        if message == RETRY_AS_SOURCE_SCAN && !as_source_scan {
            as_source_scan = true;
            let message = "Some capture stations could not be related; composing the photos on their own positions instead";
            println!("{message}");
            let _ = app_handle.emit(progress_event, message);
            continue;
        }
        let Some(json) = message.strip_prefix(RETRY_WITHOUT_FRAMES_PREFIX) else {
            return result;
        };
        if left_out.is_some() {
            return Err("the scan asked to be solved again twice".to_string());
        }
        let frames = serde_json::from_str::<LeftOutFrames>(json)
            .map_err(|error| format!("unreadable list of left-out frames: {error}"))?;
        let message = format!(
            "Solving the scan again without {} frame(s) that align with none of the others and {} oblique frame(s)",
            frames.unaligned.len(),
            frames.oblique.len()
        );
        println!("{message}");
        let _ = app_handle.emit(progress_event, message);
        left_out = Some(frames);
    }
}

/// One solve and render of `image_paths` without the frames in `left_out`,
/// which the first attempt found the scan should be solved without; `None`
/// on the first attempt.
#[allow(clippy::too_many_arguments)]
fn stitch_images_attempt<R: Runtime>(
    image_paths: Vec<String>,
    // The active solve may be a retry with unaligned/oblique frames removed;
    // keep the original selection for source/digest accounting while the
    // filtered paths remain the only inputs to geometry and rendering.
    report_source_paths: &[String],
    app_handle: AppHandle<R>,
    alignment_mode: AlignmentMode,
    blend_mode: BlendMode,
    progress_event: &str,
    run_generation: usize,
    left_out: Option<&LeftOutFrames>,
    as_source_scan: bool,
) -> Result<StitchOutcome, String> {
    let mut image_paths = image_paths
        .into_iter()
        .filter(|path| !is_generated_stitch_output(path) && !is_auxiliary_stitch_file(path))
        .filter(|path| !left_out.is_some_and(|left_out| left_out.contains(path)))
        .collect::<Vec<_>>();
    // A focus stack is processed in one order whatever order the photos were
    // selected or dragged into (`captures::processing_order`): the bounded
    // pairwise search, the pose solve and the render order all follow the
    // input order, and the same 173 photos of 祁序 listed in another order
    // aligned one frame fewer and anchored their canvas to another photo. The
    // dialog shows the order used.
    if blend_mode == BlendMode::FocusStack {
        image_paths.sort();
        image_paths.dedup();
        crate::panorama_utils::captures::processing_order(&mut image_paths);
    }
    // A camera-RAW focus stack holds the photos as shot; a rendered image
    // among them is an export, such as the 未标题 composites of 枫鹰雉鸡 saved
    // next to its RAWs (up to 40669 x 21677 px), and is left out.
    let raw_count = image_paths.iter().filter(|path| is_raw_file(path)).count();
    let mut rendered_skipped = Vec::new();
    if blend_mode == BlendMode::FocusStack
        && raw_count * RAW_STACK_DENOMINATOR >= image_paths.len() * RAW_STACK_NUMERATOR
        && raw_count < image_paths.len()
    {
        let (raws, rendered): (Vec<_>, Vec<_>) =
            image_paths.into_iter().partition(|path| is_raw_file(path));
        println!(
            "  - Leaving {} rendered image(s) out of the camera-RAW stack: {}",
            rendered.len(),
            rendered.join(", ")
        );
        rendered_skipped = rendered;
        image_paths = raws;
    }
    // A PSD in this product is one flattened scan tile, not one focus plane.
    // The default UI blend mode is FocusStack, but routing a complete PSD set
    // through the singleton focus fallback creates hard source-owner blocks.
    // Use the panorama seam compositor for this specific input shape while
    // keeping the historical focus path unchanged for RAW/JPEG stacks.
    let psd_source_scan = image_paths.len() > 1
        && image_paths.iter().all(is_psd_file)
        && blend_mode == BlendMode::FocusStack;
    let blend_mode = if psd_source_scan {
        BlendMode::Panorama
    } else {
        blend_mode
    };
    let alignment_mode = if psd_source_scan {
        AlignmentMode::Auto
    } else {
        alignment_mode
    };
    // Open a fresh degradation observation window for this run. Recording is
    // additive: no fallback decision below consults the ledger.
    degradation::reset_run_ledger();
    if !rendered_skipped.is_empty() {
        degradation::record_run_degradation(
            degradation::STACK_RENDERED_SOURCES_SKIPPED,
            serde_json::json!({ "paths": rendered_skipped }),
        );
    }
    let first_attempt = left_out.is_none();
    if as_source_scan {
        degradation::record_run_degradation(
            degradation::STACK_STATIONS_UNRELATED,
            serde_json::json!({ "fallback": "source_scan" }),
        );
    }
    if let Some(left_out) = left_out {
        if !left_out.unaligned.is_empty() {
            degradation::record_run_degradation(
                degradation::SCAN_UNALIGNED_SOURCES_SKIPPED,
                serde_json::json!({ "paths": left_out.unaligned }),
            );
        }
        if !left_out.oblique.is_empty() {
            degradation::record_run_degradation(
                degradation::SCAN_OBLIQUE_SOURCES_SKIPPED,
                serde_json::json!({ "paths": left_out.oblique }),
            );
        }
    }
    // The Intra_Station_Registrar records one entry per registered frame
    // (需求 2.9); open its window alongside the ledger so a second run in the
    // same process cannot inherit the previous run's frames.
    intra_station::reset_run_records();
    // The Focus_Fuser records one entry per Capture_Station (需求 3.5 / 3.8 / 3.9)
    // through the same run scoped sink.
    focus_fuser::reset_run_records();
    #[cfg(test)]
    stitching::reset_final_world_owner_oracle();
    // Residual_Warp_Model and Tone_Harmonizer report through run scoped sinks
    // as well, and the Tile_Compositor samples the recorded residual model, so
    // a later run must never see an earlier run's model (需求 8.1, 9.11).
    residual_warp::reset_run_records();
    tone::reset_run_records();
    // The accepted Station_Relations the Tone_Harmonizer samples from belong to
    // this run's station solve only (需求 9.1).
    tone::reset_run_topology();
    // Capture_Topology_Model observations are likewise scoped to this run so
    // the report receives exactly the topology used by the production station
    // relation candidate gate (需求 5.1 / 5.7).
    topology::reset_run_topology();
    // Populated by SourcePreflight after the source-count gate below.  The
    // recorder starts with empty digests so an invalid selection is rejected
    // before it maps hundreds of files.
    let mut source_sha256_before = Vec::<String>::new();
    if blend_mode != BlendMode::FocusStack {
        // A panorama run must never inherit the deterministic seed from a
        // preceding focus-stack run, including when it is rejected early.
        determinism::clear_run_random_seed();
    }
    // Observation only: the Stack_Report records what a focus-stack run did and
    // is flushed on every terminating path (success, degraded output,
    // rejection, cancellation) by its drop guard, well inside the 30 s budget
    // of requirement 10.8.  No field written here feeds a decision yet.
    let report_started = Instant::now();
    let stack_report = (blend_mode == BlendMode::FocusStack).then(|| {
        let recorder = stack_report::StackReportRecorder::new(
            crate::image_stack::STACK_PIPELINE_VERSION,
            stack_report::resolve_stack_report_dir(&app_handle),
        )
        // Requirement 4.8 / 12.8: whichever way this run ends — success,
        // failure or cancellation — the recorder's drop guard re-reads every
        // Source_RAW and records the digest next to the one taken above, so a
        // source modified behind the pipeline's back stays visible.  The
        // pipeline itself only ever opens a source read only, so the two
        // columns are expected to match.
        .with_source_digest_recheck(Box::new(|paths| {
            focus_stack_source_digests(paths)
                .into_iter()
                .map(source_digest_hex)
                .collect()
        }));
        recorder.update(|report| {
            report.input.source_count = report_source_paths.len();
            report.input.max_sources = MAX_STITCH_SOURCE_IMAGES;
            report.input.sources = report_source_paths
                .iter()
                .enumerate()
                .map(|(index, path)| stack_report::SourceRecord {
                    path: path.clone(),
                    sha256_before: source_sha256_before.get(index).cloned().unwrap_or_default(),
                    ..Default::default()
                })
                .collect();
            // Any return before the compositor finishes is a run that produced
            // no result; a successful path overwrites this below.
            report.degradation.result = stack_report::StackRunResult::Rejected;
            report.resources.worker_threads = rayon::current_num_threads();
            report.resources.random_seed_source = determinism::run_random_seed_source().to_string();
        });
        Arc::new(recorder)
    });
    // Sample process RSS for the complete focus-stack run.  No settings
    // source is exposed by the current runtime entry point, so the documented
    // default threshold is used and reported as such.  The real-material test
    // harness (task 22) may configure the threshold; it goes through the same
    // requirement 14.2 clamp and is reported as user-configured.
    let mut rss_sampler = if blend_mode == BlendMode::FocusStack {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        let physical_memory_bytes = system.total_memory();
        #[cfg(test)]
        let configured_threshold = std::env::var("RAW_EDITOR_STACK_MEMORY_THRESHOLD_BYTES")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok());
        #[cfg(not(test))]
        let configured_threshold: Option<u64> = None;
        let threshold =
            resources::resolve_memory_threshold(physical_memory_bytes, configured_threshold, false);
        let pid = sysinfo::get_current_pid().ok();
        let sampler = resources::RssSampler::start(threshold.bytes, move || {
            let Some(pid) = pid else {
                return 0;
            };
            let mut system = sysinfo::System::new();
            system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
            system.process(pid).map_or(0, |process| process.memory())
        });
        if let Some(recorder) = stack_report.as_ref() {
            recorder.update(|report| {
                report.resources.memory_threshold_bytes = threshold.bytes;
                report.resources.memory_threshold_source = threshold.source.as_str().to_string();
                report.resources.physical_memory_bytes = physical_memory_bytes;
            });
        }
        Some(FocusRssGuard {
            sampler: Some(sampler),
            threshold_bytes: threshold.bytes,
            recorder: stack_report.clone(),
        })
    } else {
        None
    };
    ensure_focus_memory_available(rss_sampler.as_ref())?;
    if image_paths.len() < 2 {
        degradation::record_run_degradation(
            degradation::INPUT_SOURCE_COUNT_OUT_OF_RANGE,
            serde_json::json!({
                "count": image_paths.len(),
                "minimum": 2,
                "maximum": MAX_STITCH_SOURCE_IMAGES,
            }),
        );
        return Err("At least two images are required for a panorama.".to_string());
    }
    if image_paths.len() > MAX_STITCH_SOURCE_IMAGES {
        degradation::record_run_degradation(
            degradation::INPUT_SOURCE_COUNT_OUT_OF_RANGE,
            serde_json::json!({
                "count": image_paths.len(),
                "minimum": 2,
                "maximum": MAX_STITCH_SOURCE_IMAGES,
            }),
        );
        return Err(format!(
            "Image stitching is limited to {MAX_STITCH_SOURCE_IMAGES} source images."
        ));
    }

    let focus_stack = blend_mode == BlendMode::FocusStack;
    let source_preflight = focus_stack.then(|| Arc::new(SourcePreflight::collect(&image_paths)));
    // Install the RANSAC seed of this run before any matching starts (需求
    // 14.6).  SourcePreflight is also the sole producer of the before-run
    // digests, so the cache key and Stack_Report cannot hash the same source
    // twice.
    if let Some(preflight) = source_preflight.as_ref() {
        let digests = focus_stack_cache_key_inputs_from_preflight(&image_paths, preflight);
        let report_preflight = if report_source_paths == image_paths.as_slice() {
            Arc::clone(preflight)
        } else {
            Arc::new(SourcePreflight::collect(report_source_paths))
        };
        let report_digests =
            focus_stack_cache_key_inputs_from_preflight(report_source_paths, &report_preflight);
        // 需求 14.6 (2026-12-10): the seed follows the source content only,
        // so renaming the photos or moving their folder cannot reseed RANSAC.
        let content_digests = preflight
            .sha256_before()
            .into_iter()
            .map(|digest| digest.unwrap_or([0u8; 32]))
            .collect::<Vec<_>>();
        determinism::set_run_random_seed(determinism::derive_run_seed_from_source_content(
            &focus_stack_cache_pipeline_version(image_paths.len()),
            &content_digests,
        ));
        if let Some(recorder) = stack_report.as_ref() {
            recorder.update(|report| {
                report.resources.random_seed_source =
                    determinism::run_random_seed_source().to_string();
            });
        }
        source_sha256_before = report_digests.sha256_before;
        if let Some(recorder) = stack_report.as_ref() {
            let preflight_for_report = report_preflight;
            recorder.install_source_preflight_observation(Box::new(move || {
                let stats = preflight_for_report.stats();
                stack_report::SourcePreflightReport {
                    source_count: stats.source_count,
                    stat_count: stats.stat_count,
                    file_map_count: stats.file_map_count,
                    hash_count: stats.hash_count,
                    exif_parse_count: stats.exif_parse_count,
                    preflight_reuse_count: stats.preflight_reuse_count,
                    raw_decode_count: stats.raw_decode_count,
                    failed_count: stats.failed_count,
                }
            }));
            recorder.update(|report| {
                for (source, digest) in report.input.sources.iter_mut().zip(&source_sha256_before) {
                    source.sha256_before = digest.clone();
                }
            });
        }
    }

    let _ = app_handle.emit(progress_event, "Starting image alignment process...");
    println!(
        "Starting panorama stitching process for {} images...",
        image_paths.len()
    );

    let scalable_stack = source_preflight.as_ref().map_or_else(
        || stack_requires_bounded_memory(&image_paths),
        |preflight| preflight.requires_bounded_memory(),
    );
    let mixed_focal_stack = !scalable_stack
        && source_preflight.as_ref().map_or_else(
            || selection_has_mixed_focal_lengths(&image_paths),
            |preflight| preflight.has_mixed_focal_lengths(),
        );
    let scale_robust_alignment = scalable_stack || mixed_focal_stack;
    let settings = load_settings_for_runtime(&app_handle).unwrap_or_default();
    // Diagnostics are opt-in through the persisted settings.  Creating the
    // directory up front keeps the recorder's per-station writes atomic while
    // leaving the default run allocation-free and pixel-identical.
    let mut diagnostics_recorder = if focus_stack {
        settings
            .stack_diagnostics
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|directory| !directory.is_empty())
            .map(|directory| {
                let path = PathBuf::from(directory);
                match std::fs::create_dir_all(&path) {
                    Ok(()) => DiagnosticsRecorder::new(Some(path)),
                    Err(error) => {
                        degradation::record_run_degradation(
                            degradation::DIAGNOSTICS_WRITE_FAILED,
                            serde_json::json!({
                                "directory": directory,
                                "error": error.to_string(),
                            }),
                        );
                        DiagnosticsRecorder::new(None)
                    }
                }
            })
            .unwrap_or_else(|| DiagnosticsRecorder::new(None))
    } else {
        DiagnosticsRecorder::new(None)
    };
    // A focus stack must retain one shared display scale across its RAW
    // sources.  Per-frame percentile normalization makes the 97th percentile
    // of every frame identical even when that percentile belongs to artwork,
    // a holder, or a different amount of canvas.  The overlap solver then
    // sees a pre-distorted sequence and can only repair it with tile-sized
    // gains.  Collect the inexpensive low-resolution percentile while the
    // preparation workers already have each developed frame in memory; the
    // rendering closure below applies one robust gain to every RAW.
    let raw_exposure_reference_by_camera = source_preflight
        .as_ref()
        .and_then(|preflight| preflight.raw_exposure_reference())
        .or_else(|| {
            focus_stack
                .then(|| stack_raw_exposure_reference(&image_paths))
                .flatten()
        });
    if let Some(reference) = &raw_exposure_reference_by_camera {
        println!(
            "Shared RAW physical exposure reference (time × ISO / aperture², per camera): {}",
            reference.describe()
        );
    }
    let raw_exposure_reference = raw_exposure_reference_by_camera.as_ref();
    let raw_display_highs = Mutex::new(Vec::<f32>::new());

    if let Some(recorder) = stack_report.as_ref() {
        recorder.record_preflight_seconds(report_started.elapsed().as_secs_f64());
    }
    let start_time = Instant::now();
    let _ = app_handle.emit(progress_event, "Loading and preparing images...");
    let (alignment_max_dimension, alignment_max_features) =
        scalable_alignment_budget(image_paths.len());
    println!(
        "Loading and preparing images ({} mode)...",
        if scalable_stack {
            "bounded-memory"
        } else if mixed_focal_stack {
            "full-resolution, mixed-focal"
        } else {
            "full-resolution"
        }
    );
    let brief_pairs = processing::generate_brief_pairs();
    let prepared_count = Mutex::new(0usize);
    let prepare_images = || {
        image_paths
            .par_iter()
            .enumerate()
            .map(|(i, filename)| {
                if degradation::run_generation_changed_for(run_generation) {
                    return Err("image-stack run cancelled by a newer request".to_string());
                }
                println!("  - Processing '{}'", filename);
                let prepared_source = load_prepared_stack_source_with_preflight(
                    filename,
                    &settings,
                    raw_exposure_reference,
                    source_preflight
                        .as_ref()
                        .and_then(|preflight| preflight.record(filename)),
                )?;
                if degradation::run_generation_changed_for(run_generation) {
                    return Err("image-stack run cancelled by a newer request".to_string());
                }
                let dynamic_image = prepared_source.image;
                let focal_length_35mm = prepared_source.focal_length_35mm;
                let source_footprint = prepared_source.source_footprint;
                if (focus_stack || alignment_mode == AlignmentMode::FlatArtwork)
                    && is_raw_file(filename)
                    && !test_skip_stack_raw_exposure_normalization()
                    && let Some(high) = raw_display_channel_percentile(&dynamic_image)
                {
                    raw_display_highs.lock().unwrap().push(high);
                }
                let (width, height) = dynamic_image.dimensions();
                let (new_width, new_height, scale_factor) = if scalable_stack {
                    processing::calculate_downscale_dimensions_capped(
                        width,
                        height,
                        alignment_max_dimension,
                    )
                } else {
                    processing::calculate_downscale_dimensions(width, height)
                };

                let alignment_image = if scalable_stack {
                    if (new_width, new_height) == (width, height) {
                        dynamic_image.to_luma8()
                    } else {
                        dynamic_image
                            .resize_exact(
                                new_width,
                                new_height,
                                image::imageops::FilterType::Triangle,
                            )
                            .to_luma8()
                    }
                } else {
                    let color_full_u8 = dynamic_image.to_rgb8();
                    let gray_full = image::imageops::colorops::grayscale(&color_full_u8);
                    image::imageops::resize(
                        &gray_full,
                        new_width,
                        new_height,
                        image::imageops::FilterType::Triangle,
                    )
                };

                let features = find_alignment_features(
                    &alignment_image,
                    &brief_pairs,
                    alignment_max_features,
                    scale_robust_alignment,
                    focal_length_35mm,
                );
                let foreground_range = if focus_stack {
                    detect_foreground_range(&alignment_image)
                } else {
                    None
                };
                let foreground_mask = if focus_stack {
                    build_foreground_mask(&alignment_image, foreground_range)
                } else {
                    None
                };
                let horizontal_edge_rows = if focus_stack {
                    horizontal_edge_row_candidates(&alignment_image, foreground_range)
                } else {
                    Vec::new()
                };
                let vertical_edge_columns = if focus_stack {
                    detect_vertical_edge_columns(&alignment_image, foreground_range)
                } else {
                    Vec::new()
                };
                let top_features = if focus_stack {
                    find_top_alignment_features(&alignment_image, &brief_pairs, foreground_range)
                } else {
                    Vec::new()
                };
                let full_image = (!scalable_stack).then(|| dynamic_image.to_rgb32f());
                println!("    Found {} features in '{}'", features.len(), filename);

                let mut prepared_count = prepared_count
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *prepared_count += 1;
                let completed = *prepared_count;
                let overall_percentage = 5.0 + (completed as f64 / image_paths.len() as f64) * 24.0;
                let _ = app_handle.emit(
                    progress_event,
                    format!(
                        "Analyzing image {completed} of {} ({overall_percentage:.0}%): {}",
                        image_paths.len(),
                        Path::new(filename)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                    ),
                );
                drop(prepared_count);

                Ok(ImageInfo {
                    id: i,
                    filename: filename.to_string(),
                    width,
                    height,
                    alignment_image,
                    full_image,
                    scale_factor,
                    focal_length_35mm,
                    source_footprint,
                    overview_reference: false,
                    features,
                    top_features,
                    foreground_range,
                    foreground_mask,
                    horizontal_edge_rows,
                    vertical_edge_columns,
                })
            })
            .collect::<Vec<Result<ImageInfo, String>>>()
    };

    let image_data_results = if scalable_stack {
        let preparation_workers = scalable_preparation_worker_count(image_paths.len());
        println!("Preparing images with {preparation_workers} bounded worker(s)...");
        let pool = ThreadPoolBuilder::new()
            .num_threads(preparation_workers)
            .thread_name(|index| format!("image-stack-analysis-{index}"))
            .build()
            .map_err(|error| format!("Failed to start image-stack workers: {error}"))?;
        pool.install(prepare_images)
    } else {
        prepare_images()
    };
    ensure_focus_memory_available(rss_sampler.as_ref())?;

    // Preparation already finished for every source, so collect the whole batch
    // before propagating.  The caller still observes the first error exactly as
    // a `?` in the loop would, but the Stack_Report can now name which sources
    // decoded instead of reporting the entire selection as undecodable.
    let mut image_data = Vec::new();
    let mut preparation_error = None;
    for result in image_data_results {
        match result {
            Ok(image) => image_data.push(image),
            Err(error) => {
                if preparation_error.is_none() {
                    preparation_error = Some(error);
                }
            }
        }
    }
    // 需求 1.9: a Source_RAW that does not decode is excluded from every
    // Capture_Station and reported by absolute path with `source_decode_failed`,
    // while the remaining sources keep the grouping they would have had anyway.
    let undecodable_paths = undecodable_source_paths(&image_paths, &image_data);
    if let Some(recorder) = stack_report.as_ref() {
        let decoded_paths = image_data
            .iter()
            .map(|image| image.filename.as_str())
            .collect::<HashSet<_>>();
        let undecodable = undecodable_paths
            .iter()
            .map(|path| stack_report::ExcludedSourceRecord {
                path: path.clone(),
                reason: degradation::SOURCE_DECODE_FAILED.to_string(),
            })
            .collect::<Vec<_>>();
        recorder.update(|report| {
            for source in &mut report.input.sources {
                source.decoded = decoded_paths.contains(source.path.as_str());
            }
            report.input.excluded_sources = report
                .input
                .sources
                .iter()
                .filter(|source| undecodable_paths.iter().any(|path| path == &source.path))
                .cloned()
                .collect();
            report.grouping.undecodable = undecodable;

            // The alignment image is the single proxy consumed by the
            // feature, geometry and seam stages. Record its actual dimensions
            // and axis scales instead of assuming a fixed four-times resize.
            let proxy_budget = image_data.first().and_then(|image| {
                stack_pipeline::proxy::ProxyBudget::for_source(
                    image.width,
                    image.height,
                    image_paths.len(),
                    None,
                )
                .ok()
            });
            report.input.proxy_budget = proxy_budget.clone();
            report.input.proxy_images = image_data
                .iter()
                .filter_map(|image| {
                    let digest = source_sha256_before
                        .get(image.id)
                        .and_then(|hex_digest| hex::decode(hex_digest).ok())
                        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())?;
                    let source = stack_pipeline::proxy::FullResSource::new(
                        PathBuf::from(&image.filename),
                        image.width,
                        image.height,
                        digest,
                        "source-full-pixel-v1",
                        stitching::ColorEncoding::DisplaySrgb,
                    )
                    .ok()?;
                    let budget = stack_pipeline::proxy::ProxyBudget::for_source(
                        image.width,
                        image.height,
                        image_paths.len(),
                        None,
                    )
                    .ok()?;
                    stack_pipeline::proxy::ProxyImage::from_source(&source, &budget).ok()
                })
                .collect();
        });
    }
    // The ledger entry is independent of the report recorder: 需求 1.9 asks for
    // one `source_decode_failed` record per excluded source, by absolute path.
    for path in &undecodable_paths {
        degradation::record_run_degradation(
            degradation::SOURCE_DECODE_FAILED,
            serde_json::json!({ "path": path }),
        );
    }
    if let Some(error) = preparation_error {
        // 需求 1.9: on the FocusStack path an undecodable Source_RAW is excluded
        // from every Capture_Station and the remaining sources keep the grouping
        // they would have had anyway, so the run continues on the decodable
        // subset.  This entry point is shared with the panorama path, which has
        // no Capture_Station layer to exclude a source from and no Stack_Report
        // to name it in: a panorama still aborts on the first failure.
        if !focus_stack {
            return Err(error);
        }
        // 需求 1.8: fewer than two decodable sources leaves nothing to group, so
        // the run is rejected with the input-range identifier rather than
        // degraded.
        if image_data.len() < 2 {
            degradation::record_run_degradation(
                degradation::INPUT_SOURCE_COUNT_OUT_OF_RANGE,
                serde_json::json!({
                    "count": image_data.len(),
                    "minimum": 2,
                    "maximum": MAX_STITCH_SOURCE_IMAGES,
                    "undecodable": undecodable_paths.len(),
                }),
            );
            return Err(format!(
                "Only {} of {} selected images could be decoded; at least two are required. First failure: {error}",
                image_data.len(),
                image_paths.len(),
            ));
        }
        println!(
            "  - Excluded {} undecodable source(s) from every capture station; continuing with {} of {}. First failure: {error}",
            undecodable_paths.len(),
            image_data.len(),
            image_paths.len(),
        );
        let _ = app_handle.emit(
            progress_event,
            format!(
                "Skipped {} undecodable image(s); continuing with {}.",
                undecodable_paths.len(),
                image_data.len(),
            ),
        );
    }

    if alignment_mode == AlignmentMode::FlatArtwork {
        filter_flat_artwork_blurry_sources(&mut image_data);
        if image_data.len() < 2 {
            return Err(
                "Flat-artwork blur filtering left fewer than two usable source images.".to_string(),
            );
        }
        // Matching and the panorama compositor use the prepared-vector index
        // as the pose-map key. Reassign it after filtering so removing a blurry
        // source cannot leave a hole between `ImageInfo::id` and that map.
        for (index, image) in image_data.iter_mut().enumerate() {
            image.id = index;
        }
    }

    let shared_raw_display_gain = if (focus_stack || alignment_mode == AlignmentMode::FlatArtwork)
        && !test_skip_stack_raw_exposure_normalization()
        && test_stack_raw_fixed_gain().is_none()
        && !test_disable_shared_raw_normalization()
    {
        shared_stack_raw_display_gain(&raw_display_highs.into_inner().unwrap_or_default())
    } else {
        None
    };
    if let Some(gain) = shared_raw_display_gain {
        println!(
            "Shared RAW display normalization: gain={gain:.3} from {} frame percentiles",
            image_paths.len()
        );
    }

    // Keep one bounded source cache for the whole run so the compositor and
    // Quality_Gate can share a post-normalisation render without retaining an
    // unbounded set of full-resolution RAWs.  Non-focus runs have no
    // Quality_Gate consumer and use a zero-byte budget, preserving their
    // historical loading behaviour while keeping the closure wiring uniform.
    let source_render_cache = Arc::new(Mutex::new(SourceRenderCache::with_backing(
        if focus_stack {
            source_render_cache_max_bytes()
        } else {
            0
        },
        8 * 1024 * 1024 * 1024,
    )));

    println!(
        "Image loading and feature detection completed in {:.2?}\n",
        start_time.elapsed()
    );
    if let Some(recorder) = stack_report.as_ref() {
        recorder.record_prepare_seconds(start_time.elapsed().as_secs_f64());
    }

    let start_time = Instant::now();
    let exhaustive_search = !scalable_stack
        || (blend_mode == BlendMode::FocusStack
            && image_data.len() <= FOCUS_AUTO_ORDER_EXHAUSTIVE_MAX_SOURCES)
        || (SCALE_ROBUST_EXHAUSTIVE_MIN_SOURCES..=SCALE_ROBUST_EXHAUSTIVE_MAX_SOURCES)
            .contains(&image_data.len());
    let matching_strategy = if exhaustive_search {
        "all pairwise"
    } else {
        "ordered-neighbor + visual retrieval"
    };
    let _ = app_handle.emit(
        progress_event,
        format!("Finding image matches ({matching_strategy})..."),
    );
    println!("Finding {matching_strategy} matches (in parallel)...");
    let projection = alignment_mode.projection_for(blend_mode);
    let mut pairwise_matches: HashMap<(usize, usize), MatchInfo> = HashMap::new();

    #[cfg(test)]
    let sequence_only = std::env::var_os("RAW_EDITOR_STACK_SEQUENCE_ONLY").is_some();
    #[cfg(not(test))]
    let sequence_only = false;

    let (pairs_to_check, candidate_pair_plan) = if sequence_only {
        (Vec::new(), Default::default())
    } else {
        pairs_to_match_for_images_with_plan(&image_data, blend_mode)
    };
    let matched_pair_count = Mutex::new(0);
    let pair_progress_step = (pairs_to_check.len() / 100).max(1);

    // One candidate pair through the verified matcher, stored in the (i, j)
    // key orientation.
    let match_candidate_pair = |i: usize, j: usize| -> Option<MatchInfo> {
        // Focus-stack matching is not perfectly symmetric: the ratio test and
        // local NCC search are evaluated from source to target. Use a stable
        // path-based direction, then convert back to the (i, j) key orientation.
        // Otherwise changing import order can produce a different transform graph
        // and expose defocus halos at object silhouettes. Keep panorama matching's
        // established direction unchanged.
        let (source_index, target_index, invert_for_storage) =
            if blend_mode == BlendMode::FocusStack {
                canonical_match_direction(&image_data, i, j)
            } else {
                (i, j, false)
            };
        let source_image = &image_data[source_index];
        let target_image = &image_data[target_index];
        let mut match_info = match_image_pair(
            source_image,
            target_image,
            projection,
            blend_mode,
            alignment_mode,
            scale_robust_alignment,
            true,
            false,
        )?;
        if blend_mode == BlendMode::FocusStack {
            // Record the fit before it is rotated into the key orientation;
            // see `MatchInfo::canonical_homography` (需求 14.6).
            match_info.canonical_homography = Some(match_info.homography);
        }
        if invert_for_storage {
            match_info.homography = match_info.homography.try_inverse()?;
            match_info.points = match_info
                .points
                .into_iter()
                .map(|(source, target)| (target, source))
                .collect();
            match_info.candidate_points = match_info
                .candidate_points
                .into_iter()
                .map(|(source, target)| (target, source))
                .collect();
            match_info.top_candidate_points = match_info
                .top_candidate_points
                .into_iter()
                .map(|(source, target)| (target, source))
                .collect();
            match_info.dense_focus_points = match_info
                .dense_focus_points
                .into_iter()
                .map(|(source, target)| (target, source))
                .collect();
            match_info.foreground_feature_points = match_info
                .foreground_feature_points
                .into_iter()
                .map(|(source, target)| (target, source))
                .collect();
        }
        Some(match_info)
    };
    let match_results: Vec<Option<((usize, usize), MatchInfo)>> = pairs_to_check
        .par_iter()
        .map(|&(i, j)| {
            if degradation::run_generation_changed_for(run_generation) {
                return None;
            }
            let _progress = PairMatchProgress {
                completed: &matched_pair_count,
                total: pairs_to_check.len(),
                progress_step: pair_progress_step,
                app_handle: &app_handle,
                progress_event,
            };
            Some(((i, j), match_candidate_pair(i, j)?))
        })
        .collect();
    ensure_focus_memory_available(rss_sampler.as_ref())?;

    for result in match_results.into_iter().flatten() {
        pairwise_matches.insert(result.0, result.1);
    }
    if sequence_only {
        add_capture_sequence_bridges(&image_data, &mut pairwise_matches);
    }
    // Filename adjacency never creates or clears a focus-stack edge. The old
    // filename-window recovery pass (clear + retry on natural-sort neighbours)
    // was removed in favour of the geometry-driven retry below: a capture
    // sequence may reset to another raster row, and repeated seals/figures can
    // make such a false edge look convincing. Scan-position edges are therefore
    // never synthesized from filename order or a coarse NCC peak; if the full
    // feature/RANSAC matcher finds no evidence the stack stays disconnected and
    // is rejected instead of rendered as a duplicated collage.
    let mut rescue_pair_count = 0usize;
    if scalable_stack && focus_stack && !sequence_only {
        // A disconnected focus stack gets a bounded, evidence-only retry. The
        // old retry examined only filename-window boundaries, which is exactly
        // where a raster reset can masquerade as a neighbouring tile. Search
        // the strongest frames in every component pair instead, and accept a
        // bridge only when the normal feature/RANSAC matcher returns a real
        // geometric match (never a synthetic/coarse bridge).
        let mut rescue_cache = HashMap::<usize, ImageInfo>::new();
        for pass in 0..3 {
            let components = focus_overlap_components(&image_data, &pairwise_matches);
            if components.len() <= 1 {
                break;
            }
            let mut rescue_pairs = Vec::<(usize, usize, usize)>::new();
            for left_component_index in 0..components.len() {
                for right_component_index in left_component_index + 1..components.len() {
                    let mut left_candidates = components[left_component_index].clone();
                    let mut right_candidates = components[right_component_index].clone();
                    left_candidates.sort_by_key(|&index| {
                        std::cmp::Reverse(focus_alignment_support(&image_data[index]))
                    });
                    right_candidates.sort_by_key(|&index| {
                        std::cmp::Reverse(focus_alignment_support(&image_data[index]))
                    });
                    left_candidates.truncate(6);
                    right_candidates.truncate(6);
                    for &index in components[left_component_index]
                        .iter()
                        .chain(components[left_component_index].iter().rev())
                        .take(4)
                    {
                        if !left_candidates.contains(&index) {
                            left_candidates.push(index);
                        }
                    }
                    for &index in components[right_component_index]
                        .iter()
                        .chain(components[right_component_index].iter().rev())
                        .take(4)
                    {
                        if !right_candidates.contains(&index) {
                            right_candidates.push(index);
                        }
                    }
                    for &left in &left_candidates {
                        for &right in &right_candidates {
                            let key = (left.min(right), left.max(right));
                            if !pairwise_matches.contains_key(&key) {
                                rescue_pairs.push((
                                    focus_alignment_support(&image_data[left])
                                        + focus_alignment_support(&image_data[right]),
                                    left,
                                    right,
                                ));
                            }
                        }
                    }
                }
            }
            rescue_pairs
                .sort_by_key(|(support, left, right)| (std::cmp::Reverse(*support), *left, *right));
            rescue_pairs.truncate(128);
            if rescue_pairs.is_empty() {
                break;
            }
            println!(
                "Retrying {} disconnected focus component pair(s) with strict feature geometry (pass {})...",
                rescue_pairs.len(),
                pass + 1,
            );
            let mut added = 0usize;
            for (_, first, second) in rescue_pairs {
                let (source_index, target_index, invert_for_storage) =
                    canonical_match_direction(&image_data, first, second);
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    rescue_cache.entry(source_index)
                {
                    entry.insert(prepare_focus_rescue_image_from_analysis(
                        &image_data[source_index],
                        &brief_pairs,
                    )?);
                }
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    rescue_cache.entry(target_index)
                {
                    entry.insert(prepare_focus_rescue_image_from_analysis(
                        &image_data[target_index],
                        &brief_pairs,
                    )?);
                }
                let source = rescue_cache
                    .get(&source_index)
                    .expect("rescue source cached");
                let target = rescue_cache
                    .get(&target_index)
                    .expect("rescue target cached");
                let Some(mut match_info) = match_image_pair(
                    source,
                    target,
                    projection,
                    blend_mode,
                    alignment_mode,
                    true,
                    true,
                    true,
                ) else {
                    continue;
                };
                if !focus_rescue_match_is_verified(source, target, &match_info) {
                    println!(
                        "  - Rejected rescue candidate '{}' <-> '{}' after geometry validation",
                        Path::new(&image_data[first].filename)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        Path::new(&image_data[second].filename)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    );
                    continue;
                }
                // Record the fit before it is rotated into the key orientation;
                // see `MatchInfo::canonical_homography` (需求 14.6).
                match_info.canonical_homography = Some(match_info.homography);
                if invert_for_storage {
                    match_info.homography = match_info
                        .homography
                        .try_inverse()
                        .ok_or_else(|| "Failed to invert a focus rescue transform".to_string())?;
                    match_info.points = match_info
                        .points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                    match_info.candidate_points = match_info
                        .candidate_points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                    match_info.top_candidate_points = match_info
                        .top_candidate_points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                    match_info.dense_focus_points = match_info
                        .dense_focus_points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                    match_info.foreground_feature_points = match_info
                        .foreground_feature_points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                }
                let key = (first.min(second), first.max(second));
                println!(
                    "  - Accepted strict focus rescue: '{}' <-> '{}' ({} inliers)",
                    Path::new(&image_data[first].filename)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    Path::new(&image_data[second].filename)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    match_info.points.len()
                );
                pairwise_matches.insert(key, match_info);
                added += 1;
            }
            if added == 0 {
                break;
            }
            rescue_pair_count = rescue_pair_count.saturating_add(added);
        }
        let consensus_bridges = recover_focus_component_edges(&image_data, &mut pairwise_matches);
        rescue_pair_count = rescue_pair_count.saturating_add(consensus_bridges);
        if consensus_bridges > 0 {
            println!(
                "  - Recovered {consensus_bridges} component bridge(s) from multi-layer coarse consensus"
            );
        }
    }
    // Never invent a focus-stack edge from capture order. A large artwork is
    // commonly photographed in several raster passes and focus brackets, so a
    // filename-adjacent pair can be a scan reset rather than a neighbouring
    // tile. Every global pose must be connected by verified image evidence.
    println!(
        "Pairwise matching completed in {:.2?}\n",
        start_time.elapsed()
    );
    if let Some(recorder) = stack_report.as_ref() {
        recorder.record_matching_plan(
            start_time.elapsed().as_secs_f64(),
            stack_report::PairCountReport {
                base_pairs: candidate_pair_plan.base_pairs,
                retrieval_pairs: candidate_pair_plan.retrieval_pairs,
                candidate_pairs: candidate_pair_plan.final_pairs,
                verified_pairs: pairwise_matches.len(),
                rescue_pairs: rescue_pair_count,
            },
        );
    }

    if pairwise_matches.is_empty() {
        return Err(if scalable_stack && focus_stack {
            if exhaustive_search {
                "No overlap was found among the selected focus-stack images. Make sure the selection is one contiguous scene with sufficient overlap."
                    .to_string()
            } else {
                "No overlap was found among the automatic focus-stack candidate pairs. Large stacks use a bounded search; use frames with sufficient overlap or reduce the number of layers."
                    .to_string()
            }
        } else if scalable_stack {
            if exhaustive_search {
                "No overlap was found among the selected panorama images. Make sure the selection is one contiguous scene with sufficient overlap."
                    .to_string()
            } else {
                "No overlap was found between nearby images. For large panoramas, make sure consecutive images overlap."
                    .to_string()
            }
        } else {
            "No suitable matches found between any pair of images. Cannot create a panorama."
                .to_string()
        });
    }

    let start_time = Instant::now();
    let _ = app_handle.emit(progress_event, "Determining stitching order...");
    println!("Determining stitching order...");
    let compositor_choice = (blend_mode == BlendMode::FocusStack)
        .then(|| StackCompositorChoice::resolve(settings.stack_compositor.as_deref()));
    let defer_authoritative_station_solve =
        compositor_choice == Some(StackCompositorChoice::LayeredVirtualTile);
    let solve_focus_poses = |pairwise_matches: &HashMap<(usize, usize), MatchInfo>| {
        // The default two-stage path uses source images only to group stations
        // and establish each station's local tile geometry.  Its authoritative
        // requirement-6/7 report is produced later from the fused tiles, so an
        // early source-only support=1 graph must neither reject nor publish a
        // report that could overwrite the Virtual_Tile result.
        let mut closure = stack_report::ClosureReport::default();
        let mut station_relations = stack_report::StationRelationsReport::default();
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut stitching_order = build_focus_stack_stitching_order_with_report(
            &image_data,
            pairwise_matches,
            &mut closure,
            &mut station_relations,
            !defer_authoritative_station_solve,
        );
        #[cfg(test)]
        if std::env::var_os("RAW_EDITOR_STACK_PAIR_HARNESS_STOP_AFTER_RELATIONS").is_some() {
            stitching_order =
                pair_harness_disconnected_focus_geometry(&image_data, pairwise_matches);
        }
        let disconnected_component_count = station_relations.connectivity.components;
        if !defer_authoritative_station_solve {
            if let Some(recorder) = stack_report.as_ref() {
                recorder.update(|report| {
                    report.closure = closure;
                    report.station_relations = station_relations;
                });
            }
            if disconnected_component_count > 1 {
                return Err(geometry_disconnected_user_error(
                    disconnected_component_count,
                ));
            }
        }
        Ok(stitching_order)
    };
    let (ordered_indices, global_homographies) = if blend_mode == BlendMode::FocusStack {
        solve_focus_poses(&pairwise_matches)?
    } else {
        build_stitching_order(&image_data, &pairwise_matches)
    };
    // A large focus stack compares only candidate neighbours; frames the
    // solved poses put over each other but that were never compared are
    // matched now, and the poses are solved again with every pair that
    // verifies (`pose_guided_pairs`).
    let (ordered_indices, mut global_homographies) = if focus_stack
        && scalable_stack
        && projection == Projection::Planar
        && !sequence_only
    {
        let attempted = pairs_to_check
            .iter()
            .copied()
            .chain(pairwise_matches.keys().copied())
            .collect::<HashSet<_>>();
        let predicted = pose_predicted_pairs(&image_data, &global_homographies, &attempted);
        // A pair the matcher does not verify, usually a thin strip of
        // overlap, is measured by patches where the solved poses put it.
        let found = predicted
            .par_iter()
            .filter_map(|&(i, j)| {
                if degradation::run_generation_changed_for(run_generation) {
                    return None;
                }
                if let Some(match_info) = match_candidate_pair(i, j) {
                    return Some(((i, j), match_info, false));
                }
                let (source_index, target_index, invert_for_storage) =
                    canonical_match_direction(&image_data, i, j);
                let (source, target) = (&image_data[source_index], &image_data[target_index]);
                let mut match_info = patch_guided_match(
                    source,
                    target,
                    global_homographies.get(&source.id)?,
                    global_homographies.get(&target.id)?,
                )?;
                match_info.canonical_homography = Some(match_info.homography);
                if invert_for_storage {
                    match_info.homography = match_info.homography.try_inverse()?;
                    match_info.points = match_info
                        .points
                        .into_iter()
                        .map(|(source, target)| (target, source))
                        .collect();
                    match_info.candidate_points = match_info.points.clone();
                }
                Some(((i, j), match_info, true))
            })
            .collect::<Vec<_>>();
        let guided = found.iter().filter(|(_, _, guided)| *guided).count();
        let message = format!(
            "Matching {} pair(s) the solved poses overlap but the candidate search never compared: {} verified by features, {} by guided patches",
            predicted.len(),
            found.len() - guided,
            guided
        );
        println!("{message}");
        let _ = app_handle.emit(progress_event, message);
        if found.is_empty() {
            (ordered_indices, global_homographies)
        } else {
            pairwise_matches.extend(
                found
                    .into_iter()
                    .map(|(key, match_info, _)| (key, match_info)),
            );
            solve_focus_poses(&pairwise_matches)?
        }
    } else {
        (ordered_indices, global_homographies)
    };
    if blend_mode == BlendMode::Panorama
        && alignment_mode == AlignmentMode::FlatArtwork
        && let Some(refined) =
            refine_flat_artwork_tree_poses(&image_data, &pairwise_matches, &global_homographies)
    {
        global_homographies = refined;
    }
    // Several captures of one artwork: the canvas takes the scale and
    // orientation the composing capture has stitched alone (`capture_gauge`).
    if blend_mode == BlendMode::FocusStack
        && projection == Projection::Planar
        && let Some((reference, reanchored)) =
            composing_capture_gauge(&image_data, &global_homographies)
    {
        println!(
            "  - Several captures: the canvas follows the composing capture, anchored to its median-scale frame {}",
            Path::new(&image_data[reference].filename)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        );
        global_homographies = reanchored;
    }
    // Oblique frames of a large scan are solved again without, like the
    // frames that align with nothing (`capture_gauge::oblique_frames`).
    let oblique_paths = if focus_stack && scalable_stack && first_attempt {
        let oblique = oblique_frames(&image_data, &global_homographies);
        for &(index, ratio) in &oblique {
            println!(
                "  - Oblique frame {}: perspective spread {ratio:.2} times its capture's median",
                image_data[index].filename
            );
        }
        if !oblique.is_empty()
            && image_data.len() >= MIN_SCAN_SOURCES_TO_SKIP_UNALIGNED
            && oblique.len() * MAX_SKIPPED_SCAN_SOURCES_DENOMINATOR <= image_data.len()
        {
            oblique
                .iter()
                .map(|&(index, _)| image_data[index].filename.clone())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    #[cfg(test)]
    if blend_mode == BlendMode::FocusStack && !global_homographies.is_empty() {
        let all = image_data
            .iter()
            .map(|image| image.id)
            .collect::<HashSet<_>>();
        println!(
            "  - Canvas gauge: median canvas scale {:.3}, lowest-id source {:.3}",
            median_canvas_scale(&image_data, &global_homographies, &all),
            median_canvas_scale(
                &image_data,
                &global_homographies,
                &HashSet::from([image_data[0].id])
            ),
        );
    }
    let focus_layer_warp = (blend_mode == BlendMode::FocusStack).then(|| {
        build_focus_layer_warp(
            &image_data,
            &pairwise_matches,
            &global_homographies,
            projection,
        )
    });
    // Flat-artwork panorama inputs can still contain focus brackets at each
    // camera position. Build the same station/group map so the detail-preserving
    // source-owner compositor fuses those layers instead of treating every RAW
    // as a new panorama tile.
    let focus_station_grouping_outcome = if blend_mode == BlendMode::FocusStack
        || (blend_mode == BlendMode::Panorama && alignment_mode == AlignmentMode::FlatArtwork)
    {
        focus_capture_groups_with_grouping(&image_data, &pairwise_matches, &global_homographies)
    } else {
        None
    };
    let station_topology = focus_station_grouping_outcome
        .as_ref()
        .and_then(|(groups, _, _)| {
            (groups.len() >= 2).then(|| {
                // For long scans this is the exact pre-pose topology already
                // used by `solve_focus_capture_group_poses`. Compact
                // multi-station runs do not enter that solver yet, so infer
                // here from their image-level world centres. This value is
                // shared by reporting and the default layered compositor.
                topology::run_topology_snapshot()
                    .filter(|topology| topology.row.len() == groups.len())
                    .unwrap_or_else(|| {
                        let inferred =
                            focus_station_topology(&image_data, groups, &global_homographies);
                        topology::record_run_topology(inferred.clone());
                        inferred
                    })
            })
        });
    if let (Some(recorder), Some((groups, _, grouping))) = (
        stack_report.as_ref(),
        focus_station_grouping_outcome.as_ref(),
    ) {
        // 需求 1.7: member paths, evidence kind, score, inlier count and inlier
        // spatial support of every Capture_Station.  Task 9.1 augments these
        // same production records with displacement-derived topology indices.
        let stations = groups
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let evidence =
                    focus_station_binding_evidence(&group.members, &image_data, &pairwise_matches);
                let topology_ambiguous = station_topology
                    .as_ref()
                    .is_some_and(|topology| topology.ambiguous.binary_search(&index).is_ok());
                stack_report::StationRecord {
                    index,
                    row: station_topology
                        .as_ref()
                        .and_then(|topology| topology.row.get(index))
                        .map(|&row| row as usize),
                    column: station_topology
                        .as_ref()
                        .and_then(|topology| topology.column.get(index))
                        .map(|&column| column as usize),
                    topology_status: topology_ambiguous
                        .then(|| degradation::TOPOLOGY_INDEX_AMBIGUOUS.to_string()),
                    members: group
                        .members
                        .iter()
                        .filter_map(|&member| image_data.get(member))
                        .map(|image| image.filename.clone())
                        .collect(),
                    anchor: image_data
                        .get(group.anchor)
                        .map(|image| image.filename.clone())
                        .unwrap_or_default(),
                    evidence: evidence
                        .map(|evidence| stack_report::StationEvidenceRecord {
                            kind: StationEvidence::KIND.to_string(),
                            score: evidence.score,
                            inliers: evidence.inliers,
                            overlap_ncc: evidence.overlap_ncc,
                            spatial_support: evidence.spatial_support,
                            scale_ratio: evidence.scale_ratio,
                        })
                        .unwrap_or_default(),
                }
            })
            .collect::<Vec<_>>();
        // 需求 1.6: a source that satisfies the 需求 1.1 evidence with no other
        // source is reported by absolute path with its reason identifier, and the
        // remaining sources keep the grouping they would have had anyway.
        let isolated = excluded_source_records(
            &image_data,
            &grouping.isolated,
            degradation::GROUPING_NO_OVERLAP_EVIDENCE,
        );
        // 需求 1.4 / 1.10: every split position.
        let splits = grouping
            .splits
            .iter()
            .map(|split| stack_report::StationSplitRecord {
                station_index: split.component,
                position: split.position,
                reason: split.reason.to_string(),
                motion_ratio: split.motion_ratio,
            })
            .collect::<Vec<_>>();
        for split in &grouping.splits {
            degradation::record_run_degradation(
                split.reason,
                serde_json::json!({
                    "component": split.component,
                    "position": split.position,
                    "motion_ratio": split.motion_ratio,
                }),
            );
        }
        for record in &isolated {
            degradation::record_run_degradation(
                degradation::GROUPING_NO_OVERLAP_EVIDENCE,
                serde_json::json!({ "path": record.path }),
            );
        }
        let topology_report = station_topology.as_ref().map(|topology| {
            for &station_index in &topology.ambiguous {
                degradation::record_run_degradation(
                    degradation::TOPOLOGY_INDEX_AMBIGUOUS,
                    serde_json::json!({ "station_index": station_index }),
                );
            }
            if topology.truncated_count > 0 {
                degradation::record_run_degradation(
                    degradation::TOPOLOGY_CANDIDATES_TRUNCATED,
                    serde_json::json!({
                        "truncated_count": topology.truncated_count,
                        "truncation_min_score": topology.truncation_min_score,
                    }),
                );
            }
            stack_report::TopologyReport::from(topology)
        });
        recorder.update(|report| {
            report.grouping.station_count = stations.len();
            report.grouping.stations = stations;
            let scan = observe_singleton_scan(groups);
            report.grouping.source_scan = stack_report::SourceScanObservation {
                singleton_station_count: scan.singleton_station_count,
                multi_frame_station_count: scan.multi_frame_station_count,
                singleton_ratio: scan.singleton_ratio,
                detected: scan.detected,
                isolated_source_count: isolated.len(),
            };
            report.grouping.isolated = isolated;
            report.grouping.splits = splits;
            if let Some(topology) = topology_report {
                report.topology = topology;
            }
        });
    }
    #[cfg(test)]
    let source_raw_pair_diagnostics =
        if std::env::var_os("RAW_EDITOR_STACK_SOURCE_RAW_LAYER_DIAGNOSTICS").is_some() {
            focus_station_grouping_outcome
                .as_ref()
                .map(|(groups, _, _)| {
                    source_raw_layer_pair_diagnostics(&image_data, &pairwise_matches, groups)
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
    #[cfg(not(test))]
    let source_raw_pair_diagnostics = Vec::<stack_report::SourceRawPairDiagnosticRecord>::new();
    #[cfg(test)]
    let source_raw_direct_diagnostics =
        if std::env::var_os("RAW_EDITOR_STACK_SOURCE_RAW_DIRECT_DIAGNOSTICS").is_some() {
            focus_station_grouping_outcome
                .as_ref()
                .map(|(groups, _, _)| source_raw_direct_pair_diagnostics(&image_data, groups))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
    #[cfg(not(test))]
    let source_raw_direct_diagnostics =
        Vec::<stack_report::SourceRawDirectPairDiagnosticRecord>::new();
    let isolated_focus_source_count = focus_station_grouping_outcome
        .as_ref()
        .map(|(_, _, grouping)| grouping.isolated.len())
        .unwrap_or(0);
    let has_isolated_focus_sources = isolated_focus_source_count > 0;
    // A selection from several folders (several captures, or parts of one
    // put in folders of their own) is fused by the source-scan compositor on
    // the global poses, which composes from the first capture and lets any
    // other fill and lend detail (`panorama_utils::captures`). Its stations
    // need not relate: 枫鹰雉鸡's head was shot at 1.4 times the magnification
    // of its body, beyond what a station relation accepts.
    let several_captures = crate::panorama_utils::captures::spans_several_folders(
        &image_data.iter().collect::<Vec<_>>(),
    );
    let focus_capture_groups = focus_station_grouping_outcome.map(|(groups, _, _)| groups);
    let focus_capture_group_ids = focus_capture_groups.as_ref().map(|groups| {
        let mut ids = HashMap::new();
        for (group_index, group) in groups.iter().enumerate() {
            let group_id = u8::try_from(group_index + 1)
                .expect("focus stack source limit keeps group ids in u8");
            for &image_index in &group.members {
                ids.insert(image_data[image_index].id, group_id);
            }
        }
        ids
    });

    if ordered_indices.len() < 2 {
        return Err("Could not find a connected sequence of at least two images.".to_string());
    }

    let ordered_filenames: Vec<_> = ordered_indices
        .iter()
        .map(|&i| {
            Path::new(&image_data[i].filename)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        })
        .collect();
    println!("Stitching order determined: {:?}", ordered_filenames);
    let _ = app_handle.emit(
        progress_event,
        format!("Stitching order: {}", ordered_filenames.join(" -> ")),
    );
    let ordered_paths = ordered_indices
        .iter()
        .map(|&index| image_data[index].filename.clone())
        .collect::<Vec<_>>();

    let mut retained_full_images = HashMap::new();
    for image in &mut image_data {
        if let Some(full_image) = image.full_image.take() {
            retained_full_images.insert(image.id, full_image);
        }
    }
    let mut stitched_images_info: Vec<&ImageInfo> =
        ordered_indices.iter().map(|&i| &image_data[i]).collect();
    if alignment_mode == AlignmentMode::FlatArtwork {
        // A planar artwork mosaic benefits from a spatial render walk: every
        // new source should overlap pixels already materialised whenever the
        // solved geometry permits it. A plain y/x sort can start an entire
        // row with disjoint rectangles, which leaves those first layers with
        // no overlap from which to estimate a low-frequency tone field.
        let render_order = flat_artwork_overlap_render_order(
            &image_data,
            &ordered_indices,
            &global_homographies,
            focus_capture_group_ids.as_ref(),
        );
        stitched_images_info = render_order.iter().map(|&i| &image_data[i]).collect();
    } else if let Some(group_ids) = focus_capture_group_ids.as_ref() {
        order_focus_render_sources_by_capture_group(&mut stitched_images_info, group_ids);
    }
    let unstitched_count = image_data.len() - stitched_images_info.len();
    if unstitched_count > 0 {
        let stitched_indices = ordered_indices.iter().copied().collect::<HashSet<_>>();
        let unstitched_filenames = image_data
            .iter()
            .enumerate()
            .filter(|(index, _)| !stitched_indices.contains(index))
            .map(|(_, image)| {
                Path::new(&image.filename)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        let warning_msg = format!(
            "{} image(s) could not be aligned with the selected set: {}.",
            unstitched_count,
            unstitched_filenames.join(", ")
        );
        println!("{}", warning_msg);
        let _ = app_handle.emit(progress_event, warning_msg);
        let redundant_focus_sources = scalable_stack
            && focus_stack
            && focus_unstitched_sources_are_redundant(
                &image_data,
                &pairwise_matches,
                &stitched_indices,
            );
        if redundant_focus_sources {
            let message = "Continuing without weak interior focus source(s); verified neighbouring captures preserve their coverage.";
            println!("{}", message);
            let _ = app_handle.emit(progress_event, message);
        }
        let search_description = if exhaustive_search {
            "the full pairwise search"
        } else {
            "the bounded candidate search"
        };
        // A large scan goes on without the few frames that join it nowhere and
        // says so: 祁序1 and 祁序2 each carry a frame or two shot obliquely
        // past the edge of the work (DSC_3910, DSC_3911, DSC_6708), and
        // refusing the whole selection for them left the user to find and
        // remove them by hand.
        let skippable_scan_sources = scalable_stack
            && focus_stack
            && stitched_images_info.len() >= MIN_SCAN_SOURCES_TO_SKIP_UNALIGNED
            && unstitched_count * MAX_SKIPPED_SCAN_SOURCES_DENOMINATOR <= image_data.len();
        if skippable_scan_sources && !redundant_focus_sources {
            let paths = image_data
                .iter()
                .enumerate()
                .filter(|(index, _)| !stitched_indices.contains(index))
                .map(|(_, image)| image.filename.clone())
                .collect::<Vec<_>>();
            if first_attempt {
                return Err(LeftOutFrames {
                    unaligned: paths,
                    oblique: oblique_paths,
                }
                .retry_error());
            }
            println!(
                "  - Continuing without {unstitched_count} frame(s) of the scan that align with none of the others"
            );
            degradation::record_run_degradation(
                degradation::SCAN_UNALIGNED_SOURCES_SKIPPED,
                serde_json::json!({ "paths": paths }),
            );
        }
        if !redundant_focus_sources && !skippable_scan_sources {
            return Err(if scalable_stack && focus_stack {
                format!(
                    "Focus-stack geometry was rejected after strict feature/RANSAC retries: {unstitched_count} image(s) have no verified overlap in {search_description}. No unsafe collage was rendered; select one contiguous scene or ensure each layer has enough visual overlap."
                )
            } else if scalable_stack {
                format!(
                    "Could not align all selected panorama images; {unstitched_count} image(s) have no verified overlap in {search_description}. The selection may contain multiple independent scenes. Select one contiguous scene or ensure consecutive images overlap."
                )
            } else {
                format!(
                    "Could not align all selected images; {unstitched_count} image(s) have no verified overlap. The selection may contain multiple independent scenes; select one contiguous scene and retry."
                )
            });
        }
    }
    if !oblique_paths.is_empty() {
        return Err(LeftOutFrames {
            unaligned: Vec::new(),
            oblique: oblique_paths,
        }
        .retry_error());
    }
    println!(
        "Global homography calculation completed in {:.2?}\n",
        start_time.elapsed()
    );
    if let Some(recorder) = stack_report.as_ref() {
        recorder.record_ordering_seconds(start_time.elapsed().as_secs_f64());
    }

    let (full_canvas_width, full_canvas_height) = if blend_mode == BlendMode::FocusStack {
        stitching::output_canvas_dimensions_with_focus_warp(
            &stitched_images_info,
            &global_homographies,
            projection,
            focus_layer_warp.as_ref(),
        )
    } else {
        stitching::output_canvas_dimensions(&stitched_images_info, &global_homographies, projection)
    };
    if full_canvas_width == 0 || full_canvas_height == 0 {
        return Err("The aligned panorama canvas is empty or invalid.".to_string());
    }
    // The acceptance harness can persist the expensive alignment result for
    // offline ROI diagnostics.  This is compiled only into test binaries so
    // the production path has no environment-controlled behavior.
    #[cfg(test)]
    if let Some(cache_path) = std::env::var_os("RAW_EDITOR_STACK_ALIGNMENT_CACHE") {
        write_alignment_cache(
            Path::new(&cache_path),
            &image_data,
            &ordered_indices,
            &pairwise_matches,
            &global_homographies,
            focus_layer_warp.as_ref(),
            focus_capture_groups.as_deref(),
            projection,
            full_canvas_width,
            full_canvas_height,
        )?;
    }
    #[cfg(test)]
    if std::env::var_os("RAW_EDITOR_STACK_ALIGNMENT_ONLY").is_some() {
        println!(
            "Alignment-only acceptance: skipping source rendering after {}x{} geometry validation",
            full_canvas_width, full_canvas_height
        );
        return Ok(StitchOutcome {
            image: DynamicImage::ImageRgb32F(Rgb32FImage::new(1, 1)),
            coverage: None,
            full_canvas_width,
            full_canvas_height,
            render_scale: 1.0,
            ordered_paths,
            stack_report_path: None,
        });
    }
    let render_scale = if blend_mode == BlendMode::Panorama {
        memory_safe_panorama_render_scale(full_canvas_width, full_canvas_height)
    } else {
        1.0
    };
    #[cfg(test)]
    let render_scale = std::env::var("RAW_EDITOR_STACK_ACCEPTANCE_RENDER_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && (0.02..=1.0).contains(value))
        .unwrap_or(render_scale);
    let render_image_data = (render_scale < 1.0).then(|| {
        stitched_images_info
            .iter()
            .map(|image| scaled_render_image_info(image, render_scale))
            .collect::<Vec<_>>()
    });
    let render_images_info = render_image_data.as_ref().map_or_else(
        || stitched_images_info.clone(),
        |images| images.iter().collect::<Vec<_>>(),
    );
    #[cfg(test)]
    let mut render_images_info = render_images_info;
    #[cfg(test)]
    if std::env::var_os("RAW_EDITOR_STACK_ACCEPTANCE_GROUP_REPRESENTATIVES").is_some()
        && let Some(group_ids) = focus_capture_group_ids.as_ref()
    {
        let mut seen = HashSet::new();
        render_images_info.retain(|image| {
            group_ids
                .get(&image.id)
                .is_some_and(|group| seen.insert(*group))
        });
        println!(
            "Acceptance geometry/illumination preview: rendering {} capture-group representative(s)",
            render_images_info.len()
        );
    }
    let scaled_global_homographies;
    let render_homographies = if render_scale < 1.0 {
        scaled_global_homographies =
            scaled_source_render_homographies(&global_homographies, render_scale);
        let (render_width, render_height) = stitching::output_canvas_dimensions(
            &render_images_info,
            &scaled_global_homographies,
            projection,
        );
        let render_percentage = render_scale * 100.0;
        let message = format!(
            "Large canvas {full_canvas_width}x{full_canvas_height}; pre-scaling sources and rendering a memory-safe {render_width}x{render_height} result ({render_percentage:.0}%)."
        );
        println!("{message}");
        let _ = app_handle.emit(progress_event, &message);
        &scaled_global_homographies
    } else {
        &global_homographies
    };

    let start_time = Instant::now();
    let _ = app_handle.emit(progress_event, "Warping and blending images...");
    println!("Warping and blending images with progressive optimal seams...");

    let mut native_fusion_cache =
        NativeFusionCache::with_backing(native_fusion_cache_max_bytes(), 4 * 1024 * 1024 * 1024);
    let mut tile_payload_stats = stack_report::TilePayloadReport::default();
    let test_stack_raw_fixed_gain_string =
        test_stack_raw_fixed_gain().map(|value| value.to_string());
    let render_processing_fingerprint = || {
        processing_fingerprint(
            raw_exposure_reference,
            shared_raw_display_gain,
            test_stack_raw_fixed_gain_string.as_deref(),
            test_skip_stack_raw_exposure_normalization(),
        )
    };
    let source_render_cache_for_render = Arc::clone(&source_render_cache);
    let mut load_render_image = |image: &ImageInfo| {
        if degradation::run_generation_changed_for(run_generation) {
            source_render_cache_for_render.lock().unwrap().clear();
            return Err("image-stack run cancelled by a newer request".to_string());
        }
        if let Err(error) = ensure_focus_memory_available(rss_sampler.as_ref()) {
            source_render_cache_for_render.lock().unwrap().clear();
            return Err(error);
        }
        let processing_key_fingerprint = render_processing_fingerprint();
        let cache_key = SourceRenderCacheKey {
            path: image.filename.clone(),
            sha256: source_preflight
                .as_ref()
                .and_then(|preflight| preflight.record(&image.filename))
                .map(|record| record.sha256)
                .unwrap_or_default(),
            dimensions: image.dimensions(),
            processing_fingerprint: processing_key_fingerprint,
        };
        if let Some(cached) = source_render_cache_for_render
            .lock()
            .unwrap()
            .get(&cache_key, SourceRenderCacheStage::Render)
        {
            return Ok((*cached).clone());
        }
        let mut rendered = if let Some(full_image) = retained_full_images.remove(&image.id) {
            if full_image.dimensions() == image.dimensions() {
                Ok(full_image)
            } else {
                Ok(image::imageops::resize(
                    &full_image,
                    image.width,
                    image.height,
                    image::imageops::FilterType::Triangle,
                ))
            }
        } else {
            load_prepared_stack_source_with_preflight(
                &image.filename,
                &settings,
                raw_exposure_reference,
                source_preflight
                    .as_ref()
                    .and_then(|preflight| preflight.record(&image.filename)),
            )
            .map(|source| source_to_render_rgb32f(source.image, image.width, image.height))
        }?;
        if is_raw_file(&image.filename) {
            if let Some(gain) = test_stack_raw_fixed_gain() {
                rendered
                    .as_mut()
                    .par_iter_mut()
                    .for_each(|channel| *channel = (*channel * gain).clamp(0.0, 1.0));
            } else if let Some(gain) = shared_raw_display_gain {
                rendered
                    .as_mut()
                    .par_iter_mut()
                    .for_each(|channel| *channel = (*channel * gain).clamp(0.0, 1.0));
            } else if !test_skip_stack_raw_exposure_normalization() {
                normalize_stack_raw_display_exposure(&mut rendered);
            }
        }
        let rendered = Arc::new(rendered);
        source_render_cache_for_render
            .lock()
            .unwrap()
            .insert(cache_key, Arc::clone(&rendered));
        Ok((*rendered).clone())
    };
    let sequence_gap_aware = blend_mode == BlendMode::FocusStack
        && pairwise_matches
            .values()
            .any(|match_info| match_info.sequence_bridge);
    // Set once the Virtual_Tile stage replaces the source-stage station poses
    // (a rendering-prior repair or the authoritative station solve): the
    // stations then no longer sit where the source-stage canvas above was
    // measured.
    let mut station_poses_replaced = false;
    #[allow(clippy::type_complexity)]
    let mut quality_planes: Option<(
        GrayImage,
        Vec<u16>,
        Vec<f32>,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        u64,
        (f64, f64),
    )> = None;
    let mut owner_reverse_lookup_failures = stack_report::OwnerReverseLookupFailures::default();
    let mut confidence_scores = stack_report::ConfidenceScoreDistribution {
        winner_histogram: vec![0; 21],
        runner_up_histogram: vec![0; 21],
        ..Default::default()
    };
    // The output Coverage_Mask the export writes as alpha (需求 10.6).
    let mut output_coverage: Option<GrayImage> = None;
    let mut legacy_coverage_observation: Option<
        crate::panorama_utils::mosaic::MosaicCoverageObservation,
    > = None;
    let mut quality_sources: Option<Vec<quality_gate_runner::QualitySource>> = None;
    let mut diagnostics_world_origin: Option<(f64, f64)> = None;
    let mut legacy_quality_relations = None;
    let mut legacy_native_evidence = None;
    let mut panorama = match blend_mode {
        // A flat artwork scan is a source mosaic, not a photographic panorama.
        // Keep one native source owner for each output pixel so the seam pass
        // cannot average displaced ink, weave, or brush texture. The existing
        // detail-preserving compositor uses its tiled path automatically for
        // this canvas size and only applies a low-frequency illumination field.
        BlendMode::Panorama if alignment_mode == AlignmentMode::FlatArtwork => {
            println!("Warping and blending flat artwork with detail-preserving ownership...");
            crate::panorama_utils::mosaic::detail_preserving_mosaic(
                &render_images_info,
                render_homographies,
                projection,
                focus_capture_group_ids.as_ref(),
                // FlatArtwork is a position mosaic even when grouping found a
                // single connected component.  Keep every source eligible for
                // a geometry-aware seam; otherwise the streaming compositor
                // treats later tiles as focus planes and leaves rectangular
                // source ownership blocks.
                true,
                crate::panorama_utils::mosaic::MosaicToneFinish::ContentLevelling,
                app_handle.clone(),
                progress_event,
                &mut load_render_image,
            )
        }
        // A PSD set is a planar mosaic of already-fused stations. Average
        // nothing across overlaps: refine the poses natively, pick the tile
        // that delivers the most output-pixel detail per region and blend
        // only the low-frequency band across seams.
        BlendMode::Panorama if psd_source_scan && projection == Projection::Planar => {
            println!("Warping and blending PSD scan tiles with sharpness-aware ownership...");
            let mut load_scan_source = |image: &ImageInfo| {
                ensure_focus_memory_available(rss_sampler.as_ref())?;
                let prepared = load_prepared_stack_source_with_preflight(
                    &image.filename,
                    &settings,
                    raw_exposure_reference,
                    source_preflight
                        .as_ref()
                        .and_then(|preflight| preflight.record(&image.filename)),
                )?;
                let valid = crate::panorama_utils::scan_mosaic::opaque_source_mask(
                    &prepared.image,
                    image.width,
                    image.height,
                );
                let rgb = source_to_render_rgb32f(prepared.image, image.width, image.height);
                Ok(crate::panorama_utils::scan_mosaic::ScanSource { rgb, valid })
            };
            crate::panorama_utils::scan_mosaic::planar_scan_mosaic(
                &render_images_info,
                render_homographies,
                app_handle.clone(),
                progress_event,
                &mut load_scan_source,
            )
            .map(|composed| {
                // The refined poses and the detail-preserving output grid
                // define the delivered canvas.
                station_poses_replaced = true;
                output_coverage = Some(composed.coverage);
                composed.image
            })
        }
        BlendMode::Panorama => stitching::progressive_seam_stitcher(
            &render_images_info,
            render_homographies,
            projection,
            alignment_mode == AlignmentMode::FlatArtwork || psd_source_scan,
            app_handle.clone(),
            progress_event,
            &mut load_render_image,
        ),
        BlendMode::FocusStack => {
            // Collapse every evidence-backed focus bracket before composing
            // stations.  The virtual-tile path is deliberately selected by
            // the inferred groups, never by filename ranges or a fixture's
            // expected station count.
            //
            // 需求 15.2: the compositor comes from a setting, not from an
            // environment variable, and an unset setting is the default layered
            // path.  需求 15.10: every comparison path is therefore off unless a
            // developer opts in.
            let configured_compositor =
                compositor_choice.expect("focus-stack compositor choice resolved above");
            // A long moving scan can produce Capture_Stations that are (almost)
            // all single frames — grouping may still pair a near-duplicate
            // frame — or leave a source isolated from the station graph. There
            // is no local focus bracket to fuse at most positions in that
            // shape; treating every frame as a Virtual_Tile and then re-solving
            // their poses compounds projective closure drift and multiplies the
            // runtime, while omitting an isolated source loses a real input.
            // Keep the default layered compositor for multi-frame stations, but
            // route this source-backed shape through the proven global focus
            // compositor. An explicit persisted compositor still wins, so
            // comparison runs remain reproducible.
            let singleton_scan_detected = focus_capture_groups
                .as_deref()
                .is_some_and(capture_groups_form_singleton_scan);
            // Test-only A/B switch: compose a single-folder bracketed stack
            // with the streaming source-scan compositor several captures use.
            #[cfg(test)]
            let forced_source_scan =
                as_source_scan || std::env::var_os("RAW_EDITOR_FORCE_SOURCE_SCAN").is_some();
            #[cfg(not(test))]
            let forced_source_scan = as_source_scan;
            let several_captures = several_captures || forced_source_scan;
            let source_scan_legacy_fallback = settings.stack_compositor.is_none()
                && configured_compositor == StackCompositorChoice::LayeredVirtualTile
                && (has_isolated_focus_sources || several_captures || singleton_scan_detected);
            let compositor_choice = if source_scan_legacy_fallback {
                if several_captures {
                    println!(
                        "  - Sources from several folders: fusing them with the legacy focus compositor on their global poses"
                    );
                } else {
                    println!(
                        "  - Singleton Capture_Station scan detected; preserving source global poses with the legacy focus compositor"
                    );
                }
                StackCompositorChoice::LegacySingleLayerMosaic
            } else {
                configured_compositor
            };
            // The legacy compositor's shifted-mosaic path is the safe route for
            // a moving source scan.  In this shape the grouping graph may still
            // collapse the scan into one connected component, so the regular
            // compact-stack heuristic cannot infer the motion from the group
            // count alone.  Mark this explicitly as sequence-gap-aware so the
            // detail-preserving compositor keeps every source on its solved
            // global pose and avoids the strict compact-station rejection loop.
            let compositor_sequence_gap_aware = sequence_gap_aware || source_scan_legacy_fallback;
            println!(
                "  - Focus compositor sequence-gap aware: {}",
                compositor_sequence_gap_aware
            );
            if compositor_choice.is_comparison_path() {
                println!(
                    "  - Focus compositor comparison path selected: {}",
                    compositor_choice.as_identifier()
                );
            }
            let station_count = focus_capture_groups.as_ref().map(|groups| groups.len());
            let path_selection = select_and_record_run_path(
                station_count,
                compositor_choice,
                stack_report.as_deref(),
            );
            let fallback_reason = if source_scan_legacy_fallback {
                Some(match (singleton_scan_detected, has_isolated_focus_sources) {
                    (true, true) => "singleton_source_scan_with_isolated_source",
                    (true, false) => "singleton_source_scan",
                    (false, true) => "isolated_source",
                    // A selection from several folders (or the test-only
                    // forced source scan) composes on the global poses.
                    (false, false) if several_captures => "several_captures",
                    (false, false) => unreachable!(
                        "source_scan_legacy_fallback requires a singleton scan, an isolated source or several captures"
                    ),
                }
                .to_string())
            } else {
                None
            };
            if let Some(recorder) = stack_report.as_deref() {
                recorder.set_path_selection_observation(
                    settings
                        .stack_compositor
                        .as_deref()
                        .and_then(StackCompositorChoice::from_identifier)
                        .map(StackCompositorChoice::selected_path),
                    path_selection.selected_path,
                    path_selection.use_virtual_tiles,
                    fallback_reason.clone(),
                );
            }
            let scan_observation = focus_capture_groups
                .as_deref()
                .map(observe_singleton_scan)
                .unwrap_or_default();
            println!(
                "  - Focus path observation: configured={}, stations={}, singleton_stations={}, multi_frame_stations={}, singleton_ratio={:.3}, isolated_sources={}, selected={}, use_virtual_tiles={}, fallback_reason={}",
                configured_compositor.as_identifier(),
                station_count.unwrap_or(0),
                scan_observation.singleton_station_count,
                scan_observation.multi_frame_station_count,
                scan_observation.singleton_ratio,
                isolated_focus_source_count,
                path_selection.selected_path.as_identifier(),
                path_selection.use_virtual_tiles,
                fallback_reason.as_deref().unwrap_or("none"),
            );
            if !path_selection.use_virtual_tiles {
                stitching::focus_stack_stitcher_observed(
                    &render_images_info,
                    render_homographies,
                    projection,
                    if render_scale < 1.0 {
                        // Test-only reduced renders validate global layout. Local
                        // focus bands are expressed in full-resolution coordinates
                        // and are exercised by the normal 1:1 acceptance render.
                        None
                    } else {
                        focus_layer_warp.as_ref()
                    },
                    focus_capture_group_ids.as_ref(),
                    compositor_sequence_gap_aware,
                    app_handle.clone(),
                    progress_event,
                    &mut load_render_image,
                )
                .map(|(image, mut observation)| {
                    output_coverage = observation
                        .as_mut()
                        .and_then(|observation| observation.coverage.take());
                    if let Some(mut native) = observation.as_mut().and_then(|o| o.quality.take()) {
                        let source_pairs = pairwise_matches.iter().filter(|(_,info)| !info.sequence_bridge)
                            .map(|(&(left,right),_)| (left.min(right),left.max(right)))
                            .collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>();
                        let station_by_source = native.report.sources.iter().map(|source| (source.source_id,source.capture_station_id)).collect::<std::collections::BTreeMap<_,_>>();
                        legacy_quality_relations = Some(source_pairs.iter().filter_map(|&(left,right)| {
                            let left=*station_by_source.get(&left)?;let right=*station_by_source.get(&right)?;
                            (left!=right).then_some((left.min(right),left.max(right)))
                        }).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>());
                        native.report.accepted_source_pairs=source_pairs;
                        let coverage=output_coverage.as_ref().expect("observed native coverage").clone();
                        quality_planes=Some((coverage,native.ownership,native.confidence,native.textured,native.shortfall,native.disagreement,native.unresolved,native.origin));
                        owner_reverse_lookup_failures.evidence_missing=native.unresolved;
                        confidence_scores=native.confidence_scores;
                        legacy_native_evidence=Some(native.report);
                        quality_sources=Some(native.sources);
                        println!("  - Legacy native Quality_Gate evidence retained; unresolved pixels: {}",native.unresolved);
                    }
                    legacy_coverage_observation = observation;
                    image
                })
            } else {
                let groups = focus_capture_groups.as_ref().expect("checked above");
                // The focus grouping indices refer to the source list, while
                // the compositor must use the render-scaled metadata.  Using
                // `image_data` here silently mixed full-resolution dimensions
                // with scaled homographies and produced oversized, distorted
                // virtual tiles in reduced renders.
                let render_by_id = render_images_info
                    .iter()
                    .map(|image| (image.id, *image))
                    .collect::<HashMap<_, _>>();
                let group_images = groups
                    .iter()
                    .map(|group| {
                        group
                            .members
                            .iter()
                            .filter_map(|&index| {
                                let source = image_data.get(index)?;
                                let image = render_by_id.get(&source.id).copied()?;
                                render_homographies.contains_key(&image.id).then_some(image)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                let group_slices = group_images.iter().map(Vec::as_slice).collect::<Vec<_>>();
                let groups_complete = group_images
                    .iter()
                    .zip(groups.iter())
                    .all(|(members, group)| members.len() == group.members.len());
                let tile_focus_warp = if render_scale < 1.0 {
                    None
                } else {
                    focus_layer_warp.as_ref()
                };
                // Fuse in a station's own anchor grid. Baking uncertain global
                // placement into these pixels made the subsequent station
                // solve try to undo a distorted image through a bounded repair.
                let anchor_frames = if compositor_choice
                    == StackCompositorChoice::LayeredVirtualTile
                    && projection == Projection::Planar
                {
                    Some(
                        focus_anchor_render_frames(
                            groups,
                            &image_data,
                            render_homographies,
                            tile_focus_warp,
                        )
                        .ok_or("cannot establish camera-station anchor coordinates")?,
                    )
                } else {
                    None
                };
                let anchor_layout = anchor_frames
                    .as_ref()
                    .map(|frames| frames.anchor_to_world.clone());
                let mut station_render_homographies = anchor_frames.as_ref().map_or_else(
                    || render_homographies.clone(),
                    |frames| frames.homographies.clone(),
                );
                let mut station_focus_warp = anchor_frames.as_ref().map_or_else(
                    || tile_focus_warp.cloned(),
                    |frames| frames.focus_warp.clone(),
                );
                let geometries = if groups_complete {
                    group_slices
                        .iter()
                        .map(|group| {
                            stitching::focus_stack_virtual_tile_geometry(
                                group,
                                &station_render_homographies,
                                projection,
                                station_focus_warp.as_ref(),
                            )
                        })
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| {
                            "one or more inferred groups have invalid bounds".to_string()
                        })
                } else {
                    Err("one or more inferred groups lack a rendered source".to_string())
                };
                if let Ok(mut geometries) = geometries {
                    // Feed the default layered compositor in the canonical
                    // row/column order inferred by Capture_Topology_Model.
                    // Continuous projected centres, source names and the
                    // candidate source path must not break topology ties or
                    // change seam accumulation (任务 9.10, 需求 14.6).
                    let station_topology = station_topology
                        .as_ref()
                        .expect("multi-station layered composition requires inferred topology");
                    let group_order =
                        focus_source_order_group_compositor_order(groups.len(), station_topology);
                    println!(
                        "  - Focus virtual-tile compositor order: {}",
                        group_order
                            .iter()
                            .map(|group_index| (group_index + 1).to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    );
                    println!(
                        "  - Composing {} focus virtual tile(s) from inferred capture groups",
                        geometries.len()
                    );

                    let mut tile_infos = Vec::with_capacity(group_order.len());
                    let mut tile_homographies = HashMap::with_capacity(group_order.len());
                    let mut tile_group_indices = HashMap::with_capacity(group_order.len());
                    for group_index in 0..groups.len() {
                        let geometry = geometries[group_index];
                        let tile_id = usize::MAX.saturating_sub(group_index);
                        let source_ids = group_slices[group_index]
                            .iter()
                            .map(|image| image.id.to_string())
                            .collect::<Vec<_>>()
                            .join(",");
                        let placement = anchor_layout
                            .as_ref()
                            .map_or(geometry.tile_to_world, |anchors| {
                                anchors[group_index] * geometry.tile_to_world
                            });
                        tile_homographies.insert(tile_id, placement);
                        tile_group_indices.insert(tile_id, group_index);
                        tile_infos.push(ImageInfo {
                            id: tile_id,
                            filename: format!(
                                "virtual://focus-group-{}-{}",
                                group_index + 1,
                                source_ids
                            ),
                            width: geometry.width,
                            height: geometry.height,
                            // Replaced by the finest probe plane once rendered.
                            alignment_image: GrayImage::new(1, 1),
                            full_image: None,
                            scale_factor: 1.0,
                            focal_length_35mm: None,
                            source_footprint: None,
                            overview_reference: false,
                            features: Vec::new(),
                            top_features: Vec::new(),
                            foreground_range: None,
                            foreground_mask: None,
                            horizontal_edge_rows: Vec::new(),
                            vertical_edge_columns: Vec::new(),
                        });
                    }

                    // Matching and composition share complete native station results.
                    // Source snapshots are immutable for this run; geometry/warp and
                    // processing settings are checked again on every cache access.
                    let native_source_keys = group_slices
                        .iter()
                        .map(|group| {
                            let mut digest = Sha256::new();
                            for source in *group {
                                if let Some(record) = source_preflight
                                    .as_ref()
                                    .and_then(|preflight| preflight.record(&source.filename))
                                {
                                    digest.update(record.sha256);
                                }
                            }
                            NativeFusionSourceKey::new(group, digest.finalize().into())
                        })
                        .collect::<Vec<_>>();
                    let mut pyramid = VirtualTileMatchPyramid::new(
                        virtual_tile_pyramid_factors(
                            geometries
                                .iter()
                                .map(|geometry| geometry.width.max(geometry.height))
                                .min()
                                .unwrap_or(0),
                        ),
                        tile_infos.len(),
                    );
                    let station_count = tile_infos.len();
                    let mut station_density_samples = vec![
                            super::output_density::StationDensitySamples::default();
                            tile_infos.len()
                        ];
                    for (group_index, tile) in tile_infos.iter_mut().enumerate() {
                        let _ = app_handle.emit(
                            progress_event,
                            format!(
                                "Fusing capture station {} of {station_count}",
                                group_index + 1
                            ),
                        );
                        let (gray, coverage, density_samples) = render_virtual_tile_match_plane(
                            group_slices[group_index],
                            &station_render_homographies,
                            projection,
                            station_focus_warp.as_ref(),
                            group_index,
                            geometries[group_index],
                            app_handle.clone(),
                            progress_event,
                            &mut load_render_image,
                            &mut native_fusion_cache,
                            &native_source_keys[group_index],
                            render_processing_fingerprint(),
                            rss_sampler.as_ref(),
                        )?;
                        station_density_samples[group_index] = density_samples;
                        install_virtual_tile_match_planes(
                            tile,
                            &mut pyramid,
                            group_index,
                            &gray,
                            &coverage,
                            &brief_pairs,
                        )?;
                    }
                    #[cfg(test)]
                    if std::env::var_os("RAW_EDITOR_STACK_STRUCTURAL_ORACLE").is_some() {
                        if tile_infos.len() != 2 {
                            return Err(format!(
                                "structural oracle requires exactly two Virtual_Tiles, got {}",
                                tile_infos.len()
                            ));
                        }
                        let record =
                            structural_oracle::run_structural_oracle(&tile_infos, &pyramid);
                        let report_dir = std::env::var_os("RAW_EDITOR_STACK_REPORT_DIR")
                            .map(PathBuf::from)
                            .ok_or_else(|| {
                                "RAW_EDITOR_STACK_REPORT_DIR is required by structural oracle"
                                    .to_string()
                            })?;
                        std::fs::write(
                            report_dir.join("structural-oracle.json"),
                            serde_json::to_vec_pretty(&record)
                                .map_err(|error| error.to_string())?,
                        )
                        .map_err(|error| error.to_string())?;
                        return Err(
                            "structural oracle harness stopped before production relation selection"
                                .to_string(),
                        );
                    }

                    let _ = app_handle.emit(progress_event, "Relating capture stations...");
                    let (mut tile_relations, mut tile_relation_candidates) =
                        virtual_tile_measure_prior_relations(
                            &tile_infos,
                            &pyramid,
                            &tile_homographies,
                            station_topology,
                            None,
                            false,
                        );

                    // A station whose rendering prior is grossly wrong cannot be
                    // reached by any bounded probe. Only candidates that join
                    // two different prior-consistent clusters get a prior-free
                    // covered-feature proposal; a proposal the coarse-to-fine
                    // probe verifies may move the unfixed cluster's prior, whose
                    // stations are then rendered once more and measured again
                    // around the repaired prior. A prior-free hypothesis enters
                    // the solver only after passing the complete shared final
                    // Station_Relation gate; weaker fits remain proposals only.
                    let mut prior_repair_records = Vec::new();
                    if tile_infos.len() >= 2 {
                        let authoritative_pairs = virtual_tile_authoritative_pairs(
                            &tile_relations,
                            &tile_infos,
                            pyramid.solver_coverages(),
                        );
                        let prior_free_pairs = virtual_tile_prior_free_candidate_pairs(
                            tile_infos.len(),
                            &authoritative_pairs,
                            station_topology,
                        );
                        let mut proposals = Vec::new();
                        for (left, right) in prior_free_pairs {
                            let mut feature_relation_passed = false;
                            if let Some((seed, feature_inliers)) = virtual_tile_prior_free_relation(
                                pyramid.feature_factors[left],
                                &tile_infos[left].features,
                                pyramid.feature_factors[right],
                                &tile_infos[right].features,
                                tile_infos[left].dimensions(),
                            ) {
                                let (verified, mut diagnostic) = virtual_tile_pyramid_station_match(
                                    left,
                                    right,
                                    &pyramid,
                                    &seed,
                                    VIRTUAL_TILE_SEED_PRIOR_FREE,
                                );
                                diagnostic.prior_free_inliers = feature_inliers;
                                let selection = select_virtual_tile_relation_hypothesis(
                                    &tile_infos,
                                    left,
                                    right,
                                    &verified,
                                    pyramid.solver_coverages(),
                                );
                                if let Some(selection) = selection.as_ref() {
                                    diagnostic.hypotheses = selection.outcomes.clone();
                                }
                                populate_station_relation_candidate_geometry(
                                    &mut diagnostic,
                                    &tile_infos,
                                    pyramid.solver_coverages(),
                                    &tile_homographies,
                                );
                                log_virtual_tile_candidate(&diagnostic);
                                if let Some(selection) =
                                    selection.filter(|selection| selection.passes)
                                {
                                    feature_relation_passed = true;
                                    // A BRIEF seed retains its established repair behaviour.
                                    tile_relations
                                        .entry((left, right))
                                        .or_default()
                                        .extend(verified.clone());
                                    proposals.push(VirtualTilePriorProposal {
                                        left,
                                        right,
                                        left_to_right: selection.relation.homography,
                                        inliers: selection.relation.inliers,
                                    });
                                } else if virtual_tile_prior_free_seed_fallback_allowed(&diagnostic)
                                {
                                    proposals.push(VirtualTilePriorProposal {
                                        left,
                                        right,
                                        left_to_right: seed,
                                        inliers: feature_inliers,
                                    });
                                }
                                replace_virtual_tile_candidate_record(
                                    &mut tile_relation_candidates,
                                    diagnostic,
                                );
                            }

                            // A prior-free feature seed is not guaranteed to find a
                            // basin when the station's rendering prior has drifted by
                            // an entire scan step. First reuse independently measured
                            // cross-Source_RAW relations to express a bounded local
                            // tile seed. This is still only a search basin: the
                            // Virtual_Tile matcher and shared final selector below
                            // remain the authority.
                            if !feature_relation_passed {
                                // Source poses and tile crops must share the same
                                // station-local frame. Global placement contains the
                                // uncertain cross-station prior and must not be
                                // composed into this independent source-derived seed.
                                let source_seeds = virtual_tile_source_match_proposals(
                                    group_slices[left],
                                    group_slices[right],
                                    &pairwise_matches,
                                    &station_render_homographies,
                                    &geometries[left],
                                    &geometries[right],
                                    render_scale,
                                );
                                for source_seed in source_seeds {
                                    let (verified, mut diagnostic) =
                                        virtual_tile_pyramid_station_match(
                                            left,
                                            right,
                                            &pyramid,
                                            &source_seed.left_to_right,
                                            VIRTUAL_TILE_SEED_SOURCE_MATCH,
                                        );
                                    diagnostic.prior_free_inliers = source_seed.inliers;
                                    let selection = select_virtual_tile_relation_hypothesis(
                                        &tile_infos,
                                        left,
                                        right,
                                        &verified,
                                        pyramid.solver_coverages(),
                                    );
                                    if let Some(selection) = selection.as_ref() {
                                        diagnostic.hypotheses = selection.outcomes.clone();
                                    }
                                    populate_station_relation_candidate_geometry(
                                        &mut diagnostic,
                                        &tile_infos,
                                        pyramid.solver_coverages(),
                                        &tile_homographies,
                                    );
                                    log_virtual_tile_candidate(&diagnostic);
                                    replace_virtual_tile_candidate_record(
                                        &mut tile_relation_candidates,
                                        diagnostic,
                                    );
                                    let Some(selection) =
                                        selection.filter(|selection| selection.passes)
                                    else {
                                        continue;
                                    };
                                    feature_relation_passed = true;
                                    tile_relations
                                        .entry((left, right))
                                        .or_default()
                                        .extend(verified);
                                    proposals.push(VirtualTilePriorProposal {
                                        left,
                                        right,
                                        left_to_right: selection.relation.homography,
                                        inliers: selection.relation.inliers,
                                    });
                                    break;
                                }
                            }

                            // A prior-free feature or source-pair seed can still
                            // miss when the station's rendering prior has drifted
                            // by an entire scan step. In that case use the cached,
                            // Coverage_Mask-only ultra-coarse planes to propose a
                            // small set of bounded-similarity seeds. These are
                            // proposal basins only: every seed must still run the
                            // ordinary coarse-to-fine matcher and the shared final
                            // Station_Relation selector before it can enter either
                            // `tile_relations` or prior repair.
                            if !feature_relation_passed {
                                let global = pyramid
                                    .global_planes
                                    .get(left)
                                    .and_then(Option::as_ref)
                                    .zip(pyramid.global_planes.get(right).and_then(Option::as_ref))
                                    .map(|(left_plane, right_plane)| {
                                        virtual_tile_global_similarity_proposals(
                                            left_plane,
                                            right_plane,
                                        )
                                    })
                                    .unwrap_or_default();
                                let global_records = global
                                    .iter()
                                    .enumerate()
                                    .map(|(rank, proposal)| {
                                        stack_report::StationRelationGlobalProposalRecord {
                                            rank,
                                            score: proposal.score,
                                            overlap_samples: proposal.overlap_samples,
                                            left_factor: proposal.left_factor,
                                            right_factor: proposal.right_factor,
                                            translation_x_px: proposal.left_to_right[(0, 2)],
                                            translation_y_px: proposal.left_to_right[(1, 2)],
                                            scale: proposal.scale,
                                            rotation_degrees: proposal.rotation_degrees,
                                        }
                                    })
                                    .collect::<Vec<_>>();
                                for proposal in global {
                                    let (verified, mut diagnostic) =
                                        virtual_tile_pyramid_station_match(
                                            left,
                                            right,
                                            &pyramid,
                                            &proposal.left_to_right,
                                            VIRTUAL_TILE_SEED_GLOBAL_COVERAGE,
                                        );
                                    diagnostic.global_proposals = global_records.clone();
                                    let selection = select_virtual_tile_relation_hypothesis(
                                        &tile_infos,
                                        left,
                                        right,
                                        &verified,
                                        pyramid.solver_coverages(),
                                    );
                                    if let Some(selection) = selection.as_ref() {
                                        diagnostic.hypotheses = selection.outcomes.clone();
                                    }
                                    populate_station_relation_candidate_geometry(
                                        &mut diagnostic,
                                        &tile_infos,
                                        pyramid.solver_coverages(),
                                        &tile_homographies,
                                    );
                                    log_virtual_tile_candidate(&diagnostic);
                                    replace_virtual_tile_candidate_record(
                                        &mut tile_relation_candidates,
                                        diagnostic,
                                    );
                                    let Some(selection) =
                                        selection.filter(|selection| selection.passes)
                                    else {
                                        continue;
                                    };
                                    // The global score selected a basin only. The
                                    // measured hypothesis is the sole evidence that
                                    // is allowed to enter the authoritative graph.
                                    tile_relations
                                        .entry((left, right))
                                        .or_default()
                                        .extend(verified);
                                    proposals.push(VirtualTilePriorProposal {
                                        left,
                                        right,
                                        left_to_right: selection.relation.homography,
                                        inliers: selection.relation.inliers,
                                    });
                                    break;
                                }
                            }
                        }
                        let authoritative_pairs = virtual_tile_authoritative_pairs(
                            &tile_relations,
                            &tile_infos,
                            pyramid.solver_coverages(),
                        );
                        let station_tile_to_world = tile_infos
                            .iter()
                            .map(|tile| tile_homographies[&tile.id])
                            .collect::<Vec<_>>();
                        let station_world_centres = geometries
                            .iter()
                            .zip(&station_tile_to_world)
                            .map(|(geometry, tile_to_world)| {
                                transformed_point(
                                    tile_to_world,
                                    Point2::new(
                                        f64::from(geometry.width) * 0.5,
                                        f64::from(geometry.height) * 0.5,
                                    ),
                                )
                            })
                            .collect::<Option<Vec<_>>>()
                            .unwrap_or_default();
                        let repairs = plan_virtual_tile_prior_repairs_with_centres(
                            tile_infos.len(),
                            &authoritative_pairs,
                            &proposals,
                            &station_tile_to_world,
                            &station_world_centres,
                            station_topology,
                        );
                        let mut repaired = BTreeSet::new();
                        let mut repair_clusters =
                            BTreeMap::<usize, Vec<&VirtualTilePriorRepair>>::new();
                        for repair in &repairs {
                            repair_clusters
                                .entry(repair.cluster_root)
                                .or_default()
                                .push(repair);
                        }
                        for cluster_repairs in repair_clusters.values() {
                            // Preflight every member on one copy. No rendering
                            // prior is committed unless the entire cluster has
                            // valid poses, geometry, centre shift and scale; a
                            // partially moved cluster would split stations
                            // that the authoritative relations hold together.
                            let mut candidate_homographies = station_render_homographies.clone();
                            let mut candidate_focus_warp = station_focus_warp.clone();
                            let mut candidates = Vec::with_capacity(cluster_repairs.len());
                            let mut rejected = None;
                            for &repair in cluster_repairs {
                                let station = repair.station;
                                if !apply_virtual_tile_prior_repair(
                                    group_slices[station],
                                    &repair.world_correction,
                                    &mut candidate_homographies,
                                    candidate_focus_warp.as_mut(),
                                ) {
                                    rejected = Some((
                                        station,
                                        "a corrected source pose is not a valid planar pose"
                                            .to_string(),
                                    ));
                                    break;
                                }
                                let Some(candidate_geometry) =
                                    stitching::focus_stack_virtual_tile_geometry(
                                        group_slices[station],
                                        &candidate_homographies,
                                        projection,
                                        candidate_focus_warp.as_ref(),
                                    )
                                else {
                                    rejected = Some((
                                        station,
                                        "corrected geometry is invalid".to_string(),
                                    ));
                                    break;
                                };
                                let Some((center_shift_px, correction_scale_ratio)) =
                                    station_world_centres.get(station).and_then(|&centre| {
                                        virtual_tile_prior_repair_measurements(
                                            &repair.world_correction,
                                            centre,
                                        )
                                    })
                                else {
                                    rejected = Some((
                                        station,
                                        "correction measurements are invalid".to_string(),
                                    ));
                                    break;
                                };
                                if !virtual_tile_prior_repair_is_bounded(
                                    center_shift_px,
                                    correction_scale_ratio,
                                ) {
                                    rejected = Some((
                                        station,
                                        format!(
                                            "correction is outside bounds (shift {center_shift_px:.1}px, scale {correction_scale_ratio:.4})"
                                        ),
                                    ));
                                    break;
                                }
                                candidates.push((
                                    repair,
                                    candidate_geometry,
                                    center_shift_px,
                                    correction_scale_ratio,
                                ));
                            }
                            if let Some((station, reason)) = rejected {
                                println!(
                                    "  - Virtual_Tile prior repair cluster containing station {station} rejected atomically: {reason}"
                                );
                                continue;
                            }
                            station_render_homographies = candidate_homographies;
                            station_focus_warp = candidate_focus_warp;
                            for (repair, geometry, center_shift_px, correction_scale_ratio) in
                                candidates
                            {
                                let station = repair.station;
                                println!(
                                    "  - Virtual_Tile prior repair: station {station} moved {center_shift_px:.1}px (scale {correction_scale_ratio:.4}) onto station {} via prior-free relation {}->{} ({} verified inliers); rendering it once more",
                                    repair.fixed_station,
                                    repair.relation.0,
                                    repair.relation.1,
                                    repair.relation_inliers,
                                );
                                geometries[station] = geometry;
                                let tile = &mut tile_infos[station];
                                tile.width = geometry.width;
                                tile.height = geometry.height;
                                tile_homographies.insert(tile.id, geometry.tile_to_world);
                                let (gray, coverage, density_samples) =
                                    render_virtual_tile_match_plane(
                                        group_slices[station],
                                        &station_render_homographies,
                                        projection,
                                        station_focus_warp.as_ref(),
                                        station,
                                        geometry,
                                        app_handle.clone(),
                                        progress_event,
                                        &mut load_render_image,
                                        &mut native_fusion_cache,
                                        &native_source_keys[station],
                                        render_processing_fingerprint(),
                                        rss_sampler.as_ref(),
                                    )?;
                                station_density_samples[station] = density_samples;
                                install_virtual_tile_match_planes(
                                    tile,
                                    &mut pyramid,
                                    station,
                                    &gray,
                                    &coverage,
                                    &brief_pairs,
                                )?;
                                repaired.insert(station);
                                prior_repair_records.push(stack_report::StationPriorRepairRecord {
                                    station,
                                    fixed_station: repair.fixed_station,
                                    relation_left: repair.relation.0,
                                    relation_right: repair.relation.1,
                                    relation_inliers: repair.relation_inliers,
                                    center_shift_px,
                                    correction_scale_ratio,
                                });
                            }
                        }
                        if !repaired.is_empty() {
                            station_poses_replaced = true;
                            let pairs = station_topology
                                .candidates
                                .iter()
                                .filter(|candidate| {
                                    repaired.contains(&candidate.left)
                                        || repaired.contains(&candidate.right)
                                })
                                .map(|candidate| {
                                    (
                                        candidate.left.min(candidate.right),
                                        candidate.left.max(candidate.right),
                                    )
                                })
                                .collect::<BTreeSet<_>>();
                            tile_relations.retain(|&(left, right), _| {
                                !pairs.contains(&(left.min(right), left.max(right)))
                            });
                            let (remeasured, remeasured_candidates) =
                                virtual_tile_measure_prior_relations(
                                    &tile_infos,
                                    &pyramid,
                                    &tile_homographies,
                                    station_topology,
                                    Some(&pairs),
                                    true,
                                );
                            tile_relations.extend(remeasured);
                            for record in remeasured_candidates {
                                replace_virtual_tile_candidate_record(
                                    &mut tile_relation_candidates,
                                    record,
                                );
                            }
                        }
                    }
                    let mut density_closure_evidence = stack_report::ClosureReport::default();
                    if compositor_choice == StackCompositorChoice::LayeredVirtualTile {
                        // Authoritative stage 4 starts only now: each ImageInfo
                        // is one focus-fused Virtual_Tile and every feature was
                        // extracted through its Coverage_Mask.  The shared
                        // relation/tree/closure core knows this evidence kind,
                        // so requirement 6.2's single-Source_RAW discard does
                        // not apply and no support value is fabricated.
                        let mut closure = stack_report::ClosureReport::default();
                        let mut station_relations = stack_report::StationRelationsReport::default();
                        if tile_infos.len() >= 2 {
                            let selected_station_relations =
                                select_virtual_tile_relation_hypotheses(
                                    &tile_infos,
                                    &tile_relations,
                                    pyramid.solver_coverages(),
                                );
                            let mut solved = solve_virtual_tile_station_poses_with_report(
                                &tile_infos,
                                pyramid.solver_coverages(),
                                &selected_station_relations,
                                &tile_homographies,
                                station_topology,
                                &mut closure,
                                &mut station_relations,
                            );
                            // Calibration uses measured native correspondence evidence before
                            // the geometry-only photometric rejection removes a relation.
                            // Fitted colour still has its own ordinary-range/MAD/DeltaE gates.
                            let mut photometric_pairs = station_relations
                                .accepted
                                .iter()
                                .map(|r| (r.left, r.right))
                                .collect::<Vec<_>>();
                            photometric_pairs.extend(native_photometric_pairs(
                                &selected_station_relations,
                                &tile_infos,
                                pyramid.solver_coverages(),
                            ));
                            photometric_pairs.sort_unstable();
                            photometric_pairs.dedup();
                            #[cfg(test)]
                            if let Some(directory) =
                                std::env::var_os("RAW_EDITOR_NATIVE_PROOF_DIAGNOSTICS_DIR")
                            {
                                let records = photometric_pairs.iter().map(|&(left, right)| {
                                    serde_json::json!({"left":left,"right":right,"calibration_eligible":true,
                                        "native_round_trip_matches":selected_station_relations.get(&(left,right)).map(|r|r.native_verified_points.len()).unwrap_or(0)})
                                }).collect::<Vec<_>>();
                                std::fs::create_dir_all(&directory).unwrap();
                                std::fs::write(
                                    Path::new(&directory).join("native-photometric-relations.json"),
                                    serde_json::to_vec(&records).unwrap(),
                                )
                                .unwrap();
                            }
                            tone::record_native_photometric_topology(tone::ToneStationTopology {
                                seam_candidates: Vec::new(),
                                seam_candidate_transforms: Vec::new(),
                                stations: tile_infos
                                    .iter()
                                    .enumerate()
                                    .map(|(station, tile)| (tile.id, station))
                                    .collect(),
                                accepted: photometric_pairs
                                    .into_iter()
                                    .filter_map(|(left, right)| {
                                        Some((tile_infos.get(left)?.id, tile_infos.get(right)?.id))
                                    })
                                    .collect(),
                            });
                            if let Some(refined) = refine_virtual_tile_joint_geometry(
                                &tile_infos,
                                &selected_station_relations,
                                &solved,
                                &mut closure,
                                &mut station_relations,
                            ) {
                                solved = refined;
                                for rejected in &closure.rejected_nonlinear_constraints {
                                    if let Some(candidate) =
                                        tile_relation_candidates.iter_mut().find(|c| {
                                            (c.left, c.right) == (rejected.left, rejected.right)
                                        })
                                    {
                                        candidate.failure_stage =
                                            "native_joint_validation_p95".to_string();
                                    }
                                }
                            }
                            let source_station_members = group_slices
                                .iter()
                                .map(|members| {
                                    members
                                        .iter()
                                        .map(|image| absolute_source_path(&image.filename))
                                        .collect::<Vec<_>>()
                                })
                                .collect::<Vec<_>>();
                            let accepted_pairs = station_relations
                                .accepted
                                .iter()
                                .map(|relation| (relation.left, relation.right))
                                .collect::<Vec<_>>();
                            let source_components = station_graph_components_from_members(
                                &source_station_members,
                                &accepted_pairs,
                            );
                            station_relations.connectivity.components = source_components.len();
                            station_relations.connectivity.component_member_counts =
                                source_components.iter().map(Vec::len).collect();
                            station_relations.connectivity.component_members = source_components;
                            let component_count = station_relations.connectivity.components;
                            // A locally measured adjacent pair can be removed
                            // by the strict global closure P95 gate while its
                            // own overlap remains valid for seam placement.
                            // Preserve that evidence for the compositor only;
                            // it must never become tone evidence or a pose
                            // constraint. The final Station_Relation gates
                            // remain unchanged here.
                            let authoritative_pairs = station_relations
                                .accepted
                                .iter()
                                .map(|relation| {
                                    (
                                        relation.left.min(relation.right),
                                        relation.left.max(relation.right),
                                    )
                                })
                                .collect::<BTreeSet<_>>();
                            // A visually overlapping pair can be rejected by
                            // the inferred row/column topology even when its
                            // local relation has enough inliers and spatial
                            // support to repair a known owner boundary.  Keep
                            // the normal adjacent-only rule, but let an
                            // explicit one-based pair request opt that pair
                            // into the seam-only evidence path.  This never
                            // changes the authoritative pose graph or the
                            // strict Station_Relation gates.
                            let explicitly_requested_seam_pairs =
                                std::env::var("RAW_EDITOR_STATION_LOCAL_RELATION_RESAMPLE_PAIR")
                                    .ok()
                                    .map(|value| {
                                        value
                                            .split(',')
                                            .filter_map(|part| {
                                                let (left, right) = part.trim().split_once('-')?;
                                                let left = left
                                                    .trim()
                                                    .parse::<usize>()
                                                    .ok()?
                                                    .checked_sub(1)?;
                                                let right = right
                                                    .trim()
                                                    .parse::<usize>()
                                                    .ok()?
                                                    .checked_sub(1)?;
                                                Some((left.min(right), left.max(right)))
                                            })
                                            .collect::<BTreeSet<_>>()
                                    })
                                    .unwrap_or_default();
                            let seam_refinement_station_pairs = tile_relation_candidates
                                .iter()
                                .filter(|candidate| {
                                    candidate.model_fitted
                                        && candidate.failure_stage == "fitted"
                                        && candidate.fitted_inliers >= STATION_RELATION_MIN_INLIERS
                                        && candidate.hull_support
                                            >= STATION_RELATION_MIN_SPATIAL_SUPPORT
                                        && candidate.hypotheses.iter().any(|hypothesis| {
                                            hypothesis.selected
                                                && hypothesis.rejection_reasons.is_empty()
                                        })
                                })
                                .filter_map(|candidate| {
                                    let left = candidate.left.min(candidate.right);
                                    let right = candidate.left.max(candidate.right);
                                    if left >= station_topology.row.len()
                                        || right >= station_topology.row.len()
                                        || left >= station_topology.column.len()
                                        || right >= station_topology.column.len()
                                    {
                                        return None;
                                    }
                                    let adjacent = (station_topology.row[left]
                                        == station_topology.row[right]
                                        && station_topology.column[left]
                                            .abs_diff(station_topology.column[right])
                                            == 1)
                                        || (station_topology.column[left]
                                            == station_topology.column[right]
                                            && station_topology.row[left]
                                                .abs_diff(station_topology.row[right])
                                                == 1);
                                    if !adjacent
                                        && !explicitly_requested_seam_pairs.contains(&(left, right))
                                    {
                                        return None;
                                    }
                                    Some((left, right))
                                })
                                .collect::<BTreeSet<_>>();
                            // Keep the owner-seam candidate list restricted to
                            // closure-rejected pairs, but retain locally fitted
                            // transforms for every adjacent pair.  A pair can
                            // be authoritative in the global pose graph and
                            // still need a small seam-only geometric
                            // refinement when the final-resolution owner edge
                            // crosses a painted stroke.  The compositor gates
                            // those authoritative refinements behind the
                            // explicit pair-scoped environment override, so
                            // this does not alter the accepted pose graph or
                            // widen the normal seam pass.
                            let seam_candidate_station_pairs = seam_refinement_station_pairs
                                .iter()
                                .copied()
                                .filter(|pair| !authoritative_pairs.contains(pair))
                                .collect::<BTreeSet<_>>();
                            let seam_candidates = seam_candidate_station_pairs
                                .iter()
                                .filter_map(|&(left, right)| {
                                    Some((tile_infos.get(left)?.id, tile_infos.get(right)?.id))
                                })
                                .collect::<Vec<_>>();
                            let seam_candidate_transforms = seam_refinement_station_pairs
                                .iter()
                                .filter_map(|&(left, right)| {
                                    let (hypotheses, reverse) = tile_relations
                                        .get(&(left, right))
                                        .map(|hypotheses| (hypotheses, false))
                                        .or_else(|| {
                                            tile_relations
                                                .get(&(right, left))
                                                .map(|hypotheses| (hypotheses, true))
                                        })?;
                                    let selection = select_virtual_tile_relation_hypothesis(
                                        &tile_infos,
                                        if reverse { right } else { left },
                                        if reverse { left } else { right },
                                        hypotheses,
                                        pyramid.solver_coverages(),
                                    )?;
                                    let homography = if reverse {
                                        selection.relation.homography.try_inverse()?
                                    } else {
                                        selection.relation.homography
                                    };
                                    let left_id = tile_infos.get(left)?.id;
                                    let right_id = tile_infos.get(right)?.id;
                                    Some((
                                        left_id,
                                        right_id,
                                        matrix3_row_major(&homography).map(f64::to_bits),
                                    ))
                                })
                                .collect::<Vec<_>>();
                            println!(
                                "  - Seam-only local transforms: {}",
                                seam_candidate_transforms.len()
                            );
                            // 需求 9.1: the Tone_Harmonizer samples only the
                            // overlaps of these accepted relations.
                            tone::record_run_topology(tone::ToneStationTopology {
                                stations: tile_infos
                                    .iter()
                                    .enumerate()
                                    .map(|(station, tile)| (tile.id, station))
                                    .collect(),
                                accepted: station_relations
                                    .accepted
                                    .iter()
                                    .filter_map(|relation| {
                                        Some((
                                            tile_infos.get(relation.left)?.id,
                                            tile_infos.get(relation.right)?.id,
                                        ))
                                    })
                                    .collect(),
                                seam_candidates,
                                seam_candidate_transforms,
                            });
                            station_relations.candidates = tile_relation_candidates.clone();
                            station_relations.source_raw_pair_diagnostics =
                                source_raw_pair_diagnostics.clone();
                            station_relations.source_raw_direct_diagnostics =
                                source_raw_direct_diagnostics.clone();
                            station_relations.summarize_candidate_measurements();
                            station_relations.prior_repairs = prior_repair_records.clone();
                            if let Some(recorder) = stack_report.as_ref() {
                                recorder.update(|report| {
                                    report.closure = closure.clone();
                                    report.station_relations = station_relations.clone();
                                });
                            }
                            #[cfg(test)]
                            if std::env::var_os(
                                "RAW_EDITOR_STACK_PAIR_HARNESS_STOP_AFTER_RELATIONS",
                            )
                            .is_some()
                            {
                                return Err("pair evidence harness stopped after Station_Relation"
                                    .to_string());
                            }
                            if component_count > 1 || solved.len() != tile_infos.len() {
                                println!(
                                    "  - {}",
                                    geometry_disconnected_user_error(component_count.max(2))
                                );
                                return Err(RETRY_AS_SOURCE_SCAN.to_string());
                            }
                            density_closure_evidence = closure.clone();
                            tile_homographies = solved;
                            apply_test_geometry_sensitivity(
                                &tile_infos,
                                &tile_group_indices,
                                &group_slices,
                                &mut tile_homographies,
                            );
                            if closure.geometry_model != "bounded_station_field" {
                                record_residual_warp_for_station_relations(
                                    &tile_infos,
                                    &tile_homographies,
                                    &selected_station_relations,
                                    &station_relations.accepted,
                                );
                            }
                            station_poses_replaced = true;
                            super::rejected_relation_check::check_rejected_relations(
                                &tile_infos,
                                &tile_homographies,
                                &selected_station_relations,
                                &mut station_relations,
                                pyramid.solver_coverages(),
                                &residual_warp::run_model_snapshot(),
                            );
                            for record in &station_relations.rejected_pose_disagreements {
                                println!(
                                    "  - Rejected relation {}/{} disagrees with the final poses: median {:.2}px, p95 {:.2}px ({:?})",
                                    record.left,
                                    record.right,
                                    record.median_px,
                                    record.p95_px,
                                    record.rejection_reasons
                                );
                            }
                            if let Some(recorder) = stack_report.as_ref() {
                                recorder.update(|report| {
                                    report.station_relations.rejected_pose_disagreements =
                                        station_relations.rejected_pose_disagreements.clone();
                                });
                            }
                            println!(
                                "  - Authoritative Virtual_Tile station solve accepted {} relation(s)",
                                station_relations.accepted.len()
                            );
                        }
                    } else if !tile_relations.is_empty() {
                        // Diagnostic comparison compositors retain their old
                        // image-space optimiser. Their authoritative source
                        // solve already ran before rendering.
                        let selected_tile_relations = select_virtual_tile_relation_hypotheses(
                            &tile_infos,
                            &tile_relations,
                            pyramid.solver_coverages(),
                        );
                        tile_homographies = optimize_focus_stack_global_homographies_with_reference(
                            &tile_infos,
                            &selected_tile_relations,
                            &tile_homographies,
                            0,
                        );
                    }

                    // Select the output lattice only after independent station
                    // evidence/closure have been finalized. Source/station-local
                    // sampling and direct correspondence units remain unchanged.
                    // A nonidentity world residual needs a coordinate adapter;
                    // until that is available, explicitly bypass this path.
                    #[cfg(test)]
                    apply_test_station_jacobian_scale(&tile_infos, &mut tile_homographies);
                    #[cfg(test)]
                    if std::env::var("RAW_EDITOR_TEST_MODE").as_deref() == Ok("density_diagnostics")
                        && let Some(directory) =
                            std::env::var_os("RAW_EDITOR_STREAMING_MOSAIC_DIAGNOSTICS_DIR")
                    {
                        super::output_density::write_density_diagnostics(
                            &station_density_samples,
                            &tile_homographies,
                            &tile_infos.iter().map(|tile| tile.id).collect::<Vec<_>>(),
                            &Path::new(&directory).join("density"),
                        )?;
                    }
                    #[cfg(test)]
                    if std::env::var("RAW_EDITOR_TEST_MODE").as_deref()
                        == Ok("residual_density_diagnostics")
                        && let Some(directory) =
                            std::env::var_os("RAW_EDITOR_STREAMING_MOSAIC_DIAGNOSTICS_DIR")
                    {
                        super::output_density::write_residual_density_diagnostics(
                            &station_density_samples,
                            &tile_homographies,
                            &tile_infos.iter().map(|tile| tile.id).collect::<Vec<_>>(),
                            &residual_warp::run_model_snapshot(),
                            &density_closure_evidence,
                            &Path::new(&directory).join("residual-density"),
                        )?;
                    }
                    if compositor_choice == StackCompositorChoice::LayeredVirtualTile {
                        let density_residual = residual_warp::run_model_snapshot();
                        let mut density = super::output_density::plan_output_density_with_residual(
                            &tile_infos.iter().map(|tile| tile.id).collect::<Vec<_>>(),
                            &tile_homographies,
                            &station_density_samples,
                            &density_residual,
                        )?;
                        if density.factor > 1.0 {
                            let closure_validation = super::output_density::validate_output_closure(
                                &mut density,
                                &density_closure_evidence,
                            );
                            if let Some(recorder) = stack_report.as_ref() {
                                recorder.update(|report| {
                                    report.composition.output_density = density.clone()
                                });
                            }
                            closure_validation?;
                        }
                        super::output_density::apply_output_density(
                            &mut tile_homographies,
                            density.factor,
                        );
                        // C7: the residual camera regions were solved in the
                        // unscaled world; move them into the scaled output
                        // frame together with the station poses.
                        if density.factor > 1.0 && !density_residual.identity() {
                            residual_warp::scale_run_model_regions(density.factor);
                            density.residual_region_world_scale = density.factor;
                        }
                        let density_tile_refs = tile_infos.iter().collect::<Vec<_>>();
                        let (density_width, density_height) = stitching::output_canvas_dimensions(
                            &density_tile_refs,
                            &tile_homographies,
                            Projection::Planar,
                        );
                        density.canvas_pixels =
                            u64::from(density_width) * u64::from(density_height);
                        // RGB32F + coverage + owner distance + station owner +
                        // source owner u16 + source boundary distance = 18 B/px.
                        // This is a lower bound, not a replacement for RSS guard.
                        density.output_plane_lower_bound_bytes =
                            density.canvas_pixels.saturating_mul(18);
                        if let Some(recorder) = stack_report.as_ref() {
                            recorder.update(|report| {
                                report.composition.output_density = density.clone()
                            });
                        }
                        if density.factor > 1.0 {
                            if let Some(error) = stack_pipeline::compositor::reject_oversized_canvas(
                                u64::from(density_width),
                                u64::from(density_height),
                            ) {
                                return Err(error);
                            }
                            if let Some(guard) = rss_sampler.as_ref() {
                                let current_rss =
                                    sysinfo::get_current_pid().ok().map_or(0, |pid| {
                                        let mut system = sysinfo::System::new();
                                        system.refresh_processes(
                                            sysinfo::ProcessesToUpdate::Some(&[pid]),
                                            true,
                                        );
                                        system.process(pid).map_or(0, |process| process.memory())
                                    });
                                if current_rss
                                    .saturating_add(density.output_plane_lower_bound_bytes)
                                    > guard.threshold_bytes
                                {
                                    degradation::record_run_degradation(
                                        degradation::MEMORY_THRESHOLD_EXCEEDED,
                                        serde_json::json!({"stage":"output_density", "factor":density.factor,
                                            "current_rss_bytes":current_rss, "output_plane_lower_bound_bytes":density.output_plane_lower_bound_bytes,
                                            "threshold_bytes":guard.threshold_bytes}),
                                    );
                                    return Err("memory threshold exceeded before output density allocation".into());
                                }
                            }
                        }
                        println!(
                            "  - Output density: {} factor={:.6} samples={} bypass={}",
                            density.status,
                            density.factor,
                            density.sample_count,
                            density.bypass_reason.as_deref().unwrap_or("none")
                        );
                        // The compositor derives canvas/origin, tone and owner
                        // maps from these poses and applies its existing canvas
                        // and memory rejection before allocating output planes.
                    }
                    let tile_refs = group_order
                        .iter()
                        .map(|&group_index| &tile_infos[group_index])
                        .collect::<Vec<_>>();
                    let mut station_masks: Vec<Option<stitching::FocusStackTileMasks>> =
                        (0..tile_infos.len()).map(|_| None).collect();
                    let mut station_sampling_origins = vec![(0.0f64, 0.0f64); tile_infos.len()];
                    // Complete cached results retain native owner/source evidence.
                    // Current compositor payloads remain streaming and are separate
                    // from the cache's conservative retained-byte budget.
                    let mut load_tile =
                        |tile: &ImageInfo, purpose: stitching::FocusTileLoadPurpose| {
                            tile_payload::record_request(&mut tile_payload_stats, purpose);
                            if let Some(recorder) = stack_report.as_ref() {
                                recorder.update(|report| {
                                    report.performance.tile_payload = tile_payload_stats
                                });
                            }
                            ensure_focus_memory_available(rss_sampler.as_ref())?;
                            let group_index =
                                tile_group_indices.get(&tile.id).copied().ok_or_else(|| {
                                    format!("Missing virtual tile provenance {}", tile.id)
                                })?;
                            let key = native_source_keys[group_index].cache_key(
                                &station_render_homographies,
                                projection,
                                station_focus_warp.as_ref(),
                                group_index,
                                render_processing_fingerprint(),
                            );
                            let rendered = native_fusion_cache.get_or_render(
                                group_index,
                                key,
                                FusionStage::Composition,
                                || {
                                    let _ = app_handle.emit(
                                        progress_event,
                                        format!(
                                            "Composing capture station {} of {}",
                                            group_index + 1,
                                            group_slices.len()
                                        ),
                                    );
                                    stitching::focus_stack_stitcher_unfilled(
                                        group_slices[group_index],
                                        &station_render_homographies,
                                        projection,
                                        station_focus_warp.as_ref(),
                                        None,
                                        group_index,
                                        false,
                                        app_handle.clone(),
                                        progress_event,
                                        &mut load_render_image,
                                    )
                                },
                            )?;
                            ensure_focus_memory_available(rss_sampler.as_ref())?;
                            let expected = geometries[group_index];
                            let (rendered_width, rendered_height) = rendered.image.dimensions();
                            if (rendered_width, rendered_height)
                                != (expected.width, expected.height)
                            {
                                return Err(format!(
                                    "Virtual tile {} dimensions changed from {}x{} to {}x{}",
                                    group_index,
                                    expected.width,
                                    expected.height,
                                    rendered_width,
                                    rendered_height
                                ));
                            }
                            // The render now also publishes the Coverage_Mask, the
                            // Ownership_Map and the Sharpness_Confidence it built at
                            // the focus selection's pixel write sites (需求 3.7 /
                            // 3.9 / 3.11 / 4.6).  The Virtual_Tile_Store (task 5.3)
                            // is what consumes the masks; the tile compositors below
                            // still take pixels only, so hand them the same pixel
                            // buffer as before.  The Focus_Fuser observations are
                            // attached to their Capture_Station here, because this is
                            // the first caller that knows which station was rendered
                            // (需求 3.5 / 3.8 / 3.9).
                            if let Some(masks) = rendered.masks.as_ref() {
                                station_masks[group_index] = Some(masks.clone());
                                station_sampling_origins[group_index] = rendered.sampling_origin;
                                let mut fusion = masks.fusion.clone();
                                fusion.station_index = group_index;
                                focus_fuser::record_run_station(fusion);

                                // Diagnostics are produced from the same masks and
                                // source metadata that drive the compositor.  The
                                // recorder is disabled by default, so these
                                // closures do not allocate or run during ordinary
                                // renders.
                                let members = group_slices[group_index]
                                    .iter()
                                    .map(|source| source.filename.clone())
                                    .collect::<Vec<_>>();
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::Members,
                                    "json",
                                    || serde_json::to_vec(&members).unwrap_or_default(),
                                );
                                let transforms = group_slices[group_index]
                                    .iter()
                                    .map(|source| {
                                        serde_json::json!({
                                            "path": source.filename,
                                            "width": source.width,
                                            "height": source.height,
                                        })
                                    })
                                    .collect::<Vec<_>>();
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::FrameTransforms,
                                    "json",
                                    || serde_json::to_vec(&transforms).unwrap_or_default(),
                                );
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::ResidualField,
                                    "json",
                                    || {
                                        serde_json::to_vec(&residual_warp::run_report_snapshot())
                                            .unwrap_or_default()
                                    },
                                );
                                let ownership = masks.ownership.owners().to_vec();
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::OwnershipMap,
                                    "json",
                                    || serde_json::to_vec(&ownership).unwrap_or_default(),
                                );
                                let confidence = masks.confidence.to_row_major();
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::SharpnessConfidence,
                                    "json",
                                    || serde_json::to_vec(&confidence).unwrap_or_default(),
                                );
                                let coverage = masks.coverage.covered().to_vec();
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::CoverageMask,
                                    "json",
                                    || serde_json::to_vec(&coverage).unwrap_or_default(),
                                );
                                diagnostics_recorder.record(
                                    group_index,
                                    DiagnosticItem::ToneField,
                                    "json",
                                    || {
                                        serde_json::to_vec(&tone::run_report_snapshot())
                                            .unwrap_or_default()
                                    },
                                );
                            }
                            let source_samples =
                                if compositor_choice == StackCompositorChoice::LayeredVirtualTile {
                                    let sources = tile_payload::load_owner_sources(
                                        purpose,
                                        rendered.masks.as_ref(),
                                        rendered.sampling_origin,
                                        group_slices[group_index],
                                        &mut load_render_image,
                                        &mut tile_payload_stats,
                                    );
                                    if let Some(recorder) = stack_report.as_ref() {
                                        recorder.update(|report| {
                                            report.performance.tile_payload = tile_payload_stats
                                        });
                                    }
                                    sources?
                                } else {
                                    None
                                };
                            let image = rendered.image.clone();
                            Ok(stitching::FocusTilePayload {
                                image,
                                sources: source_samples,
                            })
                        };
                    if let Some(recorder) = stack_report.as_ref() {
                        let tiles = tile_infos
                            .iter()
                            .enumerate()
                            .map(|(group_index, tile)| stack_report::VirtualTileReport {
                                station_index: group_index,
                                width: tile.width,
                                height: tile.height,
                                provenance: group_slices[group_index]
                                    .iter()
                                    .map(|image| stack_report::ProvenanceRecord {
                                        path: image.filename.clone(),
                                        ..Default::default()
                                    })
                                    .collect(),
                                ..Default::default()
                            })
                            .collect::<Vec<_>>();
                        recorder.update(|report| report.virtual_tiles = tiles);
                    }
                    if let Some(recorder) = stack_report.as_ref() {
                        // 任务 13.4 / 需求 11.6: 0.0 unless a diagnostic session
                        // overrode it.
                        let sharpen = f64::from(stitching::layered_final_sharpen_amount());
                        recorder.update(|report| report.composition.final_sharpen_amount = sharpen);
                    }
                    let tile_result = match compositor_choice {
                        // Comparison: the streaming detail-preserving mosaic.
                        StackCompositorChoice::StreamingMosaic => {
                            let tile_groups = tile_infos
                                .iter()
                                .enumerate()
                                .map(|(index, tile)| {
                                    (tile.id, (index + 1).min(u8::MAX as usize) as u8)
                                })
                                .collect::<HashMap<_, _>>();
                            crate::panorama_utils::mosaic::detail_preserving_mosaic(
                                &tile_refs,
                                &tile_homographies,
                                Projection::Planar,
                                Some(&tile_groups),
                                false,
                                crate::panorama_utils::mosaic::MosaicToneFinish::ContentLevelling,
                                app_handle.clone(),
                                progress_event,
                                &mut |tile| {
                                    load_tile(tile, stitching::FocusTileLoadPurpose::RasterOnly)
                                        .map(|payload| payload.image)
                                },
                            )
                        }
                        // Comparison: the image-space minimum-cost seam with a
                        // low-frequency multiband transition.  It was the
                        // default until 任务 13.1; it is order dependent and it
                        // crops and sharpens the delivered canvas, which
                        // 需求 10.2 / 10.3 / 11.6 no longer allow.
                        StackCompositorChoice::ProgressiveSeamTile => {
                            stitching::progressive_seam_stitcher(
                                &tile_refs,
                                &tile_homographies,
                                Projection::Planar,
                                false,
                                app_handle.clone(),
                                progress_event,
                                &mut |tile| {
                                    load_tile(tile, stitching::FocusTileLoadPurpose::RasterOnly)
                                        .map(|payload| payload.image)
                                },
                            )
                        }
                        // Default (需求 15.1): hard source-interior ownership,
                        // the covered union as the canvas and no second-pass
                        // sharpen.
                        //
                        // `LegacySingleLayerMosaic` never reaches this match —
                        // it clears `use_virtual_tiles` above — so it is folded
                        // in here instead of panicking on an unreachable arm.
                        StackCompositorChoice::LayeredVirtualTile
                        | StackCompositorChoice::LegacySingleLayerMosaic => {
                            ensure_focus_memory_available(rss_sampler.as_ref())?;
                            // The ownership planes are retained for the Quality_Gate. A
                            // compositor error still reaches the fallback renderer below.
                            stitching::layered_virtual_tile_compositor_with_ownership(
                                &tile_refs,
                                &tile_homographies,
                                Projection::Planar,
                                app_handle.clone(),
                                progress_event,
                                &mut load_tile,
                            )
                            .and_then(|rendered| {
                                if let Some(recorder) = stack_report.as_ref() {
                                    // One streaming payload is active here. The
                                    // run-level cache peak is added after composition.
                                    recorder.record_max_resident_virtual_tiles(1);
                                }
                                let (width, height) = rendered.coverage.dimensions();
                                // The compositor names the owning Virtual_Tile.  Resolve that
                                // name back through the station's focus Ownership_Map so the
                                // quality gate samples the actual Source_RAW that supplied the
                                // pixel (output -> station -> virtual-tile coordinate -> raw
                                // ownership cell), rather than a synthetic virtual path.
                                let mut raw_sources = Vec::new();
                                let mut raw_owner_ids = vec![Vec::new(); group_slices.len()];
                                let mut next_owner = 1u16;
                                let mut station_owner_slots = Vec::with_capacity(group_slices.len());
                                for station in 0..group_slices.len() {
                                    let masks = station_masks.get(station).and_then(Option::as_ref)
                                        .ok_or_else(|| format!("Missing native owner masks for station {station}"))?;
                                    let slots = tile_payload::validated_owner_slots(masks, group_slices[station])?;
                                    let station_to_world = tile_homographies
                                        .get(&tile_infos[station].id)
                                        .copied()
                                        .unwrap_or_else(Matrix3::identity);
                                    let station_origin = station_sampling_origins
                                        .get(station)
                                        .copied()
                                        .filter(|origin| origin.0.is_finite() && origin.1.is_finite())
                                        .ok_or_else(|| format!("Missing or non-finite native sampling origin for station {station}"))?;
                                    let station_crop = Matrix3::new(
                                        1.0,
                                        0.0,
                                        -station_origin.0,
                                        0.0,
                                        1.0,
                                        -station_origin.1,
                                        0.0,
                                        0.0,
                                        1.0,
                                    );
                                    // Preserve every published legend slot, including zero-owned
                                    // excluded members. Missing owned metadata is a contract error;
                                    // capture-group order is never an attribution fallback.
                                    for (source_index, slot) in slots.iter().enumerate() {
                                        let owner = next_owner;
                                        raw_owner_ids[station].push(owner);
                                        next_owner = next_owner.checked_add(1)
                                            .ok_or_else(|| "Native RAW owner identifiers exhausted".to_string())?;
                                        let Some(source) = slot.member else {
                                            // An absent zero-owned member retains its reserved ID.
                                            continue;
                                        };
                                        let native_displacement = station_masks
                                            .get(station)
                                            .and_then(Option::as_ref)
                                            .and_then(|masks| {
                                                masks
                                                    .native_displacements
                                                    .get(source_index)
                                                    .and_then(Option::as_ref)
                                                    .cloned()
                                            });
                                        // Keep station provenance even when no
                                        // native residual was needed. The
                                        // Quality_Gate reference must replay
                                        // the ordinary raw -> station-layer ->
                                        // final-tile sampling chain; using
                                        // `None` here would compare the output
                                        // against a sharper one-stage raw
                                        // sample and under-report gradient.
                                        let native_warp =
                                            station_render_homographies
                                                .get(&source.id)
                                                .copied()
                                                .map(|source_to_station| {
                                                    quality_gate_runner::NativeSourceWarp {
                                                        displacement: native_displacement,
                                                        source_to_station,
                                                        station_to_world,
                                                    }
                                                });
                                        raw_sources.push(quality_gate_runner::QualitySource {
                                            owner,
                                            path: source.filename.clone(),
                                            geometry: quality_gate::SourceGeometry {
                                                member_to_anchor: Matrix3::identity(),
                                                tile_to_world: station_to_world
                                                    * station_crop
                                                    * station_render_homographies
                                                        .get(&source.id)
                                                        .copied()
                                                        .unwrap_or_else(Matrix3::identity),
                                                station_id: station,
                                            },
                                            dimensions: (source.width, source.height),
                                            native_warp,
                                            native_registration: station_masks
                                                .get(station)
                                                .and_then(Option::as_ref)
                                                .and_then(|masks| {
                                                    masks.source_refinements.get(&source.id)
                                                })
                                                .and_then(|refinement| {
                                                    Some(quality_gate_runner::NativeReferenceMap {
                                                        mosaic_tone: None,
                                                        source_prefilter_divisor: 1.0,
                                                        world_to_station: station_to_world
                                                            .try_inverse()?,
                                                        station_to_world,
                                                        station_origin,
                                                        refinement: refinement.clone(),
                                                    })
                                                }),
                                        });
                                    }
                                    station_owner_slots.push(slots);
                                }
                                let mut ownership = rendered.ownership.owners().to_vec();
                                let mut confidence = vec![f32::NAN; ownership.len()];
                                let mut textured = vec![0u8; ownership.len()];
                                // 0..=100 stores owner shortfall in hundredths;
                                // 255 marks a covered pixel whose reverse lookup
                                // could not establish a Source_RAW owner.
                                let mut owner_shortfall = vec![u8::MAX; ownership.len()];
                                let mut owner_disagreement = vec![u8::MAX; ownership.len()];
                                #[cfg(test)]
                                let mut owner_cell_lookup = std::env::var_os(
                                    "RAW_EDITOR_FOCUS_FINAL_ROI_MAPPING_DIR",
                                )
                                .map(|_| vec![None::<(usize, usize, u16)>; ownership.len()]);
                                #[cfg(test)]
                                let unresolved_owner_directory = std::env::var_os(
                                    "RAW_EDITOR_FOCUS_OWNER_UNRESOLVED_DIR",
                                )
                                .map(PathBuf::from);
                                #[cfg(test)]
                                let mut unresolved_owner_records = BTreeMap::new();
                                // Report-only diagnostic plane: a non-transparent
                                // output sample whose exact bicubic footprint
                                // touched an uncovered station pixel.
                                let mut footprint_uncovered = vec![0u8; ownership.len()];
                                let mut unresolved_pixel_count = 0u64;
                                let reverse_residual = residual_warp::run_model_snapshot();
                                let covered_pixel = |index: usize| {
                                    rendered.coverage.covered().get(index).copied().unwrap_or(0)
                                        != 0
                                };
                                for (index, owner) in ownership.iter_mut().enumerate() {
                                    let compositor_owner = *owner;
                                    let tile_index = usize::from(compositor_owner).checked_sub(1);
                                    let Some(tile_index) = tile_index else {
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            owner_reverse_lookup_failures.compositor_owner_zero +=
                                                1;
                                        }
                                        continue;
                                    };
                                    let Some(&station) = group_order.get(tile_index) else {
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            owner_reverse_lookup_failures.station_missing += 1;
                                        }
                                        continue;
                                    };
                                    let Some(masks) =
                                        station_masks.get(station).and_then(Option::as_ref)
                                    else {
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            owner_reverse_lookup_failures.station_missing += 1;
                                        }
                                        continue;
                                    };
                                    let station_to_world = tile_homographies
                                        .get(&tile_infos[station].id)
                                        .copied()
                                        .unwrap_or_else(Matrix3::identity);
                                    let Some(world_to_station) = station_to_world.try_inverse()
                                    else {
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            owner_reverse_lookup_failures.transform_failed += 1;
                                        }
                                        continue;
                                    };
                                    let x = (index % width as usize) as f64;
                                    let y = (index / width as usize) as f64;
                                    let Some(local) = stitching::map_target_to_source_with_residual(
                                        &world_to_station,
                                        Point3::new(
                                            rendered.sampling_origin.0 + x,
                                            rendered.sampling_origin.1 + y,
                                            1.0,
                                        ),
                                        &tile_infos[station],
                                        projection,
                                        &reverse_residual,
                                    ) else {
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            owner_reverse_lookup_failures.transform_failed += 1;
                                        }
                                        continue;
                                    };
                                    let (mask_width, mask_height) = masks.ownership.dimensions();
                                    let rounded_x = local.x.round();
                                    let rounded_y = local.y.round();
                                    let mut rounded_has_owner = false;
                                    let mut footprint_has_uncovered = false;
                                    if rounded_x.is_finite() && rounded_y.is_finite() && mask_width > 0 && mask_height > 0 {
                                        if rounded_x >= 0.0 && rounded_y >= 0.0
                                            && rounded_x < f64::from(mask_width) && rounded_y < f64::from(mask_height)
                                        {
                                            rounded_has_owner = masks.ownership.owner_at(rounded_x as u32, rounded_y as u32) != 0;
                                        }
                                        // Report-only bicubic support diagnostic. It no longer
                                        // selects a RAW owner or any confidence/evidence cell.
                                        let floor_x = local.x.floor() as i64;
                                        let floor_y = local.y.floor() as i64;
                                        for dy in -1i64..=2 {
                                            for dx in -1i64..=2 {
                                                let (Some(px), Some(py)) = (floor_x.checked_add(dx), floor_y.checked_add(dy)) else { continue; };
                                                if px < 0 || py < 0 || px >= i64::from(mask_width) || py >= i64::from(mask_height) { continue; }
                                                if masks.coverage.covered().get(py as usize * mask_width as usize + px as usize).copied().unwrap_or(0) == 0 {
                                                    footprint_has_uncovered = true;
                                                }
                                            }
                                        }
                                    }
                                    let sampled = tile_payload::resolve_owner_evidence(
                                        masks, &station_owner_slots[station], &raw_owner_ids[station],
                                        station_sampling_origins[station], local,
                                    );
                                    if footprint_has_uncovered
                                        && rendered
                                            .image
                                            .get_pixel(x as u32, y as u32)
                                            .0
                                            .iter()
                                            .any(|value| *value > 1e-6)
                                    {
                                        footprint_uncovered[index] = 1;
                                    }
                                    let Some(sampled) = sampled else {
                                        #[cfg(test)]
                                        if unresolved_owner_directory.is_some() {
                                            let reason = if !rounded_x.is_finite()
                                                || !rounded_y.is_finite()
                                            {
                                                "transform_non_finite"
                                            } else if local.x < 0.0
                                                || local.y < 0.0
                                                || local.x >= f64::from(mask_width)
                                                || local.y >= f64::from(mask_height)
                                            {
                                                "local_out_of_bounds"
                                            } else {
                                                "raw_owner_unresolved"
                                            };
                                            unresolved_owner_records
                                                .entry(station)
                                                .or_insert_with(Vec::new)
                                                .push(serde_json::json!({
                                                    "station": station,
                                                    "output": {
                                                        "x": x,
                                                        "y": y,
                                                        "world_x": rendered.sampling_origin.0 + x,
                                                        "world_y": rendered.sampling_origin.1 + y,
                                                        "index": index,
                                                    },
                                                    "local": {
                                                        "x": local.x.is_finite().then_some(local.x),
                                                        "y": local.y.is_finite().then_some(local.y),
                                                    },
                                                    "rounded": {
                                                        "x": rounded_x.is_finite().then_some(rounded_x),
                                                        "y": rounded_y.is_finite().then_some(rounded_y),
                                                    },
                                                    "compositor_owner": compositor_owner,
                                                    "tile_index": tile_index,
                                                    "covered": covered_pixel(index),
                                                    "mask": {
                                                        "width": mask_width,
                                                        "height": mask_height,
                                                    },
                                                    "reason": reason,
                                                }));
                                        }
                                        *owner = 0;
                                        if covered_pixel(index) {
                                            unresolved_pixel_count += 1;
                                            if !rounded_x.is_finite() || !rounded_y.is_finite() {
                                                owner_reverse_lookup_failures.transform_failed += 1;
                                            } else if local.x < 0.0
                                                || local.y < 0.0
                                                || local.x >= f64::from(mask_width)
                                                || local.y >= f64::from(mask_height)
                                            {
                                                owner_reverse_lookup_failures.out_of_bounds += 1;
                                            } else {
                                                owner_reverse_lookup_failures
                                                    .raw_owner_unresolved += 1;
                                            }
                                        }
                                        continue;
                                    };
                                    if !rounded_has_owner {
                                        owner_reverse_lookup_failures.snapped_to_footprint += 1;
                                    }
                                    *owner = sampled.raw_owner;
                                    #[cfg(test)]
                                    if let Some(lookup) = owner_cell_lookup.as_mut() {
                                        let (sx, sy) = sampled.geometry.evidence_pixel;
                                        let raw_local = sampled.geometry.local_owner;
                                        let cell_size = masks.fusion.cell_size_px.max(1);
                                        let column = sx / cell_size;
                                        let row = sy / cell_size;
                                        let cell = (row * masks.fusion.grid.columns + column) as usize;
                                        lookup[index] = Some((station, cell, raw_local));
                                    }
                                    confidence[index] = sampled.confidence;
                                    textured[index] = sampled.textured;
                                    let evidence = sampled.sharpness;
                                    let shortfall = evidence.map_or(
                                        quality_gate_runner::OWNER_EVIDENCE_UNKNOWN,
                                        |evidence| {
                                            quality_gate_runner::quantize_hundredths(
                                                evidence.owner_shortfall(),
                                            )
                                        },
                                    );
                                    // An owned pixel without usable cell evidence
                                    // is an evidence gap, not a flat pixel (需求 11.12).
                                    if shortfall == quality_gate_runner::OWNER_EVIDENCE_UNKNOWN
                                        && covered_pixel(index)
                                    {
                                        unresolved_pixel_count += 1;
                                        owner_reverse_lookup_failures.evidence_missing += 1;
                                    }
                                    if let Some(evidence) = evidence {
                                        owner_shortfall[index] = shortfall;
                                        owner_disagreement[index] =
                                            quality_gate_runner::quantize_hundredths(
                                                evidence.disagreement,
                                            );
                                        quality_gate_runner::accumulate_confidence_score(
                                            &mut confidence_scores,
                                            rendered.coverage.covered()[index],
                                            confidence[index],
                                            textured[index],
                                            evidence,
                                        );
                                    }
                                }
                                #[cfg(test)]
                                if let Some(directory) = unresolved_owner_directory.as_ref() {
                                    write_unresolved_owner_diagnostics(
                                        directory,
                                        &unresolved_owner_records,
                                    )
                                    .expect("write unresolved owner diagnostics");
                                }
                                #[cfg(test)]
                                if let (Some(directory), Some(lookup)) = (
                                    std::env::var_os("RAW_EDITOR_FOCUS_FINAL_ROI_MAPPING_DIR"),
                                    owner_cell_lookup.as_ref(),
                                ) {
                                    let directory = PathBuf::from(directory);
                                    std::fs::create_dir_all(&directory)
                                        .expect("create final ROI mapping directory");
                                    let coverage_image = GrayImage::from_raw(
                                        width,
                                        height,
                                        rendered.coverage.covered().to_vec(),
                                    )
                                    .expect("valid final ROI mapping coverage");
                                    let rois = quality_gate_runner::select_sparse_rois(
                                        &coverage_image,
                                        &ownership,
                                        rendered.sampling_origin,
                                    );
                                    let margin = quality_gate::QUALITY_ROI_MARGIN as u32;
                                    let constraints = rois
                                        .iter()
                                        .filter_map(|roi| {
                                            let left = roi.x.checked_sub(margin)?;
                                            let top = roi.y.checked_sub(margin)?;
                                            let right = roi.x.checked_add(roi.side)?.checked_add(margin)?;
                                            let bottom = roi.y.checked_add(roi.side)?.checked_add(margin)?;
                                            if right > width || bottom > height {
                                                return None;
                                            }
                                            let mut cells = std::collections::BTreeSet::new();
                                            for y in top..bottom {
                                                for x in left..right {
                                                    let item = lookup[(y * width + x) as usize]?;
                                                    cells.insert(item);
                                                }
                                            }
                                            let mut stations = cells.iter().map(|item| item.0);
                                            let station = stations.next()?;
                                            if stations.any(|candidate| candidate != station) {
                                                return None;
                                            }
                                            let mut local_owners = cells.iter().map(|item| item.2);
                                            let local_owner = local_owners.next()?;
                                            if local_owners.any(|candidate| candidate != local_owner) {
                                                return None;
                                            }
                                            Some(serde_json::json!({
                                                "x": roi.x,
                                                "y": roi.y,
                                                "world_origin": roi.world_origin,
                                                "station": station,
                                                "local_owner": local_owner,
                                                "source_owner": roi.owner,
                                                "cells": cells.into_iter().map(|item| item.1).collect::<Vec<_>>(),
                                            }))
                                        })
                                        .collect::<Vec<_>>();
                                    let path = directory.join("final-owner-roi-constraints.json");
                                    let file = std::fs::File::create(&path)
                                        .expect("create final ROI mapping file");
                                    serde_json::to_writer_pretty(
                                        std::io::BufWriter::new(file),
                                        &constraints,
                                    )
                                    .expect("write final ROI mapping file");
                                }
                                let mut brightness_ratio_sum = 0.0f64;
                                let mut brightness_ratio_count = 0u64;
                                for (index, &incomplete) in footprint_uncovered.iter().enumerate() {
                                    if incomplete == 0 {
                                        continue;
                                    }
                                    let x = index % width as usize;
                                    let y = index / width as usize;
                                    let center = rendered.image.get_pixel(x as u32, y as u32).0;
                                    let center_luma = f64::from(center[0]) * 0.299
                                        + f64::from(center[1]) * 0.587
                                        + f64::from(center[2]) * 0.114;
                                    if !center_luma.is_finite() || center_luma <= 1e-6 {
                                        continue;
                                    }
                                    let mut neighbour_sum = 0.0f64;
                                    let mut neighbour_count = 0u32;
                                    for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                                        let nx = x as i32 + dx;
                                        let ny = y as i32 + dy;
                                        if nx < 0
                                            || ny < 0
                                            || nx >= width as i32
                                            || ny >= height as i32
                                        {
                                            continue;
                                        }
                                        let neighbour_index =
                                            ny as usize * width as usize + nx as usize;
                                        if footprint_uncovered[neighbour_index] != 0
                                            || rendered.coverage.covered()[neighbour_index] == 0
                                        {
                                            continue;
                                        }
                                        let pixel =
                                            rendered.image.get_pixel(nx as u32, ny as u32).0;
                                        let luma = f64::from(pixel[0]) * 0.299
                                            + f64::from(pixel[1]) * 0.587
                                            + f64::from(pixel[2]) * 0.114;
                                        if luma.is_finite() && luma > 1e-6 {
                                            neighbour_sum += luma;
                                            neighbour_count += 1;
                                        }
                                    }
                                    if neighbour_count > 0 {
                                        brightness_ratio_sum += center_luma
                                            / (neighbour_sum / f64::from(neighbour_count));
                                        brightness_ratio_count += 1;
                                    }
                                }
                                owner_reverse_lookup_failures.footprint_uncovered_nontransparent =
                                    footprint_uncovered
                                        .iter()
                                        .filter(|&&value| value != 0)
                                        .count() as u64;
                                owner_reverse_lookup_failures.footprint_brightness_ratio =
                                    (brightness_ratio_count > 0).then_some(
                                        brightness_ratio_sum / brightness_ratio_count as f64,
                                    );
                                quality_sources = Some(raw_sources);
                                let coverage_plane = GrayImage::from_raw(
                                    width,
                                    height,
                                    rendered.coverage.covered().to_vec(),
                                )
                                .unwrap_or_else(|| GrayImage::new(width, height));
                                output_coverage = Some(coverage_plane.clone());
                                quality_planes = Some((
                                    coverage_plane,
                                    ownership,
                                    confidence,
                                    textured,
                                    owner_shortfall,
                                    owner_disagreement,
                                    unresolved_pixel_count,
                                    rendered.sampling_origin,
                                ));
                                Ok(rendered.image)
                            })
                        }
                    };
                    match tile_result {
                        Ok(image) => Ok(image),
                        // 需求 10.11: an oversized canvas is a rejection, not a
                        // failure a fallback renderer may retry.
                        Err(error)
                            if crate::panorama_utils::stack_pipeline::compositor::is_canvas_rejection(
                                &error,
                            ) =>
                        {
                            Err(error)
                        }
                        Err(error) => {
                            let message = format!(
                                "Virtual-tile panorama failed ({error}); falling back to the existing focus renderer."
                            );
                            println!("  - {message}");
                            let _ = app_handle.emit(progress_event, &message);
                            if let Some(recorder) = stack_report.as_ref() {
                                recorder.set_selected_path(
                                    stack_report::SelectedPath::LegacySingleLayerMosaic,
                                );
                            }
                            stitching::focus_stack_stitcher(
                                &render_images_info,
                                render_homographies,
                                projection,
                                focus_layer_warp.as_ref(),
                                focus_capture_group_ids.as_ref(),
                                compositor_sequence_gap_aware,
                                app_handle.clone(),
                                progress_event,
                                &mut load_render_image,
                            )
                        }
                    }
                } else {
                    let message = format!(
                        "Virtual-tile geometry unavailable ({}); falling back to the existing focus renderer.",
                        geometries.unwrap_err()
                    );
                    println!("  - {message}");
                    let _ = app_handle.emit(progress_event, &message);
                    if let Some(recorder) = stack_report.as_ref() {
                        recorder
                            .set_selected_path(stack_report::SelectedPath::LegacySingleLayerMosaic);
                    }
                    stitching::focus_stack_stitcher(
                        &render_images_info,
                        render_homographies,
                        projection,
                        focus_layer_warp.as_ref(),
                        focus_capture_group_ids.as_ref(),
                        compositor_sequence_gap_aware,
                        app_handle.clone(),
                        progress_event,
                        &mut load_render_image,
                    )
                }
            }
        }
    }?;
    if let Err(error) = ensure_focus_memory_available(rss_sampler.as_ref()) {
        source_render_cache.lock().unwrap().clear();
        return Err(error);
    }
    // Cache-owned images are released before QG; its native source mappings
    // remain in the existing station evidence and retain their own references.
    native_fusion_cache.clear();
    if let Some(recorder) = stack_report.as_ref() {
        let fusion_stats = native_fusion_cache.stats();
        recorder
            .record_max_resident_virtual_tiles(fusion_stats.peak_memory_entries.saturating_add(1));
        recorder.update(|stack| stack.performance.native_fusion_cache = fusion_stats);
        let cache_stats = source_render_cache.lock().unwrap().stats();
        recorder.update(|stack| {
            stack.performance.source_render_cache = stack_report::SourceRenderCacheReport {
                backing: cache_stats.backing,
                max_bytes: cache_stats.max_bytes,
                hits: cache_stats.hits,
                misses: cache_stats.misses,
                render_hits: cache_stats.render_hits,
                render_misses: cache_stats.render_misses,
                quality_gate_hits: cache_stats.quality_gate_hits,
                quality_gate_misses: cache_stats.quality_gate_misses,
                evictions: cache_stats.evictions,
                oversized_bypasses: cache_stats.oversized_bypasses,
                resident_bytes: cache_stats.resident_bytes,
                resident_entries: cache_stats.resident_entries,
                peak_bytes: cache_stats.peak_bytes,
            };
        });
    }
    #[cfg_attr(not(test), allow(unused_mut))]
    if let Some((
        coverage,
        mut ownership,
        mut confidence,
        mut textured,
        mut owner_shortfall,
        mut owner_disagreement,
        unresolved_pixel_count,
        world_origin,
    )) = quality_planes.take()
    {
        diagnostics_world_origin = Some(world_origin);
        let sources = quality_sources.take().unwrap_or_default();
        let mut quality_roi_cache = quality_gate_runner::QualityRoiCache::new(
            quality_gate_runner::QUALITY_ROI_CACHE_MAX_BYTES,
        );
        let source_render_cache_for_quality = Arc::clone(&source_render_cache);
        let mut quality_loader = |source: &quality_gate_runner::QualitySource| {
            if degradation::run_generation_changed_for(run_generation) {
                source_render_cache_for_quality.lock().unwrap().clear();
                return Err("image-stack run cancelled by a newer request".to_string());
            }
            if let Err(error) = ensure_focus_memory_available(rss_sampler.as_ref()) {
                source_render_cache_for_quality.lock().unwrap().clear();
                return Err(error);
            }
            let processing_key_fingerprint = processing_fingerprint(
                raw_exposure_reference,
                shared_raw_display_gain,
                test_stack_raw_fixed_gain_string.as_deref(),
                test_skip_stack_raw_exposure_normalization(),
            );
            let cache_key = SourceRenderCacheKey {
                path: source.path.clone(),
                sha256: source_preflight
                    .as_ref()
                    .and_then(|preflight| preflight.record(&source.path))
                    .map(|record| record.sha256)
                    .unwrap_or_default(),
                dimensions: source.dimensions,
                processing_fingerprint: processing_key_fingerprint,
            };
            if let Some(cached) = source_render_cache_for_quality
                .lock()
                .unwrap()
                .get(&cache_key, SourceRenderCacheStage::QualityGate)
            {
                return quality_gate_runner::prefilter_source_reference((*cached).clone(), source);
            }
            load_prepared_stack_source_with_preflight(
                &source.path,
                &settings,
                raw_exposure_reference,
                source_preflight
                    .as_ref()
                    .and_then(|preflight| preflight.record(&source.path)),
            )
            .map(|prepared| {
                let mut rendered = source_to_render_rgb32f(
                    prepared.image,
                    source.dimensions.0,
                    source.dimensions.1,
                );
                if is_raw_file(&source.path) {
                    if let Some(gain) = test_stack_raw_fixed_gain() {
                        rendered
                            .as_mut()
                            .par_iter_mut()
                            .for_each(|channel| *channel = (*channel * gain).clamp(0.0, 1.0));
                    } else if let Some(gain) = shared_raw_display_gain {
                        rendered
                            .as_mut()
                            .par_iter_mut()
                            .for_each(|channel| *channel = (*channel * gain).clamp(0.0, 1.0));
                    } else if !test_skip_stack_raw_exposure_normalization() {
                        normalize_stack_raw_display_exposure(&mut rendered);
                    }
                }
                let rendered = Arc::new(rendered);
                source_render_cache_for_quality
                    .lock()
                    .unwrap()
                    .insert(cache_key, Arc::clone(&rendered));
                quality_gate_runner::prefilter_source_reference((*rendered).clone(), source)
            })
            .and_then(|reference| reference)
        };
        let residual = if legacy_native_evidence.is_some() {
            residual_warp::ResidualWarp::default()
        } else {
            residual_warp::run_model_snapshot()
        };
        let accepted_station_relations = legacy_quality_relations.unwrap_or_else(|| {
            tone::run_topology_snapshot()
                .map(|topology| {
                    topology
                        .accepted
                        .iter()
                        .filter_map(|&(left_id, right_id)| {
                            let left = topology.station_of(left_id)?;
                            let right = topology.station_of(right_id)?;
                            (left != right).then_some((left.min(right), left.max(right)))
                        })
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        #[cfg(test)]
        if std::env::var_os("RAW_EDITOR_FOCUS_FINAL_WORLD_OWNER_ORACLE_DIR").is_some() {
            stitching::run_final_world_owner_oracle(
                &mut panorama,
                &coverage,
                &mut ownership,
                &mut confidence,
                &mut textured,
                &mut owner_shortfall,
                &mut owner_disagreement,
                world_origin,
                &sources,
                &residual,
                &mut quality_loader,
            )
            .unwrap_or_else(|error| panic!("final-world owner oracle failed: {error}"));
        }
        let mut report = {
            let quality_input = quality_gate_runner::QualityGateInput {
                output: &panorama,
                coverage: &coverage,
                ownership: &ownership,
                confidence: &confidence,
                textured: Some(&textured),
                owner_shortfall: Some(&owner_shortfall),
                owner_disagreement: Some(&owner_disagreement),
                unresolved_pixel_count,
                world_origin,
                sources: &sources,
                accepted_station_relations: &accepted_station_relations,
                residual: &residual,
                acceptance_render_scale: render_scale,
                final_sharpen_amount: stitching::layered_final_sharpen_amount() as f64,
            };
            let report = quality_gate_runner::run_quality_gate_with_cache(
                &quality_input,
                &mut quality_loader,
                &mut quality_roi_cache,
            );
            #[cfg(test)]
            acceptance_tests::capture_failed_native_boundaries(&quality_input, &report);
            report
        };
        #[cfg(test)]
        if std::env::var_os("RAW_EDITOR_FOCUS_BOUNDARY_DEBUG").is_some()
            && report.criteria.iter().any(|criterion| {
                criterion.name == "boundary_stroke_alignment"
                    && criterion.verdict == stack_report::QualityGateVerdict::Fail
            })
        {
            // Persist the raw-owner neighbourhood that the native boundary
            // criterion actually sees.  Station-level seam traces can contain
            // a third virtual tile, while this ledger is the authoritative
            // Source_RAW provenance used by the gate; keeping both views
            // separate is necessary to diagnose a displaced edge.
            let directory = std::env::var_os("RAW_EDITOR_FOCUS_BOUNDARY_DEBUG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/private/tmp/raw-editor-boundary-debug"));
            let _ = std::fs::create_dir_all(&directory);
            // Keep the diagnostic window in the actual cropped output. The
            // former fixed 6400/6700 origin was outside compact outputs and
            // silently produced a zero-sized owner map, exactly where the
            // first failed witness often lands at output (0, 0).
            let boundary_failure = report
                .criteria
                .iter()
                .find(|criterion| criterion.name == "boundary_stroke_alignment")
                .and_then(|criterion| criterion.failed.first());
            let (region_left, region_top, region_width, region_height) = test_boundary_debug_region(
                panorama.width(),
                panorama.height(),
                world_origin,
                boundary_failure.map(|failure| (failure.world.x, failure.world.y)),
            );
            let clipped_left = region_left.min(panorama.width());
            let clipped_top = region_top.min(panorama.height());
            let clipped_right = region_left
                .saturating_add(region_width)
                .min(panorama.width());
            let clipped_bottom = region_top
                .saturating_add(region_height)
                .min(panorama.height());
            let mut owners = Vec::with_capacity(
                clipped_right
                    .saturating_sub(clipped_left)
                    .saturating_mul(clipped_bottom.saturating_sub(clipped_top))
                    as usize,
            );
            for y in clipped_top..clipped_bottom {
                for x in clipped_left..clipped_right {
                    owners.push(ownership[y as usize * panorama.width() as usize + x as usize]);
                }
            }
            let owner_sources = sources
                .iter()
                .map(|source| {
                    serde_json::json!({
                        "owner": source.owner,
                        "station": source.geometry.station_id,
                        "path": source.path,
                    })
                })
                .collect::<Vec<_>>();
            let _ = std::fs::write(
                directory.join("raw-owner-map.json"),
                serde_json::to_vec_pretty(&serde_json::json!({
                    "canvas": { "width": panorama.width(), "height": panorama.height() },
                    "region": { "left": clipped_left, "top": clipped_top, "width": clipped_right.saturating_sub(clipped_left), "height": clipped_bottom.saturating_sub(clipped_top) },
                    "owners": owners,
                    "owner_sources": owner_sources,
                    "world_origin": [world_origin.0, world_origin.1],
                    "anchor_world": boundary_failure.map(|failure| [failure.world.x, failure.world.y]),
                    "anchor_output": boundary_failure.map(|failure| [
                        (failure.world.x - world_origin.0).round(),
                        (failure.world.y - world_origin.1).round(),
                    ]),
                }))
                .unwrap_or_default(),
            );
            if let Some(failure) = boundary_failure {
                let center_x = (failure.world.x - world_origin.0).round() as i32;
                let center_y = (failure.world.y - world_origin.1).round() as i32;
                let mut neighbourhood = Vec::new();
                for y in center_y - 12..=center_y + 12 {
                    for x in center_x - 12..=center_x + 12 {
                        if x < 0
                            || y < 0
                            || x >= panorama.width() as i32
                            || y >= panorama.height() as i32
                        {
                            continue;
                        }
                        let index = y as usize * panorama.width() as usize + x as usize;
                        let pixel = panorama.get_pixel(x as u32, y as u32);
                        let luma = 0.2126 * f64::from(pixel[0])
                            + 0.7152 * f64::from(pixel[1])
                            + 0.0722 * f64::from(pixel[2]);
                        neighbourhood.push(serde_json::json!({
                            "x": x,
                            "y": y,
                            "owner": ownership[index],
                            "covered": coverage.as_raw().get(index).copied().unwrap_or(0),
                            "luma": luma,
                        }));
                    }
                }
                let _ = std::fs::write(
                    directory.join("failure-neighbourhood.json"),
                    serde_json::to_vec_pretty(&serde_json::json!({
                        "world": { "x": failure.world.x, "y": failure.world.y },
                        "output": { "x": center_x, "y": center_y },
                        "owner_path": failure.owner_path,
                        "pixels": neighbourhood,
                    }))
                    .unwrap_or_default(),
                );
            }
        }
        if std::env::var_os("RAW_EDITOR_FOCUS_BOUNDARY_REPAIR").is_some()
            && report.criteria.iter().any(|criterion| {
                criterion.name == "boundary_stroke_alignment"
                    && criterion.verdict == stack_report::QualityGateVerdict::Fail
            })
        {
            let repaired = quality_gate_runner::repair_failed_boundary_samples(
                &mut panorama,
                &coverage,
                &mut ownership,
                world_origin,
                &sources,
                &residual,
                &report,
                &mut quality_loader,
            )
            .unwrap_or_else(|error| panic!("boundary source resample repair failed: {error}"));
            if repaired != 0 {
                let quality_input = quality_gate_runner::QualityGateInput {
                    output: &panorama,
                    coverage: &coverage,
                    ownership: &ownership,
                    confidence: &confidence,
                    textured: Some(&textured),
                    owner_shortfall: Some(&owner_shortfall),
                    owner_disagreement: Some(&owner_disagreement),
                    unresolved_pixel_count,
                    world_origin,
                    sources: &sources,
                    accepted_station_relations: &accepted_station_relations,
                    residual: &residual,
                    acceptance_render_scale: render_scale,
                    final_sharpen_amount: stitching::layered_final_sharpen_amount() as f64,
                };
                report = quality_gate_runner::run_quality_gate_with_cache(
                    &quality_input,
                    &mut quality_loader,
                    &mut quality_roi_cache,
                );
            }
        }
        if let Some(recorder) = stack_report.as_ref() {
            let cache_stats = quality_roi_cache.stats();
            let source_cache_stats = source_render_cache.lock().unwrap().stats();
            recorder.update(|stack| {
                stack.performance.quality_roi_cache = stack_report::QualityRoiCacheReport {
                    hits: cache_stats.hits,
                    misses: cache_stats.misses,
                    evictions: cache_stats.evictions,
                    resident_bytes: cache_stats.resident_bytes,
                    resident_entries: cache_stats.resident_entries,
                    peak_bytes: cache_stats.peak_bytes,
                };
                stack.performance.source_render_cache = stack_report::SourceRenderCacheReport {
                    backing: source_cache_stats.backing,
                    max_bytes: source_cache_stats.max_bytes,
                    hits: source_cache_stats.hits,
                    misses: source_cache_stats.misses,
                    render_hits: source_cache_stats.render_hits,
                    render_misses: source_cache_stats.render_misses,
                    quality_gate_hits: source_cache_stats.quality_gate_hits,
                    quality_gate_misses: source_cache_stats.quality_gate_misses,
                    evictions: source_cache_stats.evictions,
                    oversized_bypasses: source_cache_stats.oversized_bypasses,
                    resident_bytes: source_cache_stats.resident_bytes,
                    resident_entries: source_cache_stats.resident_entries,
                    peak_bytes: source_cache_stats.peak_bytes,
                };
            });
        }
        quality_gate_runner::record_gate_outcome(&report);
        let effective_pixel_counts = report
            .criteria
            .iter()
            .find(|criterion| criterion.name == "effective_pixel_count")
            .and_then(|criterion| {
                // Preserve CompositionReport's historical alpha/rectangle
                // counters. The physical-domain intersection and denominator
                // belong to the Quality_Gate criterion and its explicit audit.
                if let Some(domain) = criterion.effective_source_domain.as_ref() {
                    return Some((
                        domain.all_output_nontransparent,
                        domain.legacy_rectangular_union,
                    ));
                }
                Some((
                    criterion.effective_output_pixels?,
                    criterion.effective_projected_pixels?,
                ))
            });
        if let Some(recorder) = stack_report.as_ref() {
            recorder.update(|stack| {
                stack.quality_gate = report;
                stack.quality_gate.legacy_native_evidence = legacy_native_evidence;
                stack.quality_gate.confidence_scores = confidence_scores.clone();
                stack.quality_gate.owner_reverse_lookup_failures =
                    owner_reverse_lookup_failures.clone();
                if let Some((opaque_pixels, union_projected_pixels)) = effective_pixel_counts {
                    stack.composition.opaque_pixels = opaque_pixels;
                    stack.composition.union_projected_pixels = union_projected_pixels;
                }
            });
        }
    } else if let Some(recorder) = stack_report.as_ref() {
        // Recorded as rejected, this refused every result of the streaming
        // source-scan compositor in the image-stack dialog (祁序, 枫鹰雉鸡,
        // 兰亭) while the acceptance harness, which writes its output whatever
        // the outcome, showed them finished.
        degradation::record_run_degradation(
            degradation::QUALITY_GATE_NOT_APPLICABLE,
            serde_json::json!({
                "verdict": "insufficient_evidence",
                "reason": "quality_planes_unavailable",
            }),
        );
        recorder.update(|stack| {
            stack.quality_gate.verdict = stack_report::QualityGateVerdict::InsufficientEvidence;
        });
    }
    if diagnostics_recorder.is_enabled() {
        let (width, height) = panorama.dimensions();
        let (origin_x, origin_y) = diagnostics_world_origin.unwrap_or((0.0, 0.0));
        diagnostics_recorder.record_crop(
            origin_x.round() as i64,
            origin_y.round() as i64,
            width,
            height,
        );
        if let Err(error) = diagnostics_recorder.finish() {
            eprintln!("{error}");
        }
    }
    if rss_sampler.as_mut().is_some_and(|guard| {
        guard
            .finish()
            .is_some_and(|sample| sample.threshold_exceeded)
    }) {
        source_render_cache.lock().unwrap().clear();
        return Err("memory threshold exceeded during focus-stack run".to_string());
    }
    // The source-stage canvas places every station at its source-stage pose.
    // Once the Virtual_Tile stage replaced those poses the composed canvas is
    // the full-resolution one (langyuan-10: a repaired station moved 3,606px
    // and the composed canvas, 8788x10949, outgrew it; wenyuan-10: the
    // authoritative solve alone, without a repair, composed 8816 columns).
    let (full_canvas_width, full_canvas_height) = if station_poses_replaced {
        let (width, height) = panorama.dimensions();
        (
            (f64::from(width) / render_scale).ceil() as u32,
            (f64::from(height) / render_scale).ceil() as u32,
        )
    } else {
        (full_canvas_width, full_canvas_height)
    };

    println!("Stitching completed in {:.2?}\n", start_time.elapsed());
    if let Some(recorder) = stack_report.as_ref() {
        recorder.record_render_seconds(start_time.elapsed().as_secs_f64());
    }

    let _ = app_handle.emit(progress_event, "Finalizing image result...");

    // Only a mask of the delivered size can become the result alpha.
    let coverage = output_coverage.filter(|mask| mask.dimensions() == panorama.dimensions());
    if legacy_coverage_observation.is_some() && coverage.is_none() {
        return Err("The legacy source coverage does not match the delivered canvas.".into());
    }

    if let Some(recorder) = stack_report.as_ref() {
        let (width, height) = panorama.dimensions();
        recorder.update(|report| {
            report.composition.canvas.width = u64::from(width);
            report.composition.canvas.height = u64::from(height);
            if report.selected_path == stack_report::SelectedPath::LegacySingleLayerMosaic {
                if let Some(observation) = legacy_coverage_observation.as_ref() {
                    report.composition.source_coverage_status =
                        Some("measured_source_union_legacy_mosaic".to_string());
                    report.composition.source_covered_pixels =
                        Some(observation.source_covered_pixels);
                    report.composition.source_owned_pixels = observation.source_owned_pixels;
                    report.composition.source_output_pixels = Some(observation.output_pixels);
                    report.composition.publication_crop =
                        observation.publication_crop.map(|(x, y, width, height)| {
                            stack_report::LegacyPublicationCropReport {
                                x,
                                y,
                                width,
                                height,
                                covered_pixels_excluded: observation.source_covered_pixels
                                    - u64::from(width) * u64::from(height),
                            }
                        });
                } else {
                    report.composition.source_coverage_status =
                        Some("unmeasured_legacy_rgb_mosaic".to_string());
                }
            }
            report.degradation.result = stack_report::StackRunResult::Success;
        });
        // Flush eagerly so the report exists before the result travels back to
        // the caller; the drop guard then becomes a no-op.
        let stack_report_path = recorder.write_once();

        return Ok(StitchOutcome {
            image: DynamicImage::ImageRgb32F(panorama),
            coverage,
            full_canvas_width,
            full_canvas_height,
            render_scale,
            ordered_paths,
            stack_report_path,
        });
    }

    Ok(StitchOutcome {
        image: DynamicImage::ImageRgb32F(panorama),
        coverage,
        full_canvas_width,
        full_canvas_height,
        render_scale,
        ordered_paths,
        stack_report_path: None,
    })
}

#[cfg(test)]
mod unresolved_owner_diagnostics_tests {
    use super::write_unresolved_owner_diagnostics;
    use std::collections::BTreeMap;

    #[test]
    fn writes_one_json_file_per_station_with_coordinate_contract() {
        let directory = std::env::temp_dir().join(format!(
            "raw-editor-owner-unresolved-contract-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        let mut records = BTreeMap::new();
        records.insert(
            7,
            vec![serde_json::json!({
                "station": 7,
                "output": {"x": 12, "y": 13},
                "local": {"x": 1.25, "y": 2.75},
                "rounded": {"x": 1.0, "y": 3.0},
                "compositor_owner": 8,
            })],
        );

        write_unresolved_owner_diagnostics(&directory, &records).expect("write diagnostics");
        let bytes = std::fs::read(directory.join("station-007.json")).expect("read diagnostics");
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert_eq!(value["schema"], 1);
        assert_eq!(value["station"], 7);
        assert_eq!(value["record_count"], 1);
        assert_eq!(value["records"][0]["output"]["x"], 12);
        assert_eq!(value["records"][0]["compositor_owner"], 8);

        std::fs::remove_dir_all(directory).expect("remove diagnostics");
    }
}

#[cfg(test)]
mod boundary_debug_region_tests {
    use super::test_boundary_debug_region;

    #[test]
    fn anchors_at_top_left_without_empty_region() {
        assert_eq!(
            test_boundary_debug_region(3205, 2194, (-741.0, -5.0), Some((-741.0, -5.0))),
            (0, 0, 500, 500)
        );
    }

    #[test]
    fn clamps_bottom_right_witness_inside_canvas() {
        assert_eq!(
            test_boundary_debug_region(3205, 2194, (0.0, 0.0), Some((3204.0, 2193.0))),
            (2705, 1694, 500, 500)
        );
    }

    #[test]
    fn handles_empty_canvas() {
        assert_eq!(
            test_boundary_debug_region(0, 0, (0.0, 0.0), Some((0.0, 0.0))),
            (0, 0, 0, 0)
        );
    }
}
