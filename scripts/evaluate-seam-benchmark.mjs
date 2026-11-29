#!/usr/bin/env node

/**
 * BR.5 Real-Artwork Seam Diagnostic Benchmark Runner (diagnostic-only, zero pixel mutation).
 *
 * Usage:
 *   node scripts/evaluate-seam-benchmark.mjs <manifest.json> --validate-only
 *   node scripts/evaluate-seam-benchmark.mjs <manifest.json> <output.json> [--predictions <predictions.json>] [--min-holdout-artworks 5]
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { build } from 'esbuild';

if (typeof globalThis.ImageData === 'undefined') {
  globalThis.ImageData = class {
    constructor(data, width, height) {
      Object.assign(this, { data, width, height });
    }
  };
}

async function loadTs(relativeEntry) {
  const entryPath = path.resolve(process.cwd(), relativeEntry);
  const bundled = await build({
    entryPoints: [entryPath],
    bundle: true,
    format: 'esm',
    write: false,
  });
  return import('data:text/javascript;base64,' + Buffer.from(bundled.outputFiles[0].contents).toString('base64'));
}

function parseArgs(argv) {
  const positional = [];
  let validateOnly = false;
  let predictionsPath = null;
  let minHoldoutArtworks = 5;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--validate-only') {
      validateOnly = true;
    } else if (arg === '--predictions') {
      predictionsPath = argv[i + 1] ?? null;
      i += 1;
    } else if (arg === '--min-holdout-artworks') {
      minHoldoutArtworks = Number(argv[i + 1]);
      i += 1;
    } else if (arg.startsWith('--')) {
      throw new Error(`Unknown flag: ${arg}`);
    } else {
      positional.push(arg);
    }
  }

  return {
    manifestPath: positional[0] ?? null,
    outputPath: positional[1] ?? null,
    validateOnly,
    predictionsPath,
    minHoldoutArtworks,
  };
}

function sha256File(filePath) {
  const hash = crypto.createHash('sha256');
  hash.update(fs.readFileSync(filePath));
  return hash.digest('hex');
}

function readRgbaPixels(entry, manifestDir) {
  const resolved = path.resolve(manifestDir, entry.sourcePath);
  if (!fs.existsSync(resolved)) {
    throw new Error(`Missing source file for '${entry.imageId}': ${resolved}`);
  }
  const actualSha = sha256File(resolved);
  if (actualSha !== entry.sourceSha256) {
    throw new Error(`SHA-256 mismatch for '${entry.imageId}': expected ${entry.sourceSha256}, got ${actualSha}`);
  }

  const expectedBytes = entry.width * entry.height * 4;
  if (resolved.endsWith('.rgba')) {
    const raw = fs.readFileSync(resolved);
    if (raw.length !== expectedBytes) {
      throw new Error(`Unexpected raw RGBA byte size for '${entry.imageId}': ${raw.length} !== ${expectedBytes}`);
    }
    return new Uint8ClampedArray(raw);
  }

  const decoded = execFileSync(
    'ffmpeg',
    ['-v', 'error', '-i', resolved, '-f', 'rawvideo', '-pix_fmt', 'rgba', 'pipe:1'],
    { maxBuffer: Math.max(64 * 1024 * 1024, expectedBytes + 1024 * 1024) },
  );
  if (decoded.length !== expectedBytes) {
    throw new Error(
      `Decoded RGBA size mismatch for '${entry.imageId}': expected ${expectedBytes} (${entry.width}x${entry.height}), got ${decoded.length}`,
    );
  }
  return new Uint8ClampedArray(decoded);
}

function runDiagnosticPipelineOnImage(rgba, width, height, modules) {
  const {
    detectWeakSeamCandidates,
    scanNativeSeam,
    resolveNativeSeamSequences,
    examineNativeTexture,
    summarizeNativeTexture,
  } = modules;

  const fullImage = new ImageData(rgba, width, height);
  const proposals = [...detectWeakSeamCandidates(fullImage)].filter(Boolean);
  const predicted = [];
  const scanCache = new Map();
  const textureCache = new Map();
  let nextId = 0;

  for (const candidate of proposals) {
    const normal = candidate.normals[0];
    const normLen = Math.hypot(normal[0], normal[1]);
    if (!normLen || candidate.points.length < 2) continue;

    const tangentSpacings = candidate.points
      .slice(1)
      .map((p, i) =>
        Math.abs(
          Math.round(p[normal[0] ? 1 : 0] * (normal[0] ? height : width)) -
            Math.round(candidate.points[i][normal[0] ? 1 : 0] * (normal[0] ? height : width)),
        ),
      )
      .filter((s) => s > 0);
    const minSpacing = tangentSpacings.length > 0 ? Math.min(...tangentSpacings) : 120;
    const span = Math.max(32, Math.min(960, minSpacing * 0.8));
    const spanKey = Math.round(span);

    const patches = candidate.points.map((p) => {
      const px = Math.round(p[0] * width);
      const py = Math.round(p[1] * height);
      const sKey = `${px},${py},${normal[0]},${normal[1]},${spanKey}`;
      let scan = scanCache.get(sKey);
      if (!scan) {
        scan = scanNativeSeam(fullImage, px, py, normal, span);
        scanCache.set(sKey, scan);
      }
      return { px, py, scan };
    });

    const sequences = resolveNativeSeamSequences(
      patches.map((p) => p.scan),
      patches.map((p) => (p.px * normal[0] + p.py * normal[1]) / normLen),
    );

    for (const sequence of sequences) {
      const points = patches.map((p, i) => [
        p.px + (sequence.offsets[i] * normal[0]) / normLen,
        p.py + (sequence.offsets[i] * normal[1]) / normLen,
      ]);
      const textures = patches.map((p, i) => {
        const tx = p.px + (sequence.offsets[i] * normal[0]) / normLen;
        const ty = p.py + (sequence.offsets[i] * normal[1]) / normLen;
        const tKey = `${Math.round(tx)},${Math.round(ty)},${normal[0]},${normal[1]}`;
        let tex = textureCache.get(tKey);
        if (!tex) {
          tex = examineNativeTexture(fullImage, tx, ty, normal);
          textureCache.set(tKey, tex);
        }
        return tex;
      });
      const summary = summarizeNativeTexture(textures);
      const isDuplicate = predicted.some(
        (prev) =>
          prev.points.length === points.length &&
          points.every((pt, i) => Math.hypot(pt[0] - prev.points[i][0], pt[1] - prev.points[i][1]) < 6),
      );
      if (!isDuplicate) {
        predicted.push({
          id: nextId++,
          points,
          normal,
          sequenceStatus: sequence.status,
          textureStatus: summary.status,
          ...(summary.damageFlags?.length ? { damageFlags: summary.damageFlags } : {}),
        });
      }
    }
  }

  return predicted;
}

function formatSplitSummary(report) {
  const pos = report.position;
  const tex = report.texture;
  const sem = report.semantic;
  const fmtRate = (v) => (v === null ? 'n/a' : `${(v * 100).toFixed(1)}%`);
  const fmtPx = (v) => (v === null ? 'n/a' : `${v.toFixed(2)}px`);
  return [
    `[${report.split}] entries=${report.entryCount}, artworks=${report.uniqueArtworkCount}`,
    `  Position : located=${pos.locatedCount}/${pos.trueSeamCount} (recall=${fmtRate(pos.positionRecall)}), unmatched/negStable=${pos.unmatchedOrNegativeStableCount}, err(med/p95/max)=${fmtPx(pos.medianErrorPx)}/${fmtPx(pos.p95ErrorPx)}/${fmtPx(pos.maxErrorPx)}`,
    `  Texture  : trueSeam(sup=${tex.trueExposureSeam.supported}, inc=${tex.trueExposureSeam.inconsistent}, ins=${tex.trueExposureSeam.insufficient}, miss=${tex.trueExposureSeam.notLocated}) | damage(caught=${tex.damagedSeam.caughtAsInconsistent}, LEAK=${tex.damagedSeam.leakedAsSupported}, ins=${tex.damagedSeam.insufficient}) | neg(sup=${tex.negativeRegions.supported}, inc=${tex.negativeRegions.inconsistent}, ins=${tex.negativeRegions.insufficient})`,
    `  Semantic : exposureTP=${sem.trueExposureSeamTP}, exposureFN=${sem.trueExposureSeamFN} (recall=${fmtRate(sem.semanticRecall)}), damageLeak=${sem.damageFalseAcceptCount}, negFP=${sem.totalNegativeFalseAcceptCount}, unannotatedHits=${sem.unannotatedAreaJointHits}`,
  ].join('\n');
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (!args.manifestPath) {
    console.error(
      'Usage: node scripts/evaluate-seam-benchmark.mjs <manifest.json> [<output.json>] [--validate-only] [--predictions <predictions.json>] [--min-holdout-artworks 5]',
    );
    process.exit(1);
  }

  const manifestAbs = path.resolve(process.cwd(), args.manifestPath);
  const manifestDir = path.dirname(manifestAbs);
  const manifest = JSON.parse(fs.readFileSync(manifestAbs, 'utf8'));

  const protocol = await loadTs('src/utils/seamBenchmarkProtocol.ts');
  const validation = protocol.validateSeamBenchmarkManifest(manifest);

  if (args.validateOnly) {
    console.log(JSON.stringify(validation, null, 2));
    process.exit(validation.valid ? 0 : 2);
  }

  if (!validation.valid) {
    console.error('Manifest validation failed:');
    for (const err of validation.errors) console.error(`  - ${err}`);
    process.exit(2);
  }

  let predictionsByImageId;
  if (args.predictionsPath) {
    predictionsByImageId = JSON.parse(fs.readFileSync(path.resolve(process.cwd(), args.predictionsPath), 'utf8'));
  } else {
    const [weakMod, pathMod, texMod] = await Promise.all([
      loadTs('src/utils/weakSeamCandidates.ts'),
      loadTs('src/utils/nativeSeamPath.ts'),
      loadTs('src/utils/nativeSeamTexture.ts'),
    ]);
    const modules = {
      detectWeakSeamCandidates: weakMod.detectWeakSeamCandidates,
      scanNativeSeam: pathMod.scanNativeSeam,
      resolveNativeSeamSequences: pathMod.resolveNativeSeamSequences,
      examineNativeTexture: texMod.examineNativeTexture,
      summarizeNativeTexture: texMod.summarizeNativeTexture,
    };
    predictionsByImageId = {};
    for (const entry of manifest.entries) {
      const rgba = readRgbaPixels(entry, manifestDir);
      predictionsByImageId[entry.imageId] = runDiagnosticPipelineOnImage(rgba, entry.width, entry.height, modules);
    }
  }

  const report = protocol.evaluateBr5Benchmark(manifest, predictionsByImageId, {
    minHoldoutArtworks: args.minHoldoutArtworks,
  });

  console.log(formatSplitSummary(report.splits.dev));
  console.log(formatSplitSummary(report.splits.holdout));
  console.log(
    `BR.5 Review Eligible: ${report.acceptance.eligibleForBr5Review} (autoRepairEligible=${report.acceptance.autoRepairEligible})`,
  );
  if (report.acceptance.blockingReasons.length > 0) {
    console.log('Blocking reasons:');
    for (const reason of report.acceptance.blockingReasons) console.log(`  - ${reason}`);
  }

  if (args.outputPath) {
    fs.writeFileSync(path.resolve(process.cwd(), args.outputPath), JSON.stringify(report, null, 2));
  }
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
});
