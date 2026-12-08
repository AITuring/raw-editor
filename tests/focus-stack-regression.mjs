// Real-data focus-stack regression runner.
//
// Runs the ignored Rust harness `real_focus_stack_fixture_from_env` on one
// catalogued dataset, writes every artifact under an output directory outside
// the dataset (default /private/tmp/raw-editor-regression), and checks:
//   - every input entered the stitching order (and, when the streaming
//     compositor ran, every input was streamed);
//   - the per-pixel source ownership verification line, when the baseline has it;
//   - the reference rendering is byte-identical before and after the run;
//   - output dimensions and digests against the recorded baseline;
//   - when the output changed, the registered tile-sharpness floors.
//
// Usage:
//   RAW_EDITOR_FOCUS_STACK_DATA_ROOT=/Users/dp/Downloads/书画拼图 \
//     npm run focus-stack-regression -- --dataset lanting [--scale 0.1] [--label n17]
//   Options: --subset <id> | --limit <n>, --write-output, --preview-only,
//            --out-dir <dir>, --binary <cargo test --no-run executable>,
//            --update-baseline, --rebaseline (accept a reviewed change),
//            --record-summary <run.summary.json>,
//            --reuse-artifacts (re-evaluate the last run), --dry-run
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '..');
const manifestPath = path.join(here, 'acceptance', 'focus-stack-datasets.json');
const baselinePath = path.join(here, 'acceptance', 'focus-stack-regression-baselines.json');
const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
const CROPS = ['top-left', 'top-center', 'top-right', 'bottom-left', 'bottom-center', 'bottom-right'];
const PREVIEW_EDGE = 1200;

// Floors applied only when the output differs from the baseline digest. They
// are relative to the recorded baseline, which was visually verified as sharp
// everywhere; an identical digest needs no floor.
const FLOORS = {
  referenceRatioMedian: 0.9,
  referenceRatioP05: 0.85,
  referenceThirdMedian: 0.85,
  softTileFractionSlack: 0.01,
  lowContrastFractionSlack: 0.01,
  selfSharpnessMedian: 0.9,
  selfSharpnessP10: 0.85,
};

function parseArgs(argv) {
  const options = { scale: 0.1, label: 'run', outDir: '/private/tmp/raw-editor-regression' };
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    const value = () => {
      const next = argv[index + 1];
      if (next === undefined) throw new Error(`${argument} needs a value`);
      index += 1;
      return next;
    };
    switch (argument) {
      case '--dataset':
        options.dataset = value();
        break;
      case '--subset':
        options.subset = value();
        break;
      case '--limit':
        options.limit = Number(value());
        break;
      case '--scale':
        options.scale = Number(value());
        break;
      case '--label':
        options.label = value();
        break;
      case '--out-dir':
        options.outDir = path.resolve(value());
        break;
      case '--write-output':
        options.writeOutput = true;
        break;
      case '--preview-only':
        options.previewOnly = true;
        break;
      case '--update-baseline':
        options.updateBaseline = true;
        break;
      case '--rebaseline':
        options.rebaseline = true;
        break;
      case '--record-summary':
        options.recordSummary = path.resolve(value());
        break;
      case '--binary':
        options.binary = path.resolve(value());
        break;
      case '--reuse-artifacts':
        options.reuseArtifacts = true;
        break;
      case '--dry-run':
        options.dryRun = true;
        break;
      default:
        throw new Error(`unknown argument ${argument}`);
    }
  }
  if (options.recordSummary) return options;
  if (!options.dataset) throw new Error('--dataset is required');
  if (!(options.scale > 0 && options.scale <= 1)) throw new Error('--scale must be in (0, 1]');
  if (options.limit !== undefined && !(Number.isInteger(options.limit) && options.limit >= 2)) {
    throw new Error('--limit must be an integer >= 2');
  }
  return options;
}

// Deterministic permutation used by the task 22 order probe (mulberry32 +
// Fisher-Yates), so a seed always names the same order.
function applyInputOrderOverride(inputs, override) {
  if (override === 'reverse') {
    inputs.reverse();
    return;
  }
  const match = /^shuffle:(\d+)$/.exec(override);
  if (!match) throw new Error(`RAW_EDITOR_STACK_TEST_INPUT_ORDER must be reverse or shuffle:<seed>, got ${override}`);
  let state = Number(match[1]) >>> 0;
  const next = () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  for (let index = inputs.length - 1; index > 0; index -= 1) {
    const other = Math.floor(next() * (index + 1));
    [inputs[index], inputs[other]] = [inputs[other], inputs[index]];
  }
}
function patternToRegExp(pattern) {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, '\\$&');
  return new RegExp(`^${escaped.replaceAll('*', '.*')}$`, 'i');
}

// A dataset is one folder (`directory`) or several selected together
// (`directories`, e.g. two captures of one artwork); `directory` is the first,
// where a reference rendering lives.
function datasetDirectories(dataset) {
  return dataset.directories ?? [dataset.directory];
}

function datasetInputs(dataset, root) {
  const excluded = (name) => dataset.excludePatterns.some((pattern) => patternToRegExp(pattern).test(name));
  const paths = datasetDirectories(dataset).flatMap((relative) => {
    const folder = path.join(root, relative);
    return fs
      .readdirSync(folder, { withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => entry.name)
      .filter((name) => dataset.sourceExtensions.includes(path.extname(name).toLowerCase()))
      .filter((name) => !excluded(name))
      .map((name) => path.join(folder, name));
  });
  paths.sort((left, right) => (left < right ? -1 : left > right ? 1 : 0));
  return { directory: path.join(root, datasetDirectories(dataset)[0]), paths };
}

function sha256File(filePath) {
  const hash = crypto.createHash('sha256');
  const descriptor = fs.openSync(filePath, 'r');
  const buffer = Buffer.allocUnsafe(8 * 1024 * 1024);
  try {
    let read;
    while ((read = fs.readSync(descriptor, buffer, 0, buffer.length, null)) > 0) {
      hash.update(buffer.subarray(0, read));
    }
  } finally {
    fs.closeSync(descriptor);
  }
  return hash.digest('hex');
}

function referenceState(dataset, directory) {
  if (!dataset.referenceOutput) return null;
  const filePath = path.join(directory, dataset.referenceOutput);
  if (!fs.existsSync(filePath)) return { filePath, missing: true };
  return { filePath, bytes: fs.statSync(filePath).size, sha256: sha256File(filePath) };
}

function parseLog(text) {
  const streamed = new Set();
  for (const match of text.matchAll(/Streaming '(.+?)': projected region/g)) streamed.add(match[1]);
  // A frame of another capture that covers nothing the composing capture left
  // uncovered is not written; it lends its detail to the repair only.
  const lending = new Set();
  for (const match of text.matchAll(/Lending '(.+?)': covers no canvas/g)) lending.add(match[1]);
  const softSkipped = new Set();
  for (const match of text.matchAll(/Focus scan: leaving out \d+ mostly soft frame\(s\): ([^\n]+)/g)) {
    for (const entry of match[1].split(/,\s+/)) {
      const name = entry.match(/^(.*?)\s+\(\d+%/i)?.[1]?.trim();
      if (name) softSkipped.add(path.basename(name));
    }
  }
  const ordered = [];
  const orderMatch = text.match(/Stitching order determined: (\[[^\n]*\])/);
  if (orderMatch) {
    try {
      ordered.push(...JSON.parse(orderMatch[1]).map((value) => path.basename(value)));
    } catch {
      // Keep the order empty; the source-contract check below reports this as a failure.
    }
  }
  const result = text.match(/focus-stack result: (\d+)x(\d+)/);
  // The streaming compositor reports its exact counts; equal covered and owned
  // counts are the same per-pixel ownership claim as the older wording.
  const unionOwnership = text.match(/Verified source-union output: (\d+)x(\d+); (\d+) pixels covered and (\d+) owned/);
  const ownership =
    text.match(/Verified covered output: (\d+)x(\d+); every pixel has source ownership/) ??
    (unionOwnership && unionOwnership[3] === unionOwnership[4] && Number(unionOwnership[3]) > 0
      ? unionOwnership
      : null);
  // A rejected layered attempt writes its own Stack_Report before the run
  // retries on another compositor path; the final result belongs to the last
  // report written, not the first (chibi/lidong 2026-12-05).
  const report = [...text.matchAll(/Stack report written to (\S+\.json)/g)].at(-1) ?? null;
  const seconds = text.match(/Stitching completed in ([\d.]+)s/);
  // Preserve the reason even when the native gate rejects after export.
  // A rejection is always a hard failure, including without a baseline.
  const nativeRejection = text.match(/panicked at [^\n]*\n((?:native |missing or duplicate quality criterion)[^\n;]*)/);
  return {
    streamed,
    lending,
    softSkipped,
    ordered,
    result: result ? { width: Number(result[1]), height: Number(result[2]) } : null,
    ownershipVerified: Boolean(ownership),
    reportPath: report?.[1] ?? null,
    stitchSeconds: seconds ? Number(seconds[1]) : null,
    passed: /test result: ok\. 1 passed/.test(text),
    nativeRejection: nativeRejection?.[1] ?? null,
  };
}

function readJson(filePath) {
  try {
    return JSON.parse(fs.readFileSync(filePath, 'utf8'));
  } catch {
    return null;
  }
}

function metricSummary(metrics) {
  if (!metrics) return null;
  const reference = metrics.reference;
  return {
    self: {
      contentTiles: metrics.self?.content_tiles ?? 0,
      sharpnessMedian: metrics.self?.sharpness?.median ?? null,
      sharpnessP10: metrics.self?.sharpness?.p10 ?? null,
      thirds: (metrics.self?.thirds ?? []).map((band) => ({
        band: band.band,
        sharpnessMedian: band.sharpness_median,
      })),
    },
    reference: reference
      ? {
          file: reference.file,
          // Older metrics have no status; a present registration means measured.
          status: reference.status ?? (reference.registration ? 'measured' : 'unknown'),
          reason: reference.reason ?? null,
          inliers: reference.registration?.inliers ?? 0,
          localScale: reference.registration?.local_scale ?? null,
          contentTiles: reference.tiles?.content ?? 0,
          ratioMedian: reference.ratio?.median ?? null,
          ratioP05: reference.ratio?.p05 ?? null,
          ratioP10: reference.ratio?.p10 ?? null,
          softTileFraction: reference.normalized_below_0_5 ?? null,
          lowContrastFraction: reference.contrast_below_0_5 ?? null,
          thirds: (reference.thirds ?? []).map((band) => ({
            band: band.band,
            ratioMedian: band.ratio_median,
            ratioP10: band.ratio_p10,
          })),
        }
      : null,
  };
}

function compareFloors(current, baseline, failures) {
  if (!current || !baseline) return;
  const atLeast = (name, value, floor) => {
    if (value === null || value === undefined || floor === null || floor === undefined) return;
    if (value < floor) failures.push(`${name} ${value.toFixed(4)} < floor ${floor.toFixed(4)}`);
  };
  // The floors skip null values, so only a measured reference is compared;
  // an unmeasured one is reported as a failure by main().
  if (baseline.reference && current.reference && current.reference.status === 'measured') {
    const base = baseline.reference;
    const now = current.reference;
    atLeast('reference ratio median', now.ratioMedian, base.ratioMedian * FLOORS.referenceRatioMedian);
    atLeast('reference ratio p05', now.ratioP05, base.ratioP05 * FLOORS.referenceRatioP05);
    for (const band of base.thirds) {
      const match = now.thirds.find((candidate) => candidate.band === band.band);
      atLeast(
        `reference ${band.band} ratio median`,
        match?.ratioMedian,
        band.ratioMedian * FLOORS.referenceThirdMedian,
      );
    }
    if (now.softTileFraction > base.softTileFraction + FLOORS.softTileFractionSlack) {
      failures.push(
        `soft tile fraction ${now.softTileFraction.toFixed(4)} > ${base.softTileFraction.toFixed(4)} + slack`,
      );
    }
    if (now.lowContrastFraction > base.lowContrastFraction + FLOORS.lowContrastFractionSlack) {
      failures.push(
        `low-contrast tile fraction ${now.lowContrastFraction.toFixed(4)} > ${base.lowContrastFraction.toFixed(4)} + slack`,
      );
    }
  } else if (baseline.reference && !current.reference) {
    failures.push('reference metrics are missing although the baseline has them');
  }
  atLeast(
    'self sharpness median',
    current.self.sharpnessMedian,
    baseline.self.sharpnessMedian * FLOORS.selfSharpnessMedian,
  );
  atLeast('self sharpness p10', current.self.sharpnessP10, baseline.self.sharpnessP10 * FLOORS.selfSharpnessP10);
}

function baselineKey(entry) {
  // Explicit publication framing has different composition and reference
  // sampling from the complete source union. Historical entries retain their
  // source-union key, including every existing NEF baseline and metric floor.
  return `${entry.dataset}|${entry.subset ?? ''}|${entry.scale}|${entry.previewOnly}|${entry.publicationCropMode ?? 'source-union'}`;
}

function nativeSourceOwnershipVerified(report, inputs) {
  const native = report?.quality_gate?.legacy_native_evidence;
  const covered = report?.composition?.source_covered_pixels;
  return Boolean(
    native?.unresolved_pixel_count === 0 &&
    native.sources?.length === inputs.length &&
    new Set(native.sources.map((source) => source.owner)).size === inputs.length &&
    native.sources.every(
      (source) => Number.isInteger(source.owner) && source.owner > 0 && inputs.includes(source.path),
    ) &&
    Number.isSafeInteger(covered) &&
    covered > 0 &&
    report.composition.source_owned_pixels === covered,
  );
}

function readBaselines() {
  return readJson(baselinePath) ?? { schemaVersion: 1, baselines: [] };
}

// Only sanitized counts, sizes, digests and metric summaries are recorded;
// logs, reports, previews and absolute temporary paths stay out of the tree.
function recordBaseline(summary) {
  const baselines = readBaselines();
  const commit = spawnSync('git', ['rev-parse', '--short', 'HEAD'], { cwd: repoRoot, encoding: 'utf8' });
  const commitSha = commit.status === 0 && typeof commit.stdout === 'string' ? commit.stdout.trim() : '';
  const entry = {
    ...summary,
    recordedAt: new Date().toISOString().slice(0, 10),
    commit: commitSha || null,
  };
  delete entry.elapsedSeconds;
  delete entry.stitchSeconds;
  baselines.baselines = baselines.baselines.filter((candidate) => baselineKey(candidate) !== baselineKey(entry));
  baselines.baselines.push(entry);
  baselines.baselines.sort((left, right) => baselineKey(left).localeCompare(baselineKey(right)));
  fs.writeFileSync(baselinePath, `${JSON.stringify(baselines, null, 2)}\n`);
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.recordSummary) {
    const recorded = readJson(options.recordSummary);
    if (!recorded?.summary) throw new Error(`${options.recordSummary} is not a regression summary`);
    if (recorded.failures.length > 0) throw new Error('a failed run cannot become a baseline');
    if (recorded.summary.nativeAcceptance?.startsWith('rejected:')) {
      throw new Error('a native-rejected run cannot become a baseline');
    }
    if (!recorded.summary.previewOnly && recorded.summary.artifactContract !== 'pass') {
      throw new Error('an unverified export cannot become a baseline');
    }
    recordBaseline(recorded.summary);
    console.log(`focus-stack-regression: recorded ${recorded.runId} in ${path.relative(repoRoot, baselinePath)}`);
    return;
  }
  const dataset = manifest.datasets.find((candidate) => candidate.id === options.dataset);
  if (!dataset) throw new Error(`unknown dataset ${options.dataset}`);
  const root = path.resolve(process.env[manifest.rootEnvironment] ?? manifest.defaultRoot);
  const { directory, paths } = datasetInputs(dataset, root);
  if (paths.length !== dataset.expectedSourceCount) {
    throw new Error(`${dataset.id}: expected ${dataset.expectedSourceCount} inputs, found ${paths.length}`);
  }
  let limit = options.limit;
  let subsetStart = 0;
  let subsetId = null;
  if (options.subset) {
    const subset = (dataset.regressionSubsets ?? []).find((candidate) => candidate.id === options.subset);
    if (!subset) throw new Error(`${dataset.id}: unknown subset ${options.subset}`);
    subsetId = subset.id;
    subsetStart = Number.isInteger(subset.start) ? subset.start : 0;
    limit = Number.isInteger(subset.count) ? subset.count : subset.first;
  } else if (limit !== undefined) {
    subsetId = `first-${limit}`;
  }
  const selectedPaths = limit === undefined ? paths : paths.slice(subsetStart, subsetStart + limit);
  if (limit !== undefined && selectedPaths.length !== limit) {
    throw new Error(
      `${dataset.id}: subset ${subsetId ?? `first-${limit}`} selected ${selectedPaths.length} inputs, expected ${limit}`,
    );
  }
  const inputs = [...selectedPaths];
  // `inputOrder: "reverse"` passes the photos the way a selection made from
  // the last photo up does; the stack must not depend on the order.
  if (dataset.inputOrder === 'reverse') inputs.reverse();
  // Task 22 determinism matrix: permute the import order of the same selected
  // inputs (`reverse` or `shuffle:<seed>`); requirement 14.6 says the output
  // must not change.
  const inputOrderOverride = process.env.RAW_EDITOR_STACK_TEST_INPUT_ORDER?.trim() || null;
  if (inputOrderOverride) applyInputOrderOverride(inputs, inputOrderOverride);
  // Photos the stack is expected to leave out by itself (exports among the
  // RAWs, frames that align with nothing or were shot obliquely), by name.
  const expectedSkipped = new Set(limit ? [] : (dataset.expectedSkipped ?? []));
  const expectedSoftSkipped = new Set(limit ? [] : (dataset.expectedSoftSkipped ?? []));
  const hasExpectedSoftSkipped = !limit && Array.isArray(dataset.expectedSoftSkipped);
  const scaleTag = `s${String(options.scale).replace('.', 'p')}`;
  const runPrefix = subsetId?.startsWith(dataset.id) ? [subsetId] : [dataset.id, subsetId];
  const runId = [...runPrefix, scaleTag, options.label].filter(Boolean).join('-');
  fs.mkdirSync(options.outDir, { recursive: true });
  if (path.resolve(options.outDir).startsWith(path.resolve(root))) {
    throw new Error('the output directory must be outside the dataset root');
  }
  const outputPath = path.join(options.outDir, `${runId}.tiff`);
  const reportDir = path.join(options.outDir, `${runId}-stack-reports`);
  const metricsPath = path.join(options.outDir, `${runId}.metrics.json`);
  const logPath = path.join(options.outDir, `${runId}.log`);
  const previewOnly = options.previewOnly || (options.scale < 1 && !options.writeOutput);
  const env = {
    ...process.env,
    CARGO_NET_OFFLINE: 'true',
    RAW_EDITOR_FOCUS_STACK_PATHS: inputs.join(path.delimiter),
    RAW_EDITOR_STACK_ACCEPTANCE_OUTPUT: outputPath,
    RAW_EDITOR_STACK_REPORT_DIR: reportDir,
    RAW_EDITOR_STACK_ACCEPTANCE_CROPS: '1',
    RAW_EDITOR_STACK_ACCEPTANCE_PREVIEW_EDGE: String(PREVIEW_EDGE),
    RAW_EDITOR_STACK_ACCEPTANCE_METRICS: metricsPath,
  };
  delete env.RAW_EDITOR_FOCUS_STACK_REFERENCE_JPEG;
  if (options.scale < 1) env.RAW_EDITOR_STACK_ACCEPTANCE_RENDER_SCALE = String(options.scale);
  else delete env.RAW_EDITOR_STACK_ACCEPTANCE_RENDER_SCALE;
  if (previewOnly) env.RAW_EDITOR_STACK_ACCEPTANCE_PREVIEW_ONLY = '1';
  else delete env.RAW_EDITOR_STACK_ACCEPTANCE_PREVIEW_ONLY;
  if (dataset.referenceOutput) {
    env.RAW_EDITOR_STACK_ACCEPTANCE_METRICS_REFERENCE = path.join(directory, dataset.referenceOutput);
  } else {
    delete env.RAW_EDITOR_STACK_ACCEPTANCE_METRICS_REFERENCE;
  }
  const command = [
    'test',
    '--release',
    '--manifest-path',
    'src-tauri/Cargo.toml',
    '--lib',
    'real_focus_stack_fixture_from_env',
    '--',
    '--ignored',
    '--nocapture',
    '--test-threads=1',
  ];
  console.log(`focus-stack-regression: ${runId}: ${inputs.length} inputs, scale ${options.scale}`);
  console.log(`  log: ${logPath}`);
  if (options.dryRun) {
    console.log(JSON.stringify({ runId, inputs: inputs.length, previewOnly, command }, null, 2));
    return;
  }

  const referenceBefore = referenceState(dataset, directory);
  if (!options.reuseArtifacts) {
    fs.rmSync(reportDir, { recursive: true, force: true });
    fs.rmSync(metricsPath, { force: true });
  }
  const logDescriptor = options.reuseArtifacts ? null : fs.openSync(logPath, 'w');
  const started = Date.now();
  // `--binary` runs a test executable produced by `cargo test --release --no-run`
  // directly, so source edits made while a run is in flight cannot leak into it.
  // `--reuse-artifacts` re-evaluates the log, report and images of the last run.
  const run = options.reuseArtifacts
    ? { status: /test result: ok\. 1 passed/.test(fs.readFileSync(logPath, 'utf8')) ? 0 : 101 }
    : options.binary
      ? spawnSync(
          options.binary,
          command.slice(command.indexOf('real_focus_stack_fixture_from_env')).filter((arg) => arg !== '--'),
          {
            cwd: path.join(repoRoot, 'src-tauri'),
            env,
            stdio: ['ignore', logDescriptor, logDescriptor],
          },
        )
      : spawnSync('cargo', command, {
          cwd: repoRoot,
          env,
          stdio: ['ignore', logDescriptor, logDescriptor],
        });
  if (logDescriptor !== null) fs.closeSync(logDescriptor);
  const elapsedSeconds = (Date.now() - started) / 1000;
  const referenceAfter = referenceState(dataset, directory);
  const log = parseLog(fs.readFileSync(logPath, 'utf8'));
  const metrics = readJson(metricsPath);
  const report = log.reportPath ? readJson(log.reportPath) : null;
  const failures = [];
  const notices = [];
  let sourceContractVerdict = 'pass';

  if (log.nativeRejection) {
    failures.push(`layered native acceptance failed: ${log.nativeRejection}`);
  } else if (run.status !== 0 || !log.passed) {
    const cause = run.error ? `, ${run.error.message}` : run.signal ? `, signal ${run.signal}` : '';
    failures.push(`harness failed (exit ${run.status}${cause}); see ${logPath}`);
  }
  if (!log.result) failures.push('no focus-stack result line in the log');
  if (!metrics) failures.push('acceptance metrics were not written');
  // A configured reference that could not be registered is a measurement gap,
  // never a pass. The native verdict above is still evaluated (2B.4).
  if (metrics?.reference && metrics.reference.status === 'registration_failed') {
    failures.push(`reference registration failed: ${metrics.reference.reason ?? 'no reason recorded'}`);
  }
  const artifactFailures = [];
  if (!previewOnly) {
    if (!fs.existsSync(outputPath) || fs.statSync(outputPath).size === 0) {
      artifactFailures.push('full-resolution TIFF is missing or empty');
    }
    const output = report?.output;
    if (
      !output?.written ||
      output.artifact_validation !== 'pass' ||
      output.format !== 'TIFF' ||
      path.resolve(output.path ?? '') !== outputPath
    ) {
      artifactFailures.push('the Stack_Report has no verified TIFF export at the requested path');
    }
    // Without a result line there is nothing to compare; that failure is
    // reported once above ("no focus-stack result line in the log").
    if (log.result && (output?.width !== log.result.width || output?.height !== log.result.height)) {
      artifactFailures.push('verified TIFF dimensions do not match the rendered result');
    }
    if (output?.bit_depth !== 16 || output?.icc !== 'sRGB') {
      artifactFailures.push('the TIFF export is not verified as 16-bit with the expected sRGB profile');
    }
    if (
      env.RAW_EDITOR_STACK_ACCEPTANCE_COVERAGE_ALPHA &&
      (!output?.alpha_preserved || JSON.stringify(output.tiff_extra_samples) !== '[2]')
    ) {
      artifactFailures.push('the TIFF export lacks verified unassociated coverage alpha (ExtraSamples=[2])');
    }
  }
  failures.push(...artifactFailures);
  const missing = metrics?.inputs?.missing_from_order ?? [];
  const unexpectedMissing = missing.filter((name) => !expectedSkipped.has(name));
  if (unexpectedMissing.length > 0) {
    sourceContractVerdict = 'fail';
    failures.push(`inputs missing from the stitching order: ${unexpectedMissing.join(', ')}`);
  }
  if (metrics) {
    const stitchedAnyway = [...expectedSkipped].filter((name) => !missing.includes(name));
    if (stitchedAnyway.length > 0) {
      sourceContractVerdict = 'fail';
      failures.push(`inputs expected to be left out were stitched: ${stitchedAnyway.join(', ')}`);
    }
  }
  const orderNames = new Set(log.ordered);
  const softSkippedOutsideOrder = [...expectedSoftSkipped].filter((name) => !orderNames.has(name));
  if (softSkippedOutsideOrder.length > 0) {
    sourceContractVerdict = 'fail';
    failures.push(
      `expected soft-skipped inputs missing from the stitching order: ${softSkippedOutsideOrder.join(', ')}`,
    );
  }
  const streamable = inputs.filter((input) => {
    const name = path.basename(input);
    return !expectedSkipped.has(name) && !expectedSoftSkipped.has(name);
  });
  const absent = streamable
    .filter((input) => !log.streamed.has(input) && !log.lending.has(input))
    .map((input) => path.basename(input));
  if (log.streamed.size > 0 && absent.length > 0) {
    sourceContractVerdict = 'fail';
    failures.push(
      `streaming compositor used ${log.streamed.size}/${streamable.length} inputs (${log.lending.size} lending detail only); absent: ${absent.join(', ')}`,
    );
  }
  const sourceContract = {
    expectedSkipped: [...expectedSkipped],
    expectedSoftSkipped: [...expectedSoftSkipped],
    actualSoftSkipped: [...log.softSkipped],
    missingFromOrder: missing,
    absentFromStream: absent,
    ordered: log.ordered.length || metrics?.inputs?.ordered || null,
    orderedNamesSha256: log.ordered.length
      ? crypto
          .createHash('sha256')
          .update(`${log.ordered.join('\n')}\n`, 'utf8')
          .digest('hex')
      : null,
    streamed: log.streamed.size || null,
    verdict: sourceContractVerdict,
  };
  const expectedSoftSkippedSorted = [...expectedSoftSkipped].sort();
  const actualSoftSkippedSorted = [...log.softSkipped].sort();
  if (hasExpectedSoftSkipped && JSON.stringify(expectedSoftSkippedSorted) !== JSON.stringify(actualSoftSkippedSorted)) {
    sourceContractVerdict = 'fail';
    sourceContract.verdict = sourceContractVerdict;
    failures.push(
      `soft-skipped source contract differs: expected ${expectedSoftSkippedSorted.join(', ') || '(none)'}; actual ${actualSoftSkippedSorted.join(', ') || '(none)'}`,
    );
  }
  if (referenceBefore && dataset.referenceSha256) {
    for (const state of [referenceBefore, referenceAfter]) {
      if (state.missing || state.sha256 !== dataset.referenceSha256 || state.bytes !== dataset.referenceBytes) {
        failures.push(`reference ${dataset.referenceOutput} differs from the frozen manifest digest`);
        break;
      }
    }
  } else if (referenceBefore && referenceAfter && referenceBefore.sha256 !== referenceAfter.sha256) {
    failures.push(`reference ${dataset.referenceOutput} changed during the run`);
  }

  const artifactDigest = (filePath) => (fs.existsSync(filePath) ? sha256File(filePath) : null);
  const stem = outputPath.replace(/\.tiff$/, '');
  const digests = {
    preview: artifactDigest(`${stem}.preview.jpg`),
    crops: Object.fromEntries(CROPS.map((name) => [name, artifactDigest(`${stem}.${name}.jpg`)])),
    appJpeg: previewOnly ? null : artifactDigest(`${stem}.app.jpg`),
  };
  const summary = {
    dataset: dataset.id,
    subset: subsetId,
    scale: options.scale,
    previewEdge: PREVIEW_EDGE,
    previewOnly,
    output: log.result,
    inputs: inputs.length,
    ...(inputOrderOverride ? { inputOrderOverride, inputOrder: inputs.map((input) => path.basename(input)) } : {}),
    orderedInputs: metrics?.inputs?.ordered ?? null,
    streamedSources: log.streamed.size || null,
    lendingSources: log.lending.size || null,
    ownershipVerified: log.ownershipVerified || nativeSourceOwnershipVerified(report, inputs),
    publicationCropMode: report?.composition?.publication_crop ? 'framed-artwork' : 'source-union',
    selectedPath: report?.selected_path ?? null,
    stationCount: report?.grouping?.station_count ?? null,
    qualityGate: report?.quality_gate?.verdict ?? null,
    // What the image-stack dialog does with the result: `rejected` shows an
    // error instead of the image, whatever the harness wrote.
    outcome: report?.degradation?.result ?? null,
    toneStatus: report?.tone?.status ?? null,
    nativeAcceptance: log.nativeRejection
      ? `rejected: ${log.nativeRejection}`
      : log.passed && run.status === 0
        ? 'passed-or-not-applicable'
        : 'harness-failed',
    artifactContract: previewOnly ? 'not-run-preview' : artifactFailures.length === 0 ? 'pass' : 'fail',
    verifiedExport: report?.output ?? null,
    stitchSeconds: log.stitchSeconds,
    elapsedSeconds,
    digests,
    metrics: metricSummary(metrics),
    sourceContract,
  };
  // Keep the historical fields above for baseline compatibility, while
  // exposing one machine-readable acceptance state for all new reports.
  summary.acceptanceState = previewOnly
    ? 'preview_only'
    : summary.outcome === 'rejected' || !log.passed || run.status !== 0 || summary.artifactContract !== 'pass'
      ? 'rejected'
      : summary.outcome === 'degraded'
        ? 'degraded'
        : 'accepted';

  const baselines = readBaselines();
  const baseline = baselines.baselines.find((entry) => baselineKey(entry) === baselineKey(summary));
  if (summary.outcome === 'rejected' && baseline?.outcome !== 'rejected') {
    failures.push('the image-stack dialog rejects this result (Stack_Report degradation.result is rejected)');
  }
  let verdict = 'no-baseline';
  // Deviations from the recorded baseline. `--rebaseline` accepts them for an
  // intended, visually reviewed behavior change; hard failures above still block.
  const baselineFailures = [];
  if (baseline) {
    if (baseline.ownershipVerified && !summary.ownershipVerified) {
      baselineFailures.push('per-pixel source ownership verification disappeared');
    }
    if (baseline.streamedSources && summary.streamedSources !== baseline.streamedSources) {
      baselineFailures.push(`streamed sources ${summary.streamedSources} != baseline ${baseline.streamedSources}`);
    }
    const identical =
      digests.preview === baseline.digests.preview &&
      CROPS.every((name) => digests.crops[name] === baseline.digests.crops[name]) &&
      (summary.previewOnly || digests.appJpeg === baseline.digests.appJpeg);
    if (identical) {
      verdict = 'identical';
    } else {
      verdict = 'changed';
      if (summary.output?.width !== baseline.output?.width || summary.output?.height !== baseline.output?.height) {
        notices.push(
          `output size changed: ${summary.output?.width}x${summary.output?.height} (baseline ${baseline.output.width}x${baseline.output.height})`,
        );
      }
      compareFloors(summary.metrics, baseline.metrics, baselineFailures);
      notices.push('output changed; sharpness floors were applied — inspect the preview and crops visually');
    }
  }
  if (options.rebaseline) {
    notices.push(...baselineFailures.map((failure) => `accepted by --rebaseline: ${failure}`));
  } else {
    failures.push(...baselineFailures);
  }
  if ((options.updateBaseline || options.rebaseline) && failures.length === 0) {
    recordBaseline(summary);
    notices.push(`baseline recorded in ${path.relative(repoRoot, baselinePath)}`);
  }
  if (failures.length > 0) verdict = 'failed';

  const result = { runId, verdict, failures, notices, summary, logPath };
  fs.writeFileSync(path.join(options.outDir, `${runId}.summary.json`), `${JSON.stringify(result, null, 2)}\n`);
  console.log(
    JSON.stringify(
      {
        runId,
        verdict,
        failures,
        notices,
        output: summary.output,
        inputs: summary.inputs,
        streamedSources: summary.streamedSources,
        metrics: summary.metrics,
      },
      null,
      2,
    ),
  );
  if (failures.length > 0) process.exitCode = 1;
}

try {
  main();
} catch (error) {
  console.error(`focus-stack-regression: ${error.message}`);
  process.exitCode = 1;
}
