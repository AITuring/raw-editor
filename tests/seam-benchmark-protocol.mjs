import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

globalThis.ImageData = class {
  constructor(data, width, height) {
    Object.assign(this, { data, width, height });
  }
};

async function loadTs(relativeEntry) {
  const bundled = await build({
    entryPoints: [path.join(repoRoot, relativeEntry)],
    bundle: true,
    format: 'esm',
    write: false,
  });
  return import('data:text/javascript;base64,' + Buffer.from(bundled.outputFiles[0].contents).toString('base64'));
}

const protocol = await loadTs('src/utils/seamBenchmarkProtocol.ts');

const sha = (seed) => crypto.createHash('sha256').update(seed).digest('hex');

function makeEntry({
  imageId,
  artworkId,
  split,
  sourceSha256 = sha(imageId),
  width = 1600,
  height = 1200,
  isNativeResolution = true,
  annotations = [],
}) {
  return {
    imageId,
    artworkId,
    split,
    sourcePath: `${imageId}.tif`,
    sourceSha256,
    width,
    height,
    isNativeResolution,
    annotator: 'curator-a',
    annotatedAt: '2026-11-29T10:00:00Z',
    annotations,
  };
}

// 1. Fail-closed manifest validation tests: anti-leakage, bounds, damage metadata.
{
  const overlapping = {
    schemaVersion: 'br5-seam-dataset/v1',
    datasetOrigin: 'real_annotated_artwork',
    description: 'leakage test',
    createdAt: '2026-11-29T10:00:00Z',
    tuningArtworkIds: ['scroll-weimo'],
    entries: [
      makeEntry({ imageId: 'dev-1', artworkId: 'scroll-a', split: 'dev' }),
      makeEntry({ imageId: 'holdout-same-artwork', artworkId: 'scroll-a', split: 'holdout' }),
      makeEntry({ imageId: 'holdout-tuning', artworkId: 'scroll-weimo', split: 'holdout' }),
      makeEntry({
        imageId: 'holdout-renamed-dup',
        artworkId: 'scroll-renamed',
        split: 'holdout',
        sourceSha256: sha('dev-1'),
      }),
    ],
  };
  const v = protocol.validateSeamBenchmarkManifest(overlapping);
  assert.equal(v.valid, false);
  assert.ok(
    v.errors.some((e) => e.includes('Split leakage')),
    JSON.stringify(v.errors),
  );
  assert.ok(
    v.errors.some((e) => e.includes('Tuning leakage')),
    JSON.stringify(v.errors),
  );
  assert.ok(
    v.errors.some((e) => e.includes('Source leakage')),
    JSON.stringify(v.errors),
  );
}

{
  const malformed = {
    schemaVersion: 'br5-seam-dataset/v1',
    datasetOrigin: 'real_annotated_artwork',
    description: 'bad annotation metadata',
    createdAt: '2026-11-29T10:00:00Z',
    entries: [
      makeEntry({
        imageId: 'bad-1',
        artworkId: 'art-bad',
        split: 'holdout',
        width: 500,
        height: 400,
        annotations: [
          {
            id: 'a1',
            kind: 'true_seam_with_damage',
            orientation: 'vertical',
            centerline: [
              [250, 0],
              [250, 400],
            ],
            tolerancePx: 4,
            // missing expectedDamageFlags!
          },
          {
            id: 'a2',
            kind: 'true_exposure_seam',
            orientation: 'vertical',
            centerline: [
              [600, 0], // out of bounds!
              [600, 400],
            ],
            tolerancePx: 4,
            expectedDamageFlags: ['narrow_crack'], // forbidden on clean exposure seam!
          },
        ],
      }),
    ],
  };
  const v = protocol.validateSeamBenchmarkManifest(malformed);
  assert.equal(v.valid, false);
  assert.ok(v.errors.some((e) => e.includes('must specify at least one expectedDamageFlags')));
  assert.ok(v.errors.some((e) => e.includes('outside 500x400')));
  assert.ok(v.errors.some((e) => e.includes('must not carry expectedDamageFlags')));
}

// 2. Metric separation (Position / Texture / Semantic) + fail-closed acceptance gate.
function buildRichHoldoutManifest(datasetOrigin = 'real_annotated_artwork', isNativeResolution = true) {
  return {
    schemaVersion: 'br5-seam-dataset/v1',
    datasetOrigin,
    description: '5 independent holdout artworks with all required negative & damage classes',
    createdAt: '2026-11-29T10:00:00Z',
    tuningArtworkIds: ['dev-jiangshan', 'dev-sijing', 'dev-weimo'],
    entries: [
      makeEntry({
        imageId: 'h1',
        artworkId: 'art-holdout-1',
        split: 'holdout',
        isNativeResolution,
        annotations: [
          {
            id: 'seam-clean',
            kind: 'true_exposure_seam',
            orientation: 'vertical',
            centerline: [
              [800, 100],
              [800, 1100],
            ],
            tolerancePx: 4,
          },
          {
            id: 'neg-ink',
            kind: 'negative_ink_stroke',
            orientation: 'vertical',
            centerline: [
              [400, 100],
              [400, 1100],
            ],
            tolerancePx: 4,
          },
        ],
      }),
      makeEntry({
        imageId: 'h2',
        artworkId: 'art-holdout-2',
        split: 'holdout',
        isNativeResolution,
        annotations: [
          {
            id: 'dmg-crack',
            kind: 'true_seam_with_damage',
            orientation: 'vertical',
            centerline: [
              [800, 100],
              [800, 1100],
            ],
            tolerancePx: 4,
            expectedDamageFlags: ['narrow_crack'],
          },
          {
            id: 'neg-border',
            kind: 'negative_mounting_border',
            orientation: 'horizontal',
            centerline: [
              [100, 200],
              [1500, 200],
            ],
            tolerancePx: 4,
          },
        ],
      }),
      makeEntry({
        imageId: 'h3',
        artworkId: 'art-holdout-3',
        split: 'holdout',
        isNativeResolution,
        annotations: [
          {
            id: 'dmg-misalign',
            kind: 'true_seam_with_damage',
            orientation: 'vertical',
            centerline: [
              [800, 100],
              [800, 1100],
            ],
            tolerancePx: 4,
            expectedDamageFlags: ['misalignment'],
          },
          {
            id: 'neg-shadow',
            kind: 'negative_shadow_or_lighting',
            orientation: 'vertical',
            centerline: [
              [300, 100],
              [300, 1100],
            ],
            tolerancePx: 4,
          },
        ],
      }),
      makeEntry({
        imageId: 'h4',
        artworkId: 'art-holdout-4',
        split: 'holdout',
        isNativeResolution,
        annotations: [
          {
            id: 'dmg-ghost',
            kind: 'true_seam_with_damage',
            orientation: 'vertical',
            centerline: [
              [800, 100],
              [800, 1100],
            ],
            tolerancePx: 4,
            expectedDamageFlags: ['ghosting_or_blur'],
          },
          {
            id: 'neg-silk',
            kind: 'negative_normal_material_texture',
            orientation: 'horizontal',
            centerline: [
              [100, 600],
              [1500, 600],
            ],
            tolerancePx: 4,
          },
        ],
      }),
      makeEntry({
        imageId: 'h5',
        artworkId: 'art-holdout-5',
        split: 'holdout',
        isNativeResolution,
        annotations: [
          {
            id: 'seam-clean-2',
            kind: 'true_exposure_seam',
            orientation: 'horizontal',
            centerline: [
              [100, 600],
              [1500, 600],
            ],
            tolerancePx: 4,
          },
        ],
      }),
    ],
  };
}

const verticalPts = (x) => Array.from({ length: 8 }, (_, i) => [x, 150 + i * 120]);
const horizontalPts = (y) => Array.from({ length: 8 }, (_, i) => [150 + i * 180, y]);

const cleanPredictions = {
  h1: [
    { id: 0, points: verticalPts(801), normal: [1, 0], sequenceStatus: 'stable', textureStatus: 'supported' },
    // Position hit on ink negative, correctly rejected by texture!
    { id: 1, points: verticalPts(400), normal: [1, 0], sequenceStatus: 'stable', textureStatus: 'inconsistent' },
    // Unannotated area joint hit must be tracked separately.
    { id: 2, points: verticalPts(1200), normal: [1, 0], sequenceStatus: 'stable', textureStatus: 'supported' },
  ],
  h2: [
    {
      id: 0,
      points: verticalPts(800),
      normal: [1, 0],
      sequenceStatus: 'stable',
      textureStatus: 'inconsistent',
      damageFlags: ['narrow_crack'],
    },
  ],
  h3: [
    {
      id: 0,
      points: verticalPts(802),
      normal: [1, 0],
      sequenceStatus: 'stable',
      textureStatus: 'inconsistent',
      damageFlags: ['misalignment'],
    },
  ],
  h4: [
    {
      id: 0,
      points: verticalPts(799),
      normal: [1, 0],
      sequenceStatus: 'stable',
      textureStatus: 'inconsistent',
      damageFlags: ['ghosting_or_blur'],
    },
  ],
  h5: [{ id: 0, points: horizontalPts(601), normal: [0, 1], sequenceStatus: 'stable', textureStatus: 'insufficient' }],
};

{
  const realReport = protocol.evaluateBr5Benchmark(
    buildRichHoldoutManifest('real_annotated_artwork', true),
    cleanPredictions,
  );
  assert.equal(realReport.validation.valid, true);
  assert.equal(realReport.acceptance.eligibleForBr5Review, true, JSON.stringify(realReport.acceptance));
  assert.equal(realReport.acceptance.autoRepairEligible, false);

  const h = realReport.splits.holdout;
  assert.equal(h.position.trueSeamCount, 5);
  assert.equal(h.position.locatedCount, 5);
  assert.equal(h.position.positionRecall, 1);
  assert.equal(h.position.unmatchedOrNegativeStableCount, 2); // ink negative + unannotated hit
  assert.equal(h.texture.trueExposureSeam.supported, 1);
  assert.equal(h.texture.trueExposureSeam.insufficient, 1);
  assert.equal(h.texture.damagedSeam.caughtAsInconsistent, 3);
  assert.equal(h.texture.damagedSeam.leakedAsSupported, 0);
  assert.equal(h.texture.damagedSeam.byExpectedFlag.narrow_crack.flagged, 1);
  assert.equal(h.texture.damagedSeam.byExpectedFlag.misalignment.flagged, 1);
  assert.equal(h.texture.damagedSeam.byExpectedFlag.ghosting_or_blur.flagged, 1);
  assert.equal(h.texture.negativeRegions.inconsistent, 1);
  assert.equal(h.semantic.trueExposureSeamTP, 1);
  assert.equal(h.semantic.trueExposureSeamFN, 1);
  assert.equal(h.semantic.damageFalseAcceptCount, 0);
  assert.equal(h.semantic.totalNegativeFalseAcceptCount, 0);
  assert.equal(h.semantic.unannotatedAreaJointHits, 1);
}

// Synthetic fixtures and non-native 2400px proxies MUST NEVER become eligible for BR.5 acceptance!
{
  const syntheticReport = protocol.evaluateBr5Benchmark(
    buildRichHoldoutManifest('synthetic_smoke', true),
    cleanPredictions,
  );
  assert.equal(syntheticReport.acceptance.eligibleForBr5Review, false);
  assert.ok(syntheticReport.acceptance.blockingReasons.some((r) => r.includes('synthetic_smoke')));

  const proxyReport = protocol.evaluateBr5Benchmark(
    buildRichHoldoutManifest('real_annotated_artwork', false),
    cleanPredictions,
  );
  assert.equal(proxyReport.acceptance.eligibleForBr5Review, false);
  assert.ok(proxyReport.acceptance.blockingReasons.some((r) => r.includes('not native resolution')));
}

// A leaked damaged seam MUST block BR.5 acceptance!
{
  const leakyPredictions = {
    ...cleanPredictions,
    h2: [{ id: 0, points: verticalPts(800), normal: [1, 0], sequenceStatus: 'stable', textureStatus: 'supported' }],
  };
  const leakReport = protocol.evaluateBr5Benchmark(
    buildRichHoldoutManifest('real_annotated_artwork', true),
    leakyPredictions,
  );
  assert.equal(leakReport.splits.holdout.semantic.damageFalseAcceptCount, 1);
  assert.equal(leakReport.splits.holdout.texture.damagedSeam.leakedAsSupported, 1);
  assert.equal(leakReport.acceptance.eligibleForBr5Review, false);
  assert.ok(leakReport.acceptance.blockingReasons.some((r) => r.includes('leaked 1 damaged seam')));
}

// 3. End-to-end synthetic-smoke run through the real CLI harness (detectWeakSeamCandidates ->
// scanNativeSeam -> resolveNativeSeamSequences -> examineNativeTexture -> evaluateBr5Benchmark).
const noise = (x, y) => {
  let z = Math.imul(x + 1, 374761393) ^ Math.imul(y + 1, 668265263);
  z = Math.imul(z ^ (z >>> 13), 1274126177);
  return ((z ^ (z >>> 16)) >>> 0) / 4294967295 - 0.5;
};
const silk = (x, y) => 112 + 12 * noise(x, y) + 4 * Math.sin(y * 0.8);

function makeRgba(width, height, fn) {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const v = Math.max(0, Math.min(255, Math.round(fn(x, y))));
      const i = (y * width + x) * 4;
      data[i] = v;
      data[i + 1] = v;
      data[i + 2] = v;
      data[i + 3] = 255;
    }
  }
  return data;
}

{
  // 320x640 provides >= 6 interior vertical points with full 5-band native texture support
  // while keeping contract runtime compact.
  const W = 320;
  const H = 640;
  const seamX = 160;
  const cleanSeamRgba = makeRgba(W, H, (x, y) => silk(x, y) * (x < seamX ? 1 : 1.15));
  const darkCrackRgba = makeRgba(W, H, (x, y) => {
    const base = silk(x, y) * (x < seamX ? 1 : 1.15);
    return Math.abs(x - seamX) <= 1 ? base * 0.72 : base;
  });
  const borderNegRgba = makeRgba(W, H, (x, y) => (Math.abs(x - seamX) <= 6 ? 48 + 4 * noise(x, y) : silk(x, y)));

  const smokeManifest = {
    schemaVersion: 'br5-seam-dataset/v1',
    datasetOrigin: 'synthetic_smoke',
    description: 'End-to-end pipeline smoke check',
    createdAt: '2026-11-29T10:00:00Z',
    entries: [
      makeEntry({
        imageId: 'smoke-clean',
        artworkId: 'synth-1',
        split: 'holdout',
        width: W,
        height: H,
        sourceSha256: crypto.createHash('sha256').update(cleanSeamRgba).digest('hex'),
        annotations: [
          {
            id: 'clean-v',
            kind: 'true_exposure_seam',
            orientation: 'vertical',
            centerline: [
              [seamX, 0],
              [seamX, H],
            ],
            tolerancePx: 4,
          },
        ],
      }),
      makeEntry({
        imageId: 'smoke-crack',
        artworkId: 'synth-2',
        split: 'holdout',
        width: W,
        height: H,
        sourceSha256: crypto.createHash('sha256').update(darkCrackRgba).digest('hex'),
        annotations: [
          {
            id: 'crack-v',
            kind: 'true_seam_with_damage',
            orientation: 'vertical',
            centerline: [
              [seamX, 0],
              [seamX, H],
            ],
            tolerancePx: 4,
            expectedDamageFlags: ['narrow_crack'],
          },
        ],
      }),
      makeEntry({
        imageId: 'smoke-border',
        artworkId: 'synth-3',
        split: 'holdout',
        width: W,
        height: H,
        sourceSha256: crypto.createHash('sha256').update(borderNegRgba).digest('hex'),
        annotations: [
          {
            id: 'border-v',
            kind: 'negative_mounting_border',
            orientation: 'vertical',
            centerline: [
              [seamX, 0],
              [seamX, H],
            ],
            tolerancePx: 6,
          },
        ],
      }),
    ],
  };

  // Verify CLI runner (--validate-only, --predictions, and full real-pipeline .rgba execution).
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'br5-seam-smoke-'));
  try {
    fs.writeFileSync(path.join(tmpDir, 'smoke-clean.rgba'), cleanSeamRgba);
    fs.writeFileSync(path.join(tmpDir, 'smoke-crack.rgba'), darkCrackRgba);
    fs.writeFileSync(path.join(tmpDir, 'smoke-border.rgba'), borderNegRgba);
    const cliManifest = {
      ...smokeManifest,
      entries: smokeManifest.entries.map((e) => ({ ...e, sourcePath: `${e.imageId}.rgba` })),
    };
    const manifestFile = path.join(tmpDir, 'manifest.json');
    const outputFile = path.join(tmpDir, 'report.json');
    const richManifestFile = path.join(tmpDir, 'rich-manifest.json');
    const richPredsFile = path.join(tmpDir, 'rich-preds.json');
    const richOutFile = path.join(tmpDir, 'rich-report.json');
    fs.writeFileSync(manifestFile, JSON.stringify(cliManifest, null, 2));
    fs.writeFileSync(
      richManifestFile,
      JSON.stringify(buildRichHoldoutManifest('real_annotated_artwork', true), null, 2),
    );
    fs.writeFileSync(richPredsFile, JSON.stringify(cleanPredictions, null, 2));

    const valOut = execFileSync(
      process.execPath,
      [path.join(repoRoot, 'scripts/evaluate-seam-benchmark.mjs'), manifestFile, '--validate-only'],
      { encoding: 'utf8' },
    );
    assert.equal(JSON.parse(valOut).valid, true);

    execFileSync(
      process.execPath,
      [
        path.join(repoRoot, 'scripts/evaluate-seam-benchmark.mjs'),
        richManifestFile,
        richOutFile,
        '--predictions',
        richPredsFile,
      ],
      { encoding: 'utf8' },
    );
    assert.equal(JSON.parse(fs.readFileSync(richOutFile, 'utf8')).acceptance.eligibleForBr5Review, true);

    execFileSync(
      process.execPath,
      [path.join(repoRoot, 'scripts/evaluate-seam-benchmark.mjs'), manifestFile, outputFile],
      {
        encoding: 'utf8',
      },
    );
    const cliReport = JSON.parse(fs.readFileSync(outputFile, 'utf8'));
    assert.equal(cliReport.validation.valid, true);
    assert.equal(cliReport.splits.holdout.position.locatedCount, 2, JSON.stringify(cliReport.splits.holdout));
    assert.equal(cliReport.splits.holdout.semantic.trueExposureSeamTP, 1, JSON.stringify(cliReport.splits.holdout));
    assert.equal(cliReport.splits.holdout.semantic.damageFalseAcceptCount, 0, JSON.stringify(cliReport.splits.holdout));
    assert.equal(
      cliReport.splits.holdout.texture.damagedSeam.caughtAsInconsistent,
      1,
      JSON.stringify(cliReport.splits.holdout),
    );
    assert.equal(
      cliReport.splits.holdout.texture.damagedSeam.byExpectedFlag.narrow_crack.flagged,
      1,
      JSON.stringify(cliReport.splits.holdout),
    );
    assert.equal(
      cliReport.splits.holdout.semantic.totalNegativeFalseAcceptCount,
      0,
      JSON.stringify(cliReport.splits.holdout),
    );
    assert.equal(cliReport.acceptance.eligibleForBr5Review, false);
    assert.equal(cliReport.acceptance.autoRepairEligible, false);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

// 4. Static diagnostic-only BR.7 boundary check on BrightnessToolView.tsx.
const brightnessView = fs.readFileSync(path.join(repoRoot, 'src/components/views/BrightnessToolView.tsx'), 'utf8');
assert.match(
  brightnessView,
  /examineNativeTexture\(/,
  'BrightnessToolView must inspect seams via native texture checks',
);
assert.doesNotMatch(
  brightnessView,
  /\b(?:repairSeam|applySeamRepair|autoRepairSeams)\b/,
  'BR.7 auto-repair must remain absent until BR.5/BR.6 real-artwork evidence exists',
);

console.log(
  'BR.5 seam benchmark protocol: anti-leakage validation, position/texture/semantic separation, damage guard, CLI smoke, and BR.7 diagnostic-only boundary passed',
);
