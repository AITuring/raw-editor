import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';

const { outputFiles } = await build({
  entryPoints: ['src/utils/adjustments.ts'],
  bundle: true,
  format: 'esm',
  write: false,
});
const {
  INITIAL_ADJUSTMENTS,
  normalizeLoadedAdjustments: load,
  CAMERA_RAW_ADJUSTMENT_SECTIONS,
} = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`);

test('fresh images start at V12 with no user exposure offset', () => {
  for (const settings of [null, {}, { rating: 3 }, { showClipping: true }, INITIAL_ADJUSTMENTS]) {
    const loaded = load(settings);
    assert.equal(loaded.processVersion, 12);
    assert.equal(loaded.exposure, 0);
    assert.equal(loaded.toneMapper, 'basic');
    assert.equal(loaded.cameraProfile, 'standard');
    assert.equal(load(JSON.parse(JSON.stringify(loaded))).processVersion, 12);
  }
  assert.ok(CAMERA_RAW_ADJUSTMENT_SECTIONS.calibration.includes('processVersion'));
});

test('saved edits retain their rendering version and exposure after reopening', () => {
  for (const version of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, undefined, 0, 13, '5']) {
    const input = { processVersion: version, exposure: -0.6 };
    const loaded = load(JSON.parse(JSON.stringify(input)));
    const expected = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].includes(version) ? version : 2;
    assert.equal(loaded.processVersion, expected);
    assert.equal(load(loaded).processVersion, expected);
    assert.equal(loaded.exposure, input.exposure);
  }
});
