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
  matchesRawDefaults,
  matchesRawRecipe,
  CAMERA_RAW_ADJUSTMENT_SECTIONS,
} = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`);

test('fresh images start at V26 with no user exposure offset', () => {
  for (const settings of [
    null,
    {},
    { rating: 3 },
    { showClipping: true },
    { clippingWarnings: {} },
    INITIAL_ADJUSTMENTS,
  ]) {
    const loaded = load(settings);
    assert.equal(loaded.processVersion, 26);
    assert.equal(loaded.exposure, 0);
    assert.equal(loaded.toneMapper, 'basic');
    assert.equal(loaded.cameraProfile, 'standard');
    assert.equal(load(JSON.parse(JSON.stringify(loaded))).processVersion, 26);
  }
  assert.ok(CAMERA_RAW_ADJUSTMENT_SECTIONS.calibration.includes('processVersion'));
});

test('saved edits retain their rendering version and exposure after reopening', () => {
  const versions = Array.from({ length: 27 }, (_, index) => index + 1);
  for (const version of [...versions, undefined, null, 0, 19.5, 28, '5', '17', '18', '19', '20']) {
    const input = { processVersion: version, exposure: -0.6 };
    const loaded = load(JSON.parse(JSON.stringify(input)));
    const expected = versions.includes(version) ? version : 2;
    assert.equal(loaded.processVersion, expected);
    assert.equal(load(loaded).processVersion, expected);
    assert.equal(loaded.exposure, input.exposure);
  }
});

test('DCP style remains separate from the input calibration and the editor look', () => {
  assert.equal(load({}).dcpStyle, 'calibration');
  assert.equal(load({ processVersion: 15, dcpStyle: 'false' }).dcpStyle, 'calibration');
  for (const processVersion of [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27])
    for (const dcpProfilePath of [null, '', '/profiles/Test.DCP']) {
      for (const dcpStyle of ['calibration', 'look', 'full']) {
        const value = load({ processVersion, dcpProfilePath, dcpStyle, cameraProfile: 'portrait' });
        const saved = load(JSON.parse(JSON.stringify(value)));
        assert.equal(saved.processVersion, processVersion);
        assert.equal(saved.dcpProfilePath, dcpProfilePath);
        assert.equal(saved.dcpStyle, dcpStyle);
        assert.equal(saved.cameraProfile, 'portrait');
      }
    }
});

test('distinct RAW pipelines including V27 require a fresh decode with or without DCP', () => {
  const versions = [16, 17, 18, 19, 20, 22, 23, 24, 25, 26, 27];
  for (const path of [null, '', '/profiles/Test.dcp']) {
    for (const version of versions) {
      const image = { loadedSensorProcessing: version, loadedDcpProfilePath: path, loadedDcpStyle: 'look' };
      const settings = load({ processVersion: version, dcpProfilePath: path, dcpStyle: 'look' });
      for (const processVersion of versions)
        assert.equal(matchesRawRecipe(image, { ...settings, processVersion }), version === processVersion);
      assert.equal(matchesRawRecipe(image, { ...settings, dcpStyle: 'full' }), false);
      assert.equal(matchesRawRecipe(image, { ...settings, dcpProfilePath: '/profiles/Other.dcp' }), false);
      assert.equal(matchesRawRecipe(image, { ...settings, exposure: 0.8 }), true);
    }
  }
  assert.equal(matchesRawRecipe({}, load({ processVersion: 4 })), true);
  assert.equal(matchesRawRecipe({}, load({})), false);
});

test('effective global RAW changes invalidate only the affected decodes', () => {
  const old = { dcpProfilePath: 'one.dcp' };
  const next = { dcpProfilePath: 'two.dcp' };
  assert.equal(matchesRawDefaults(old, next, null), false);
  assert.equal(matchesRawDefaults(old, {}, undefined), false);
  assert.equal(matchesRawDefaults(old, next, ''), true);
  assert.equal(matchesRawDefaults(old, next, 'local.dcp'), true);
  assert.equal(matchesRawDefaults({}, { rawPreprocessingSharpening: Math.fround(0.35) }, null), true);
  for (const change of [
    { rawPreprocessingColorNr: 0 },
    { rawPreprocessingSharpening: 0 },
    { rawHighlightCompression: 2 },
    { linearRawMode: 'gamma' },
  ])
    assert.equal(matchesRawDefaults({}, change, 'local.dcp'), false);
});

test('new V26 photos and V21 rollback never reuse each other’s decoded buffer', () => {
  const fresh = load({});
  const rollback = load({ ...fresh, processVersion: 21 });
  const oldImage = { loadedSensorProcessing: 19, loadedDcpStyle: 'calibration' };
  const newImage = { ...oldImage, loadedSensorProcessing: 26 };
  assert.equal(matchesRawRecipe(oldImage, fresh), false);
  assert.equal(matchesRawRecipe(newImage, fresh), true);
  assert.equal(matchesRawRecipe(oldImage, rollback), true);
  assert.equal(matchesRawRecipe(newImage, rollback), false);
});

test('V21 shares the V19 sensor buffer with the same DCP and style', () => {
  for (const path of [null, 'camera.dcp']) {
    const image = { loadedSensorProcessing: 19, loadedDcpProfilePath: path, loadedDcpStyle: 'look' };
    const settings = load({ processVersion: 21, dcpProfilePath: path, dcpStyle: 'look' });
    assert.equal(matchesRawRecipe(image, settings), true);
    assert.equal(matchesRawRecipe({ ...image, loadedSensorProcessing: 20 }, settings), false);
    assert.equal(matchesRawRecipe({ ...image, loadedSensorProcessing: 22 }, settings), false);
  }
});
