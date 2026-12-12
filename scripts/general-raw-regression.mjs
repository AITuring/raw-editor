#!/usr/bin/env node
/**
 * QA.2: General RAW multi-scene manifest validator and regression runner.
 *
 * Usage:
 *   node scripts/general-raw-regression.mjs --check
 *   RAW_EDITOR_GENERAL_DATASET_DIR=/path/to/raws node scripts/general-raw-regression.mjs [--out dir]
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const manifestPath = path.join(repoRoot, 'tests/acceptance/general-raw-datasets.json');

function sha256File(filePath) {
  const hash = crypto.createHash('sha256');
  hash.update(fs.readFileSync(filePath));
  return hash.digest('hex');
}

function loadAndValidateManifest() {
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  if (manifest.schemaVersion !== 1) {
    throw new Error(`Unsupported manifest schemaVersion: ${manifest.schemaVersion}`);
  }
  if (!Array.isArray(manifest.requiredScenarios) || manifest.requiredScenarios.length < 6) {
    throw new Error('general-raw-datasets.json must declare at least 6 requiredScenarios');
  }
  const ids = new Set();
  for (const entry of manifest.requiredScenarios) {
    if (!entry.id || typeof entry.id !== 'string') {
      throw new Error('Every scenario entry requires a string id');
    }
    if (ids.has(entry.id)) {
      throw new Error(`Duplicate scenario id: ${entry.id}`);
    }
    ids.add(entry.id);
    if (!Array.isArray(entry.checks) || entry.checks.length === 0) {
      throw new Error(`Scenario ${entry.id} must list at least one check id`);
    }
  }
  return manifest;
}

function buildHtmlReport(results, outDir) {
  const rows = results
    .map((r) => {
      const means = r.channelMeans ? r.channelMeans.map((v) => v.toFixed(4)).join(' / ') : 'n/a';
      const clip = typeof r.clippedHighRatio === 'number' ? `${(r.clippedHighRatio * 100).toFixed(2)}%` : 'n/a';
      const imgTag = r.outputFile
        ? `<img src="${path.basename(r.outputFile)}" style="max-width:420px;border-radius:6px;border:1px solid #333;" />`
        : '<em>not rendered</em>';
      return `<tr>
        <td><strong>${r.id}</strong><br/><small>${r.scenario}</small></td>
        <td>${r.status}</td>
        <td>${r.elapsedMs ?? '-'} ms</td>
        <td>${means}</td>
        <td>${clip}</td>
        <td>${imgTag}</td>
      </tr>`;
    })
    .join('\n');

  const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <title>RAW Editor General RAW Regression Report</title>
  <style>
    body { font-family: system-ui, sans-serif; background: #141414; color: #e5e5e5; margin: 24px; }
    table { border-collapse: collapse; width: 100%; }
    th, td { border: 1px solid #2e2e2e; padding: 10px; vertical-align: top; text-align: left; }
    th { background: #1f1f1f; }
  </style>
</head>
<body>
  <h1>General RAW Regression Report</h1>
  <p>Generated at ${new Date().toISOString()}</p>
  <table>
    <thead>
      <tr><th>Scenario</th><th>Status</th><th>Time</th><th>RGB Means</th><th>Clipped High</th><th>Preview</th></tr>
    </thead>
    <tbody>${rows}</tbody>
  </table>
</body>
</html>`;
  fs.writeFileSync(path.join(outDir, 'report.html'), html, 'utf8');
}

function main() {
  const args = process.argv.slice(2);
  const checkOnly = args.includes('--check');
  const outIdx = args.indexOf('--out');
  const outDir =
    outIdx >= 0 && args[outIdx + 1]
      ? path.resolve(args[outIdx + 1])
      : path.join(repoRoot, 'artifacts/general-raw-regression');

  const manifest = loadAndValidateManifest();
  const enrolled = manifest.requiredScenarios.filter((s) => Boolean(s.relativePath));

  if (checkOnly) {
    console.log(
      `Validated general-raw-datasets.json (${manifest.requiredScenarios.length} scenarios, ${enrolled.length} enrolled).`,
    );
    return;
  }

  const datasetDir = process.env[manifest.envDirVar];
  if (!datasetDir) {
    console.log(
      `No ${manifest.envDirVar} set; manifest schema validated (${manifest.requiredScenarios.length} scenarios, ${enrolled.length} enrolled).`,
    );
    return;
  }

  fs.mkdirSync(outDir, { recursive: true });
  const results = [];

  for (const item of manifest.requiredScenarios) {
    if (!item.relativePath) {
      results.push({ id: item.id, scenario: item.scenario, status: 'pending_sample' });
      continue;
    }
    const fullInput = path.join(datasetDir, item.relativePath);
    if (!fs.existsSync(fullInput)) {
      throw new Error(`Missing enrolled sample for ${item.id}: ${fullInput}`);
    }
    if (item.sha256) {
      const actualHash = sha256File(fullInput);
      if (actualHash !== item.sha256) {
        throw new Error(`SHA-256 mismatch for ${item.id}: expected ${item.sha256}, got ${actualHash}`);
      }
    }

    const outJpg = path.join(outDir, `${item.id}.jpg`);
    const binary = process.env.RAW_EDITOR_GENERAL_CLI_BIN;
    const cliArgs = binary
      ? []
      : [
          'run',
          '--manifest-path',
          path.join(repoRoot, 'src-tauri/Cargo.toml'),
          '--bin',
          'raw_editor_cli',
          '--release',
          '--',
        ];
    cliArgs.push('develop', fullInput, outJpg, '--max-edge', '1600');
    if (item.dcpRelativePath) {
      cliArgs.push('--dcp', path.join(datasetDir, item.dcpRelativePath));
    }

    const proc = spawnSync(binary || 'cargo', cliArgs, { encoding: 'utf8' });
    if (proc.status !== 0) {
      throw new Error(`raw_editor_cli failed for ${item.id}:\n${proc.error?.message || proc.stderr}`);
    }
    const metrics = JSON.parse(proc.stdout);
    results.push({
      id: item.id,
      scenario: item.scenario,
      status: 'ok',
      outputFile: outJpg,
      elapsedMs: metrics.elapsedMs,
      channelMeans: metrics.channelMeans,
      clippedHighRatio: metrics.clippedHighRatio,
    });
  }

  fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(results, null, 2) + '\n', 'utf8');
  buildHtmlReport(results, outDir);
  console.log(`General RAW regression complete -> ${path.join(outDir, 'report.html')}`);
}

main();
