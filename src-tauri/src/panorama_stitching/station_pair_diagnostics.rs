//! 2B.17, test-only: per station pair, why the relation was accepted or
//! rejected and how far apart its native correspondences land after the final
//! station poses, with and without the run residual field. Opt-in through
//! `RAW_EDITOR_TEST_STATION_PAIR_DIAGNOSTICS_DIR`; production never reads it.

use super::station_relation_gate::bounded_native_scale_is_accepted;
use super::{
    ImageInfo, MatchInfo, VirtualTileSolverCoverages, station_relation_rejection_reasons,
    virtual_tile_relation_measurements,
};
use crate::panorama_utils::stack_pipeline::report as stack_report;
use crate::panorama_utils::stack_pipeline::residual_warp::ResidualWarp;
use nalgebra::{Matrix3, Point2, Point3};
use std::collections::HashMap;
use std::path::Path;

fn world(pose: &Matrix3<f64>, point: Point2<f64>) -> Option<Point2<f64>> {
    let mapped = pose * Point3::new(point.x, point.y, 1.0);
    (mapped.z.is_finite() && mapped.z.abs() > 1e-10)
        .then(|| Point2::new(mapped.x / mapped.z, mapped.y / mapped.z))
}

fn quantile(values: &mut [f64], q: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(values[((values.len() - 1) as f64 * q).round() as usize])
}

/// Each bounded native-scale condition on its own, so a rejection names the
/// condition that failed instead of a single boolean.
fn scale_evidence_checks(e: &stack_report::StationScaleEvidenceRecord) -> serde_json::Value {
    let within = |value: Option<f64>, low: f64, high: f64| {
        value.is_some_and(|v| v.is_finite() && (low..=high).contains(&v))
    };
    serde_json::json!({
        "contract_version_1": e.contract_version == 1,
        "fit_count_ge_24": e.fit_count >= 24,
        "holdout_count_ge_24": e.holdout_count >= 24,
        "holdout_median_error_le_3": within(e.holdout_median_error_px, 0.0, 3.0),
        "holdout_spatial_support_ge_0_2": within(e.holdout_spatial_support, 0.20, 1.0),
        "region_counts_ge_6": e.region_counts.iter().all(|&n| n >= 6),
        "region_median_error_le_3": e.region_median_error_px.iter().all(|&v| within(v, 0.0, 3.0)),
        "grid_probe_count_81": e.grid_probe_count == 81,
        "positive_jacobians": e.positive_jacobians,
        "minimum_scale_0_8_to_1_25": within(e.minimum_scale, 0.8, 1.25),
        "maximum_scale_0_8_to_1_25": within(e.maximum_scale, 0.8, 1.25),
        "scale_variation_le_1_10": within(e.scale_variation, 1.0, 1.10),
        "maximum_anisotropy_le_1_10": within(e.maximum_anisotropy, 1.0, 1.10),
        "refit_scale_difference_le_0_01": within(e.maximum_refit_scale_difference, 0.0, 0.01),
    })
}

pub(super) fn write_station_pair_diagnostics(
    tiles: &[ImageInfo],
    poses: &HashMap<usize, Matrix3<f64>>,
    relations: &HashMap<(usize, usize), MatchInfo>,
    report: &stack_report::StationRelationsReport,
    coverages: VirtualTileSolverCoverages<'_>,
    residual: &ResidualWarp,
    directory: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let mut keys = relations.keys().copied().collect::<Vec<_>>();
    keys.sort_unstable();
    let mut summary = Vec::with_capacity(keys.len());
    for (left, right) in keys {
        let relation = &relations[&(left, right)];
        let accepted = report
            .accepted
            .iter()
            .any(|r| (r.left, r.right) == (left, right) || (r.right, r.left) == (left, right));
        let measurements =
            virtual_tile_relation_measurements(left, right, relation, tiles, coverages);
        let (Some(left_tile), Some(right_tile)) = (tiles.get(left), tiles.get(right)) else {
            continue;
        };
        let (Some(left_pose), Some(right_pose)) =
            (poses.get(&left_tile.id), poses.get(&right_tile.id))
        else {
            continue;
        };
        let mut raw = Vec::new();
        let mut rendered = Vec::new();
        let mut points = Vec::new();
        for &(source, target) in &relation.points {
            let (Some(source_world), Some(target_world)) =
                (world(left_pose, source), world(right_pose, target))
            else {
                continue;
            };
            // Content at station point p is drawn where the residual inverse
            // returns the pose image of p, i.e. at forward(pose * p).
            let source_drawn = residual.forward_world_for_station(source_world, left_tile.id);
            let target_drawn = residual.forward_world_for_station(target_world, right_tile.id);
            let raw_offset = target_world - source_world;
            let drawn_offset = target_drawn - source_drawn;
            raw.push(raw_offset.norm());
            rendered.push(drawn_offset.norm());
            points.push(serde_json::json!({
                "world": [target_world.x, target_world.y],
                "raw_offset": [raw_offset.x, raw_offset.y],
                "rendered_offset": [drawn_offset.x, drawn_offset.y],
            }));
        }
        let stats = |values: &mut Vec<f64>| {
            serde_json::json!({
                "count": values.len(),
                "median": quantile(values, 0.5),
                "p95": quantile(values, 0.95),
                "max": quantile(values, 1.0),
            })
        };
        let record = serde_json::json!({
            "left": left,
            "right": right,
            "accepted": accepted,
            "rejection_reasons": measurements.as_ref().map(station_relation_rejection_reasons),
            "scale_ratio": measurements.as_ref().map(|m| m.scale_ratio),
            "inliers": measurements.as_ref().map(|m| m.inliers),
            "median_error_px": measurements.as_ref().map(|m| m.median_error_px),
            "scale_evidence": measurements.as_ref().and_then(|m| m.scale_evidence),
            "scale_evidence_accepted": measurements
                .as_ref()
                .and_then(|m| m.scale_evidence.as_ref())
                .map(bounded_native_scale_is_accepted),
            "scale_evidence_checks": measurements
                .as_ref()
                .and_then(|m| m.scale_evidence.as_ref())
                .map(scale_evidence_checks),
            "raw_offset_px": stats(&mut raw),
            "rendered_offset_px": stats(&mut rendered),
        });
        std::fs::write(
            directory.join(format!("pair-{left:03}-{right:03}.json")),
            serde_json::to_vec(&serde_json::json!({"summary": record, "points": points}))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        summary.push(record);
    }
    std::fs::write(
        directory.join("summary.json"),
        serde_json::to_vec_pretty(&summary).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}
