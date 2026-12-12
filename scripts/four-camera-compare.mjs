/** Build a local, offline viewer from two four-camera-report.py runs. */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (!process.argv[2]) throw new Error('Usage: node scripts/four-camera-compare.mjs <baseline-directory>');
const out = path.resolve(process.argv[2]);
const read = (name) => JSON.parse(fs.readFileSync(path.join(out, name), 'utf8'));
const original = read('metrics.json');
const trial = new Map(read('trial/metrics.json').map((row) => [row.id, row]));
const a = read('run.json');
const b = read('trial/run.json');
const crossBuild = a.binarySha256 !== b.binarySha256;
if ((crossBuild && process.argv[3] !== '--verify-recheck') || a.space !== b.space || a.depth !== b.depth) {
  throw new Error('For this comparison both runs must use the same binary, space and bit depth.');
}
if (original.length !== trial.size || new Set(original.map((x) => x.id)).size !== original.length) {
  throw new Error('Different sample sets');
}
const rows = original.map((base) => {
  const test = trial.get(base.id);
  if (
    !test ||
    base.width !== test.width ||
    base.height !== test.height ||
    base.cameraMean !== test.cameraMean ||
    !/^[A-Za-z0-9_-]+$/.test(base.id)
  ) {
    throw new Error('Mismatched comparison: ' + base.id);
  }
  const sidecar = 'tiff/' + base.id + '.json';
  if (read(sidecar).source !== read('trial/' + sidecar).source) throw new Error('Different RAW input: ' + base.id);
  for (const prefix of [
    'pairs/' + base.id + '-camera',
    'pairs/' + base.id + '-editor',
    'trial/pairs/' + base.id + '-editor',
  ]) {
    for (const ext of ['.jpg', '-detail.png']) fs.accessSync(path.join(out, prefix + ext));
  }
  return { base, test };
});
// A previous baseline may only be reused after the current build reproduces
// the reference TIFF byte-for-byte on a control subset spanning all bodies.
let rechecked = 0;
if (crossBuild) {
  const control = read('recheck/run.json');
  if (
    control.binarySha256 !== b.binarySha256 ||
    control.space !== a.space ||
    control.depth !== a.depth ||
    JSON.stringify(control.settings) !== JSON.stringify(a.settings)
  )
    throw new Error('Invalid baseline control configuration');
  const cameras = new Set(original.map((r) => r.camera));
  for (const row of original) {
    const receipt = 'tiff/' + row.id + '.json';
    if (!fs.existsSync(path.join(out, 'recheck', receipt))) continue;
    const current = read('recheck/' + receipt);
    const reference = read(receipt);
    if (!current.output || current.source !== reference.source || current.output !== reference.output)
      throw new Error('Baseline recheck mismatch: ' + row.id);
    cameras.delete(row.camera);
    rechecked++;
  }
  if (cameras.size) throw new Error('Missing baseline controls: ' + [...cameras].join(', '));
}
if (fs.existsSync(path.join(out, 'detail.json'))) {
  const details = new Map(read('detail.json').map((data) => [data.id, data]));
  for (const row of rows) {
    const stats = details.get(row.base.id);
    if (!stats || stats.iso !== row.base.iso) throw new Error('Mismatched crop statistics: ' + row.base.id);
    row.detail = stats;
  }
}
const settings = [a.settings, b.settings];
if (fs.existsSync(path.join(out, 'nr/metrics.json'))) {
  const nr = read('nr/run.json');
  const { colorNoiseReduction, ...other } = nr.settings;
  if (
    nr.binarySha256 !== b.binarySha256 ||
    JSON.stringify(other) !== JSON.stringify(b.settings) ||
    nr.space !== b.space ||
    !Number.isFinite(colorNoiseReduction)
  )
    throw new Error('Inconsistent noise test');
  settings.push(nr.settings);
  for (const sample of read('nr/metrics.json')) {
    const row = rows.find(({ base }) => base.id === sample.id);
    if (!row || read('nr/tiff/' + sample.id + '.json').source !== read('tiff/' + sample.id + '.json').source)
      throw new Error('Unmatched noise sample');
    for (const ext of ['.jpg', '-detail.png']) fs.accessSync(path.join(out, 'nr/pairs/' + sample.id + '-editor' + ext));
    row.nr = sample;
  }
}
const data = JSON.stringify({ rows, settings, rechecked }).replaceAll('<', '\\u003c');
const template = fs.readFileSync(fileURLToPath(new URL('./four-camera-viewer.html', import.meta.url)), 'utf8');
const dest = path.join(out, 'report.html');
const marker = /\/\*REPORT_DATA\*\/\s*null/;
if (!marker.test(template)) throw new Error('Missing viewer data marker');
fs.writeFileSync(
  dest,
  template.replace(marker, () => data),
);
console.log(dest);
