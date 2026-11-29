import type { SeamDamageFlag } from './nativeSeamTexture';
import type { TextureStatus } from './seamTexture';

export const SEAM_BENCHMARK_SCHEMA_VERSION = 'br5-seam-dataset/v1' as const;

export type DatasetOrigin = 'real_annotated_artwork' | 'synthetic_smoke';
export type DatasetSplit = 'dev' | 'holdout';
export type SeamOrientation = 'vertical' | 'horizontal' | 'diagonal';

export const NEGATIVE_ANNOTATION_KINDS = [
  'negative_ink_stroke',
  'negative_mounting_border',
  'negative_shadow_or_lighting',
  'negative_glare_or_reflection',
  'negative_normal_material_texture',
] as const;

export type NegativeAnnotationKind = (typeof NEGATIVE_ANNOTATION_KINDS)[number];

export const REQUIRED_HOLDOUT_NEGATIVE_KINDS: readonly NegativeAnnotationKind[] = [
  'negative_ink_stroke',
  'negative_mounting_border',
  'negative_shadow_or_lighting',
  'negative_normal_material_texture',
];

export const REQUIRED_DAMAGE_FLAGS: readonly SeamDamageFlag[] = ['narrow_crack', 'misalignment', 'ghosting_or_blur'];

export type AnnotationKind = 'true_exposure_seam' | 'true_seam_with_damage' | NegativeAnnotationKind;

export interface SeamPolylineAnnotation {
  id: string;
  kind: AnnotationKind;
  orientation: SeamOrientation;
  /** Polyline vertices in original native source pixels: [x, y][]. */
  centerline: [number, number][];
  /** Allowed perpendicular distance from centerline in native source pixels (typically 4). */
  tolerancePx: number;
  /** Required non-empty for 'true_seam_with_damage'; must be omitted for 'true_exposure_seam'. */
  expectedDamageFlags?: SeamDamageFlag[];
  notes?: string;
}

export interface AnnotatedArtworkEntry {
  imageId: string;
  /** Artwork/scroll identity used to enforce zero dev/holdout leakage across crops or scans. */
  artworkId: string;
  split: DatasetSplit;
  sourcePath: string;
  /** Lowercase 64-hex SHA-256 of the source file; prevents renamed duplicates leaking across splits. */
  sourceSha256: string;
  width: number;
  height: number;
  /** True ONLY when evaluated on original disk-resolution pixels, never a 2400px downsampled proxy. */
  isNativeResolution: boolean;
  annotator: string;
  annotatedAt: string;
  annotations: SeamPolylineAnnotation[];
}

export interface SeamBenchmarkManifest {
  schemaVersion: typeof SEAM_BENCHMARK_SCHEMA_VERSION;
  datasetOrigin: DatasetOrigin;
  description: string;
  createdAt: string;
  /** Optional explicit record of artworkIds previously used for parameter tuning (must never enter holdout). */
  tuningArtworkIds?: string[];
  entries: AnnotatedArtworkEntry[];
}

export interface PredictedSeamPath {
  id: string | number;
  /** Predicted native-pixel path coordinates: [x, y][]. */
  points: [number, number][];
  /** Unit or non-zero seam normal vector [nx, ny]. */
  normal: [number, number];
  sequenceStatus: 'stable' | 'weak' | 'insufficient';
  textureStatus: TextureStatus;
  damageFlags?: SeamDamageFlag[];
}

export interface ManifestValidationStats {
  totalEntries: number;
  devEntries: number;
  holdoutEntries: number;
  devArtworks: number;
  holdoutArtworks: number;
  nonNativeHoldoutEntries: number;
  holdoutTrueExposureSeams: number;
  holdoutDamagedSeams: number;
  holdoutNegativeCounts: Record<NegativeAnnotationKind, number>;
  holdoutDamageFlagCounts: Record<SeamDamageFlag, number>;
}

export interface ManifestValidationResult {
  valid: boolean;
  errors: string[];
  warnings: string[];
  stats: ManifestValidationStats;
}

export interface PathMatchMetrics {
  matched: boolean;
  withinToleranceCount: number;
  sampleCount: number;
  withinToleranceRatio: number;
  medianErrorPx: number;
  maxErrorPx: number;
  normalAlignment: number;
}

export interface PositionMetrics {
  trueSeamCount: number;
  locatedCount: number;
  missedCount: number;
  positionRecall: number | null;
  unmatchedOrNegativeStableCount: number;
  medianErrorPx: number | null;
  p95ErrorPx: number | null;
  maxErrorPx: number | null;
}

export interface TextureMetrics {
  trueExposureSeam: {
    supported: number;
    inconsistent: number;
    insufficient: number;
    notLocated: number;
  };
  damagedSeam: {
    caughtAsInconsistent: number;
    leakedAsSupported: number;
    insufficient: number;
    notLocated: number;
    byExpectedFlag: Record<SeamDamageFlag, { total: number; flagged: number; leakedAsSupported: number }>;
  };
  negativeRegions: {
    supported: number;
    inconsistent: number;
    insufficient: number;
    notTriggered: number;
  };
}

export interface SemanticMetrics {
  trueExposureSeamTP: number;
  trueExposureSeamFN: number;
  semanticRecall: number | null;
  damageFalseAcceptCount: number;
  negativeFalseAcceptByKind: Record<NegativeAnnotationKind, number>;
  totalNegativeFalseAcceptCount: number;
  /** Stable + supported hits outside any annotated polyline (diagnostic warning; unannotated != verified seamless). */
  unannotatedAreaJointHits: number;
}

export interface SplitEvaluationReport {
  split: DatasetSplit;
  entryCount: number;
  uniqueArtworkCount: number;
  position: PositionMetrics;
  texture: TextureMetrics;
  semantic: SemanticMetrics;
}

export interface Br5AcceptanceOptions {
  /** Minimum independent artworks required in holdout before claiming cross-artwork generalization. */
  minHoldoutArtworks?: number;
  /** Minimum ratio of predicted path points within tolerancePx to count a polyline match (default 0.75, i.e. >=6/8). */
  minMatchRatio?: number;
  /** Minimum |dot(predNormal, gtNormal)| required for orientation agreement (default 0.85). */
  minNormalAlignment?: number;
}

export interface Br5AcceptanceVerdict {
  /** True ONLY when real native-resolution independent holdout evidence satisfies every hard prerequisite. */
  eligibleForBr5Review: boolean;
  /** BR.7 auto-repair always stays disabled in BR.5/BR.6 diagnostic evaluation. */
  autoRepairEligible: false;
  blockingReasons: string[];
}

export interface Br5BenchmarkReport {
  schemaVersion: typeof SEAM_BENCHMARK_SCHEMA_VERSION;
  datasetOrigin: DatasetOrigin;
  validation: ManifestValidationResult;
  splits: Record<DatasetSplit, SplitEvaluationReport>;
  acceptance: Br5AcceptanceVerdict;
}

const VALID_ANNOTATION_KINDS = new Set<string>([
  'true_exposure_seam',
  'true_seam_with_damage',
  ...NEGATIVE_ANNOTATION_KINDS,
]);
const VALID_DAMAGE_FLAGS = new Set<string>(REQUIRED_DAMAGE_FLAGS);
const VALID_ORIENTATIONS = new Set<string>(['vertical', 'horizontal', 'diagonal']);
const SHA256_RE = /^[0-9a-f]{64}$/;

function makeEmptyNegativeCounts(): Record<NegativeAnnotationKind, number> {
  return {
    negative_ink_stroke: 0,
    negative_mounting_border: 0,
    negative_shadow_or_lighting: 0,
    negative_glare_or_reflection: 0,
    negative_normal_material_texture: 0,
  };
}

function makeEmptyDamageCounts(): Record<SeamDamageFlag, number> {
  return {
    narrow_crack: 0,
    misalignment: 0,
    ghosting_or_blur: 0,
  };
}

export function isNegativeKind(kind: AnnotationKind): kind is NegativeAnnotationKind {
  return (NEGATIVE_ANNOTATION_KINDS as readonly string[]).includes(kind);
}

export function isTrueSeamKind(kind: AnnotationKind): boolean {
  return kind === 'true_exposure_seam' || kind === 'true_seam_with_damage';
}

export function validateSeamBenchmarkManifest(manifest: SeamBenchmarkManifest): ManifestValidationResult {
  const errors: string[] = [];
  const warnings: string[] = [];
  const holdoutNegativeCounts = makeEmptyNegativeCounts();
  const holdoutDamageFlagCounts = makeEmptyDamageCounts();

  if (manifest.schemaVersion !== SEAM_BENCHMARK_SCHEMA_VERSION) {
    errors.push(`Unsupported schemaVersion: expected '${SEAM_BENCHMARK_SCHEMA_VERSION}'.`);
  }
  if (manifest.datasetOrigin !== 'real_annotated_artwork' && manifest.datasetOrigin !== 'synthetic_smoke') {
    errors.push(`Invalid datasetOrigin: '${String(manifest.datasetOrigin)}'.`);
  }
  if (!Array.isArray(manifest.entries) || manifest.entries.length === 0) {
    errors.push('Manifest must contain at least one entry.');
  }

  const seenImageIds = new Set<string>();
  const devArtworks = new Set<string>();
  const holdoutArtworks = new Set<string>();
  const devHashes = new Set<string>();
  const holdoutHashes = new Set<string>();
  const tuningArtworks = new Set<string>(manifest.tuningArtworkIds ?? []);

  let devEntries = 0;
  let holdoutEntries = 0;
  let nonNativeHoldoutEntries = 0;
  let holdoutTrueExposureSeams = 0;
  let holdoutDamagedSeams = 0;

  for (const entry of manifest.entries ?? []) {
    const prefix = `entry[${entry.imageId || '<missing-id>'}]`;
    if (!entry.imageId?.trim()) {
      errors.push(`${prefix}: imageId must be a non-empty string.`);
    } else if (seenImageIds.has(entry.imageId)) {
      errors.push(`${prefix}: duplicate imageId '${entry.imageId}'.`);
    } else {
      seenImageIds.add(entry.imageId);
    }

    if (!entry.artworkId?.trim()) {
      errors.push(`${prefix}: artworkId must be a non-empty string.`);
    }
    if (entry.split !== 'dev' && entry.split !== 'holdout') {
      errors.push(`${prefix}: split must be 'dev' or 'holdout'.`);
    }
    if (!SHA256_RE.test(entry.sourceSha256 ?? '')) {
      errors.push(`${prefix}: sourceSha256 must be a 64-char lowercase hex SHA-256 digest.`);
    }
    if (!Number.isInteger(entry.width) || entry.width <= 0 || !Number.isInteger(entry.height) || entry.height <= 0) {
      errors.push(`${prefix}: width and height must be positive integers.`);
    }
    if (!entry.annotator?.trim()) {
      errors.push(`${prefix}: annotator must be recorded.`);
    }

    if (entry.split === 'dev') {
      devEntries += 1;
      if (entry.artworkId) devArtworks.add(entry.artworkId);
      if (entry.sourceSha256) devHashes.add(entry.sourceSha256);
    } else if (entry.split === 'holdout') {
      holdoutEntries += 1;
      if (entry.artworkId) holdoutArtworks.add(entry.artworkId);
      if (entry.sourceSha256) holdoutHashes.add(entry.sourceSha256);
      if (!entry.isNativeResolution) {
        nonNativeHoldoutEntries += 1;
        warnings.push(`${prefix}: holdout entry is not native resolution; cannot count toward native BR.5 acceptance.`);
      }
    }

    if (!Array.isArray(entry.annotations)) {
      errors.push(`${prefix}: annotations must be an array.`);
      continue;
    }

    const seenAnnotationIds = new Set<string>();
    for (const ann of entry.annotations) {
      const annPrefix = `${prefix}.annotation[${ann.id || '<missing-id>'}]`;
      if (!ann.id?.trim()) {
        errors.push(`${annPrefix}: id must be non-empty.`);
      } else if (seenAnnotationIds.has(ann.id)) {
        errors.push(`${annPrefix}: duplicate annotation id within image.`);
      } else {
        seenAnnotationIds.add(ann.id);
      }

      if (!VALID_ANNOTATION_KINDS.has(ann.kind)) {
        errors.push(`${annPrefix}: invalid kind '${String(ann.kind)}'.`);
      }
      if (!VALID_ORIENTATIONS.has(ann.orientation)) {
        errors.push(`${annPrefix}: invalid orientation '${String(ann.orientation)}'.`);
      }
      if (!Number.isFinite(ann.tolerancePx) || ann.tolerancePx <= 0 || ann.tolerancePx > 64) {
        errors.push(`${annPrefix}: tolerancePx must be in (0, 64].`);
      }
      if (!Array.isArray(ann.centerline) || ann.centerline.length < 2) {
        errors.push(`${annPrefix}: centerline must have at least 2 native-pixel vertices.`);
      } else {
        for (const [idx, vertex] of ann.centerline.entries()) {
          if (
            !Array.isArray(vertex) ||
            vertex.length !== 2 ||
            !Number.isFinite(vertex[0]) ||
            !Number.isFinite(vertex[1])
          ) {
            errors.push(`${annPrefix}: vertex[${idx}] must be [x, y] finite numbers.`);
          } else if (
            entry.width > 0 &&
            entry.height > 0 &&
            (vertex[0] < 0 || vertex[0] > entry.width || vertex[1] < 0 || vertex[1] > entry.height)
          ) {
            errors.push(
              `${annPrefix}: vertex[${idx}] (${vertex[0]}, ${vertex[1]}) is outside ${entry.width}x${entry.height}.`,
            );
          }
        }
      }

      const flags = ann.expectedDamageFlags ?? [];
      for (const flag of flags) {
        if (!VALID_DAMAGE_FLAGS.has(flag)) {
          errors.push(`${annPrefix}: unknown expectedDamageFlag '${String(flag)}'.`);
        }
      }
      if (ann.kind === 'true_seam_with_damage' && flags.length === 0) {
        errors.push(`${annPrefix}: true_seam_with_damage must specify at least one expectedDamageFlags item.`);
      }
      if (ann.kind === 'true_exposure_seam' && flags.length > 0) {
        errors.push(`${annPrefix}: true_exposure_seam must not carry expectedDamageFlags.`);
      }

      if (entry.split === 'holdout') {
        if (ann.kind === 'true_exposure_seam') holdoutTrueExposureSeams += 1;
        else if (ann.kind === 'true_seam_with_damage') {
          holdoutDamagedSeams += 1;
          for (const flag of flags) {
            if (VALID_DAMAGE_FLAGS.has(flag)) {
              holdoutDamageFlagCounts[flag] += 1;
            }
          }
        } else if (isNegativeKind(ann.kind)) {
          holdoutNegativeCounts[ann.kind] += 1;
        }
      }
    }
  }

  for (const artworkId of holdoutArtworks) {
    if (devArtworks.has(artworkId)) {
      errors.push(`Split leakage: artworkId '${artworkId}' appears in both dev and holdout splits.`);
    }
    if (tuningArtworks.has(artworkId)) {
      errors.push(`Tuning leakage: holdout artworkId '${artworkId}' is listed in tuningArtworkIds.`);
    }
  }
  for (const sha of holdoutHashes) {
    if (devHashes.has(sha)) {
      errors.push(`Source leakage: sourceSha256 '${sha}' appears in both dev and holdout splits.`);
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    warnings,
    stats: {
      totalEntries: manifest.entries?.length ?? 0,
      devEntries,
      holdoutEntries,
      devArtworks: devArtworks.size,
      holdoutArtworks: holdoutArtworks.size,
      nonNativeHoldoutEntries,
      holdoutTrueExposureSeams,
      holdoutDamagedSeams,
      holdoutNegativeCounts,
      holdoutDamageFlagCounts,
    },
  };
}

function pointToSegmentDistancePx(p: [number, number], a: [number, number], b: [number, number]): number {
  const vx = b[0] - a[0];
  const vy = b[1] - a[1];
  const wx = p[0] - a[0];
  const wy = p[1] - a[1];
  const lenSq = vx * vx + vy * vy;
  if (lenSq <= 1e-12) return Math.hypot(wx, wy);
  const t = Math.max(0, Math.min(1, (wx * vx + wy * vy) / lenSq));
  return Math.hypot(p[0] - (a[0] + t * vx), p[1] - (a[1] + t * vy));
}

export function pointToPolylineDistancePx(point: [number, number], polyline: [number, number][]): number {
  let best = Number.POSITIVE_INFINITY;
  for (let i = 0; i + 1 < polyline.length; i += 1) {
    const d = pointToSegmentDistancePx(point, polyline[i], polyline[i + 1]);
    if (d < best) best = d;
  }
  return best;
}

function polylineAverageNormal(polyline: [number, number][]): [number, number] {
  const first = polyline[0];
  const last = polyline[polyline.length - 1];
  const dx = last[0] - first[0];
  const dy = last[1] - first[1];
  const len = Math.hypot(dx, dy);
  if (len <= 1e-9) return [1, 0];
  return [-dy / len, dx / len];
}

function quantile(values: number[], q: number): number | null {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.floor((sorted.length - 1) * q)));
  return sorted[idx];
}

export function matchPredictedSeamToAnnotation(
  predicted: PredictedSeamPath,
  annotation: SeamPolylineAnnotation,
  options: Pick<Br5AcceptanceOptions, 'minMatchRatio' | 'minNormalAlignment'> = {},
): PathMatchMetrics {
  const minMatchRatio = options.minMatchRatio ?? 0.75;
  const minNormalAlignment = options.minNormalAlignment ?? 0.85;
  const sampleCount = predicted.points.length;
  if (sampleCount === 0 || annotation.centerline.length < 2) {
    return {
      matched: false,
      withinToleranceCount: 0,
      sampleCount,
      withinToleranceRatio: 0,
      medianErrorPx: Number.POSITIVE_INFINITY,
      maxErrorPx: Number.POSITIVE_INFINITY,
      normalAlignment: 0,
    };
  }

  const predLen = Math.hypot(predicted.normal[0], predicted.normal[1]);
  const predUnit: [number, number] =
    predLen > 1e-9 ? [predicted.normal[0] / predLen, predicted.normal[1] / predLen] : [0, 0];
  const gtNormal = polylineAverageNormal(annotation.centerline);
  const normalAlignment = Math.abs(predUnit[0] * gtNormal[0] + predUnit[1] * gtNormal[1]);

  const errors = predicted.points.map((pt) => pointToPolylineDistancePx(pt, annotation.centerline));
  const withinToleranceCount = errors.filter((e) => e <= annotation.tolerancePx).length;
  const withinToleranceRatio = withinToleranceCount / sampleCount;
  const medianErrorPx = quantile(errors, 0.5) ?? Number.POSITIVE_INFINITY;
  const maxErrorPx = Math.max(...errors);
  const matched = normalAlignment >= minNormalAlignment && withinToleranceRatio >= minMatchRatio;

  return {
    matched,
    withinToleranceCount,
    sampleCount,
    withinToleranceRatio,
    medianErrorPx,
    maxErrorPx,
    normalAlignment,
  };
}

function isJointExposureSeamAccept(pred: PredictedSeamPath): boolean {
  return (
    pred.sequenceStatus === 'stable' &&
    pred.textureStatus === 'supported' &&
    (pred.damageFlags === undefined || pred.damageFlags.length === 0)
  );
}

export function evaluateSeamBenchmarkSplit(
  split: DatasetSplit,
  entries: AnnotatedArtworkEntry[],
  predictionsByImageId: Readonly<Record<string, PredictedSeamPath[]>>,
  options: Pick<Br5AcceptanceOptions, 'minMatchRatio' | 'minNormalAlignment'> = {},
): SplitEvaluationReport {
  const splitEntries = entries.filter((e) => e.split === split);
  const uniqueArtworks = new Set(splitEntries.map((e) => e.artworkId));

  let trueSeamCount = 0;
  let locatedCount = 0;
  let unmatchedOrNegativeStableCount = 0;
  const locatedErrors: number[] = [];

  const trueExposureTexture = { supported: 0, inconsistent: 0, insufficient: 0, notLocated: 0 };
  const damagedTexture = {
    caughtAsInconsistent: 0,
    leakedAsSupported: 0,
    insufficient: 0,
    notLocated: 0,
    byExpectedFlag: {
      narrow_crack: { total: 0, flagged: 0, leakedAsSupported: 0 },
      misalignment: { total: 0, flagged: 0, leakedAsSupported: 0 },
      ghosting_or_blur: { total: 0, flagged: 0, leakedAsSupported: 0 },
    },
  };
  const negativeTexture = { supported: 0, inconsistent: 0, insufficient: 0, notTriggered: 0 };

  let trueExposureSeamTP = 0;
  let trueExposureSeamFN = 0;
  let damageFalseAcceptCount = 0;
  const negativeFalseAcceptByKind = makeEmptyNegativeCounts();
  let unannotatedAreaJointHits = 0;

  for (const entry of splitEntries) {
    const preds = predictionsByImageId[entry.imageId] ?? [];
    const stablePreds = preds.filter((p) => p.sequenceStatus === 'stable');
    const matchedPredIndices = new Set<number>();

    // 1. Evaluate all annotated true seams (exposure seams & damaged seams).
    for (const ann of entry.annotations) {
      if (!isTrueSeamKind(ann.kind)) continue;
      trueSeamCount += 1;

      const matches: { predIndex: number; pred: PredictedSeamPath; metrics: PathMatchMetrics }[] = [];
      for (const [idx, pred] of stablePreds.entries()) {
        const metrics = matchPredictedSeamToAnnotation(pred, ann, options);
        if (metrics.matched) {
          matches.push({ predIndex: idx, pred, metrics });
        }
      }

      if (matches.length === 0) {
        if (ann.kind === 'true_exposure_seam') {
          trueExposureTexture.notLocated += 1;
          trueExposureSeamFN += 1;
        } else {
          damagedTexture.notLocated += 1;
          for (const flag of ann.expectedDamageFlags ?? []) {
            damagedTexture.byExpectedFlag[flag].total += 1;
          }
        }
        continue;
      }

      locatedCount += 1;
      for (const m of matches) matchedPredIndices.add(m.predIndex);
      matches.sort((a, b) => a.metrics.medianErrorPx - b.metrics.medianErrorPx);
      const best = matches[0];
      locatedErrors.push(best.metrics.medianErrorPx);

      if (ann.kind === 'true_exposure_seam') {
        const jointAccept = matches.some((m) => isJointExposureSeamAccept(m.pred));
        if (jointAccept) {
          trueExposureTexture.supported += 1;
          trueExposureSeamTP += 1;
        } else if (matches.some((m) => m.pred.textureStatus === 'inconsistent')) {
          trueExposureTexture.inconsistent += 1;
          trueExposureSeamFN += 1;
        } else {
          trueExposureTexture.insufficient += 1;
          trueExposureSeamFN += 1;
        }
      } else {
        // Damaged seam: ANY matched stable prediction passing as 'supported' is a critical leak!
        const leaked = matches.some((m) => isJointExposureSeamAccept(m.pred) || m.pred.textureStatus === 'supported');
        const caught = matches.some((m) => m.pred.textureStatus === 'inconsistent');
        const allFlags = new Set(matches.flatMap((m) => m.pred.damageFlags ?? []));

        if (leaked) {
          damagedTexture.leakedAsSupported += 1;
          damageFalseAcceptCount += 1;
        } else if (caught) {
          damagedTexture.caughtAsInconsistent += 1;
        } else {
          damagedTexture.insufficient += 1;
        }

        for (const flag of ann.expectedDamageFlags ?? []) {
          damagedTexture.byExpectedFlag[flag].total += 1;
          if (allFlags.has(flag)) damagedTexture.byExpectedFlag[flag].flagged += 1;
          if (leaked) damagedTexture.byExpectedFlag[flag].leakedAsSupported += 1;
        }
      }
    }

    // 2. Evaluate explicit negative annotations (ink, mounting border, shadow, glare, normal silk).
    const negativeAnnotations = entry.annotations.filter((a) => isNegativeKind(a.kind));
    const matchedNegativePredIndices = new Set<number>();
    for (const neg of negativeAnnotations) {
      const negKind = neg.kind as NegativeAnnotationKind;
      const matches = stablePreds
        .map((pred, predIndex) => ({
          predIndex,
          pred,
          metrics: matchPredictedSeamToAnnotation(pred, neg, options),
        }))
        .filter((m) => m.metrics.matched);

      if (matches.length === 0) {
        negativeTexture.notTriggered += 1;
        continue;
      }

      for (const m of matches) matchedNegativePredIndices.add(m.predIndex);

      if (matches.some((m) => isJointExposureSeamAccept(m.pred))) {
        negativeTexture.supported += 1;
        negativeFalseAcceptByKind[negKind] += 1;
      } else if (matches.some((m) => m.pred.textureStatus === 'inconsistent')) {
        negativeTexture.inconsistent += 1;
      } else {
        negativeTexture.insufficient += 1;
      }
    }

    // 3. Account for remaining stable predictions outside true seams.
    for (const [idx, pred] of stablePreds.entries()) {
      if (matchedPredIndices.has(idx)) continue;
      unmatchedOrNegativeStableCount += 1;
      if (!matchedNegativePredIndices.has(idx) && isJointExposureSeamAccept(pred)) {
        unannotatedAreaJointHits += 1;
      }
    }
  }

  const totalTrueExposureSeams = trueExposureSeamTP + trueExposureSeamFN;
  const totalNegativeFalseAcceptCount = Object.values(negativeFalseAcceptByKind).reduce((sum, n) => sum + n, 0);

  return {
    split,
    entryCount: splitEntries.length,
    uniqueArtworkCount: uniqueArtworks.size,
    position: {
      trueSeamCount,
      locatedCount,
      missedCount: trueSeamCount - locatedCount,
      positionRecall: trueSeamCount > 0 ? locatedCount / trueSeamCount : null,
      unmatchedOrNegativeStableCount,
      medianErrorPx: quantile(locatedErrors, 0.5),
      p95ErrorPx: quantile(locatedErrors, 0.95),
      maxErrorPx: locatedErrors.length > 0 ? Math.max(...locatedErrors) : null,
    },
    texture: {
      trueExposureSeam: trueExposureTexture,
      damagedSeam: damagedTexture,
      negativeRegions: negativeTexture,
    },
    semantic: {
      trueExposureSeamTP,
      trueExposureSeamFN,
      semanticRecall: totalTrueExposureSeams > 0 ? trueExposureSeamTP / totalTrueExposureSeams : null,
      damageFalseAcceptCount,
      negativeFalseAcceptByKind,
      totalNegativeFalseAcceptCount,
      unannotatedAreaJointHits,
    },
  };
}

export function evaluateBr5Benchmark(
  manifest: SeamBenchmarkManifest,
  predictionsByImageId: Readonly<Record<string, PredictedSeamPath[]>>,
  options: Br5AcceptanceOptions = {},
): Br5BenchmarkReport {
  const minHoldoutArtworks = options.minHoldoutArtworks ?? 5;
  const validation = validateSeamBenchmarkManifest(manifest);
  const devReport = evaluateSeamBenchmarkSplit('dev', manifest.entries ?? [], predictionsByImageId, options);
  const holdoutReport = evaluateSeamBenchmarkSplit('holdout', manifest.entries ?? [], predictionsByImageId, options);

  const blockingReasons: string[] = [];
  if (!validation.valid) {
    blockingReasons.push(`Manifest validation failed (${validation.errors.length} error(s)).`);
  }
  if (manifest.datasetOrigin !== 'real_annotated_artwork') {
    blockingReasons.push(
      `Dataset origin is '${manifest.datasetOrigin}'; synthetic smoke fixtures cannot satisfy BR.5 real-artwork acceptance.`,
    );
  }
  if (validation.stats.nonNativeHoldoutEntries > 0) {
    blockingReasons.push(
      `${validation.stats.nonNativeHoldoutEntries} holdout entry(s) are not native resolution (downsampled proxies cannot satisfy native BR.5 acceptance).`,
    );
  }
  if (validation.stats.holdoutArtworks < minHoldoutArtworks) {
    blockingReasons.push(
      `Holdout split has ${validation.stats.holdoutArtworks} independent artwork(s); at least ${minHoldoutArtworks} independent non-tuning artworks are required.`,
    );
  }
  if (validation.stats.holdoutTrueExposureSeams === 0) {
    blockingReasons.push('Holdout split contains zero annotated true_exposure_seam cases.');
  }
  for (const negKind of REQUIRED_HOLDOUT_NEGATIVE_KINDS) {
    if (validation.stats.holdoutNegativeCounts[negKind] === 0) {
      blockingReasons.push(`Holdout split is missing required negative category '${negKind}'.`);
    }
  }
  for (const flag of REQUIRED_DAMAGE_FLAGS) {
    if (validation.stats.holdoutDamageFlagCounts[flag] === 0) {
      blockingReasons.push(`Holdout split is missing annotated damage counterexample '${flag}'.`);
    }
  }
  if (holdoutReport.semantic.damageFalseAcceptCount > 0) {
    blockingReasons.push(
      `Holdout split leaked ${holdoutReport.semantic.damageFalseAcceptCount} damaged seam(s) as supported exposure seams.`,
    );
  }

  return {
    schemaVersion: SEAM_BENCHMARK_SCHEMA_VERSION,
    datasetOrigin: manifest.datasetOrigin,
    validation,
    splits: {
      dev: devReport,
      holdout: holdoutReport,
    },
    acceptance: {
      eligibleForBr5Review: blockingReasons.length === 0,
      autoRepairEligible: false,
      blockingReasons,
    },
  };
}
