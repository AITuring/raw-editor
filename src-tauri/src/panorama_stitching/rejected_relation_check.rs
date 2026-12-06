//! Requirement 6.12 (2B.17 option B, 2026-12-03): after the station solve,
//! check every rejected but reliable Virtual_Tile relation against the final
//! poses. The check only reports; it never changes a pose, owner or pixel.

use super::{
    ImageInfo, MatchInfo, STATION_RELATION_MAX_MEDIAN_ERROR_PX, STATION_RELATION_MIN_INLIERS,
    STATION_RELATION_MIN_SPATIAL_SUPPORT, VirtualTileSolverCoverages,
    station_relation_rejection_reasons, virtual_tile_relation_measurements,
};
use crate::panorama_utils::stack_pipeline::degradation;
use crate::panorama_utils::stack_pipeline::report as stack_report;
use crate::panorama_utils::stack_pipeline::residual_warp::ResidualWarp;
use nalgebra::{Matrix3, Point2, Point3};
use std::collections::HashMap;

/// Largest median landing distance a rejected relation may show under the
/// final poses, in world-native pixels; the requirement 7.8 direct-pair limit.
pub(super) const REJECTED_RELATION_MAX_MEDIAN_DISAGREEMENT_PX: f64 = 3.0;

fn world(pose: &Matrix3<f64>, point: Point2<f64>) -> Option<Point2<f64>> {
    let mapped = pose * Point3::new(point.x, point.y, 1.0);
    (mapped.z.is_finite() && mapped.z.abs() > 1e-10)
        .then(|| Point2::new(mapped.x / mapped.z, mapped.y / mapped.z))
}

fn at(sorted: &[f64], q: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * q).round() as usize]
}

/// Median/p95/max landing distance of `points` under the final poses and the
/// residual field, or `None` when fewer than the minimum inliers map.
pub(super) fn landing_distances(
    points: &[(Point2<f64>, Point2<f64>)],
    left_pose: &Matrix3<f64>,
    right_pose: &Matrix3<f64>,
    left_id: usize,
    right_id: usize,
    residual: &ResidualWarp,
) -> Option<(usize, f64, f64, f64)> {
    let mut distances = points
        .iter()
        .filter_map(|&(source, target)| {
            let source = residual.forward_world_for_station(world(left_pose, source)?, left_id);
            let target = residual.forward_world_for_station(world(right_pose, target)?, right_id);
            let distance = (target - source).norm();
            distance.is_finite().then_some(distance)
        })
        .collect::<Vec<_>>();
    if distances.len() < STATION_RELATION_MIN_INLIERS {
        return None;
    }
    distances.sort_by(f64::total_cmp);
    Some((
        distances.len(),
        at(&distances, 0.5),
        at(&distances, 0.95),
        at(&distances, 1.0),
    ))
}

pub(super) fn check_rejected_relations(
    tiles: &[ImageInfo],
    poses: &HashMap<usize, Matrix3<f64>>,
    relations: &HashMap<(usize, usize), MatchInfo>,
    report: &mut stack_report::StationRelationsReport,
    coverages: VirtualTileSolverCoverages<'_>,
    residual: &ResidualWarp,
) {
    let mut keys = relations.keys().copied().collect::<Vec<_>>();
    keys.sort_unstable();
    let mut records = Vec::new();
    for (left, right) in keys {
        let accepted = report.accepted.iter().any(|record| {
            (record.left, record.right) == (left, right)
                || (record.left, record.right) == (right, left)
        });
        if accepted {
            continue;
        }
        let relation = &relations[&(left, right)];
        let Some(measurements) =
            virtual_tile_relation_measurements(left, right, relation, tiles, coverages)
        else {
            continue;
        };
        // Only relations whose own correspondences are reliable can testify
        // against the poses; a weak relation's disagreement is expected.
        if measurements.inliers < STATION_RELATION_MIN_INLIERS
            || !measurements.median_error_px.is_finite()
            || measurements.median_error_px > STATION_RELATION_MAX_MEDIAN_ERROR_PX
            || !measurements.spatial_support.is_finite()
            || measurements.spatial_support < STATION_RELATION_MIN_SPATIAL_SUPPORT
        {
            continue;
        }
        let reasons = station_relation_rejection_reasons(&measurements);
        if reasons.is_empty() {
            continue;
        }
        let (Some(left_tile), Some(right_tile)) = (tiles.get(left), tiles.get(right)) else {
            continue;
        };
        let (Some(left_pose), Some(right_pose)) =
            (poses.get(&left_tile.id), poses.get(&right_tile.id))
        else {
            continue;
        };
        let Some((count, median, p95, max)) = landing_distances(
            &relation.points,
            left_pose,
            right_pose,
            left_tile.id,
            right_tile.id,
            residual,
        ) else {
            continue;
        };
        if median <= REJECTED_RELATION_MAX_MEDIAN_DISAGREEMENT_PX {
            continue;
        }
        let rejection_reasons = reasons.iter().map(|r| (*r).to_string()).collect::<Vec<_>>();
        degradation::record_run_degradation(
            degradation::STATION_RELATION_REJECTED_POSE_DISAGREEMENT,
            serde_json::json!({
                "left": left,
                "right": right,
                "rejection_reasons": rejection_reasons,
                "correspondences": count,
                "median_px": median,
                "p95_px": p95,
                "max_px": max,
            }),
        );
        records.push(stack_report::RejectedPoseDisagreementRecord {
            left,
            right,
            rejection_reasons,
            correspondences: count,
            median_px: median,
            p95_px: p95,
            max_px: max,
        });
    }
    report.rejected_pose_disagreements = records;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(shift: f64) -> Vec<(Point2<f64>, Point2<f64>)> {
        (0..40)
            .map(|i| {
                let p = Point2::new(10.0 * i as f64, 5.0 * i as f64);
                (p, Point2::new(p.x - shift, p.y))
            })
            .collect()
    }

    #[test]
    fn landing_distance_measures_the_pose_disagreement() {
        let identity = Matrix3::identity();
        // Right content sits 7 px left in its station; identical poses land it
        // 7 px apart from the left content.
        let (count, median, p95, max) = landing_distances(
            &pairs(7.0),
            &identity,
            &identity,
            0,
            1,
            &ResidualWarp::new(),
        )
        .unwrap();
        assert_eq!(count, 40);
        assert!(
            (median - 7.0).abs() < 1e-9 && (p95 - 7.0).abs() < 1e-9 && (max - 7.0).abs() < 1e-9
        );
        // A right pose that shifts its station 7 px back agrees exactly.
        let right = Matrix3::new(1.0, 0.0, 7.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
        let (_, median, _, _) =
            landing_distances(&pairs(7.0), &identity, &right, 0, 1, &ResidualWarp::new()).unwrap();
        assert!(median.abs() < 1e-9);
        const { assert!(REJECTED_RELATION_MAX_MEDIAN_DISAGREEMENT_PX == 3.0) };
    }

    #[test]
    fn too_few_mapped_correspondences_are_not_evidence() {
        let few = pairs(7.0)
            .into_iter()
            .take(STATION_RELATION_MIN_INLIERS - 1)
            .collect::<Vec<_>>();
        assert!(
            landing_distances(
                &few,
                &Matrix3::identity(),
                &Matrix3::identity(),
                0,
                1,
                &ResidualWarp::new()
            )
            .is_none()
        );
    }
}
