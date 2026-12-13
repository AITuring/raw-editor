import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const bundle = await build({
  entryPoints: ['src/components/panel/right/ExportPanel/ExportTiming.tsx'],
  bundle: true,
  format: 'cjs',
  platform: 'node',
  packages: 'external',
  jsx: 'automatic',
  write: false,
});
const instance = {};
new Function('module', 'require', bundle.outputFiles[0].text)(instance, (name) =>
  name === 'react-i18next' ? { useTranslation: () => ({ t: (key) => key, i18n: { language: 'en' } }) } : require(name),
);
const render = (progress) => renderToStaticMarkup(createElement(instance.exports.ExportTiming, { progress }));
const profile = {
  iso: 3200,
  cacheHit: false,
  overlapUs: 16000,
  stagesUs: {
    sourceOpen: 500,
    rawRead: 11500,
    bayer: 50000,
    bayerDenoise: 40000,
    rgbDenoise: 2000,
    chroma: 80000,
    luma: 70000,
    detail: 9000,
    gpuPrepare: 8000,
    gpuRender: 16000,
    output: 16000,
    outputWait: 2000,
    color: 15000,
    other: 1000,
  },
};
const progress = { success: true, profile, elapsedMs: 321 };

test('export panel shows exclusive RAW groups, including the row encoder separately from GPU', () => {
  const html = render(progress);
  assert.match(html, /ISO 3200/);
  assert.match(html, /321 ms/);
  const times = [...html.matchAll(/<dd[^>]*>(\d+) ms<\/dd>/g)].map((m) => Number(m[1]));
  assert.deepEqual(times, [12, 50, 201, 8, 16, 18, 16]);
  assert.equal(
    times.reduce((a, b) => a + b),
    progress.elapsedMs,
  );
});

test('old progress, failures, non-RAW and cached inputs do not report a fresh RAW decode', () => {
  assert.equal(render({}), '');
  assert.equal(render({ ...progress, success: false }), '');
  assert.equal(render({ ...progress, profile: { ...profile, stagesUs: { output: 3000 } } }), '');
  assert.equal(render({ ...progress, profile: { ...profile, cacheHit: true } }), '');
});
