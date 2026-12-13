import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';

const { outputFiles } = await build({
  stdin: {
    contents: `export * from './src/utils/processUnits';
      export * from './src/utils/whiteBalance';
      export * from './src/utils/autoBatch';`,
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: 'esm',
  write: false,
});
const {
  convertProcessUnits,
  exposureFromEV,
  exposureInEV,
  relativeTemperatureToKelvin,
  kelvinToRelativeTemperature,
  processAutoBatch,
  unfinished,
} = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`);

test('version changes preserve exposure and warmth in both global and local edits', () => {
  const recipe = { exposure: 0.8, temperature: 40, masks: [{ adjustments: { exposure: -1.6, temperature: -5 } }] };
  const converted = convertProcessUnits(recipe, 19, 21);
  assert.equal(recipe.exposure, 0.8);
  assert.equal(converted.exposure, 1);
  assert.equal(converted.masks[0].adjustments.exposure, -2);
  assert.ok(converted.temperature > 75);
  assert.deepEqual(convertProcessUnits(converted, 21, 19), recipe);
  assert.deepEqual(convertProcessUnits(converted, 21, 26), converted);
  assert.deepEqual(convertProcessUnits(converted, 26, 21), converted);
  assert.equal(convertProcessUnits({ exposure: 5, temperature: 90 }, 20, 21).temperature, 100);
  assert.equal(exposureFromEV(exposureInEV(-5, 20), 21), -5);
  assert.equal(exposureFromEV(1, 19), 0.8);
});

test('V21 presets and the full slider round trip across shot temperatures', () => {
  for (const shot of [3025, 5500, 9000]) {
    let previous = 0;
    for (let t = -100; t <= 100; t++) {
      const k = relativeTemperatureToKelvin(t, shot, 21);
      assert.ok(k > previous);
      previous = k;
      assert.ok(Math.abs(kelvinToRelativeTemperature(k, shot, 21) - t) < 1e-8);
    }
    for (const k of [2000, 2850, 3200, 5000, 5500, 6000, 6500, 7500, 50000]) {
      assert.ok(Math.abs(relativeTemperatureToKelvin(kelvinToRelativeTemperature(k, shot, 21), shot, 21) - k) < 1e-6);
    }
    assert.equal(relativeTemperatureToKelvin(55, shot, 19), relativeTemperatureToKelvin(55, shot));
  }
});

test('50 unique photos resume only failed and unstarted work after cancellation', async () => {
  const paths = Array.from({ length: 50 }, (_, n) => 'photo-' + n);
  let calls = 0;
  const saved = new Set();
  const save = async (path) => {
    assert.equal(saved.has(path), false);
    saved.add(path);
    return { saved: [path], failed: [] };
  };
  let checkpoint;
  const first = await processAutoBatch(
    [...paths, paths[1]],
    async (path) => {
      calls++;
      if (calls === 2) return { saved: [], failed: [[path, 'DCP']] };
      if (calls === 4) throw new Error('disk full');
      if (calls === 6) return { saved: ['wrong'], failed: [] };
      return save(path);
    },
    () => calls === 20,
    (state) => {
      assert.equal(state.saved, saved.size);
      assert.equal(state.saved + state.failed.length + state.remaining.length, 50);
      checkpoint = JSON.stringify(unfinished(state));
    },
  );
  assert.equal(first.saved, 17);
  assert.equal(first.failed.length, 3);
  assert.equal(first.remaining.length, 30);
  assert.deepEqual(JSON.parse(checkpoint), [paths[1], paths[3], paths[5], ...paths.slice(20)]);
  const retry = await processAutoBatch(
    JSON.parse(checkpoint),
    save,
    () => false,
    () => {},
  );
  assert.equal(retry.saved, 33);
  assert.deepEqual(unfinished(retry), []);
  assert.equal(saved.size, 50);
});

test('batch controls checkpoint an in-flight write and offer explicit recovery on restart', async () => {
  // Bundle the actual controller with just the desktop/UI ports replaced.
  const bundle = await build({
    entryPoints: ['src/hooks/autoBatch.tsx'],
    bundle: true,
    format: 'cjs',
    platform: 'node',
    jsx: 'automatic',
    write: false,
    plugins: [
      {
        name: 'desktop-ports',
        setup(builder) {
          builder.onResolve({ filter: /.*/ }, (args) => {
            if (args.kind === 'entry-point' || args.path === '../utils/autoBatch') return;
            return { path: args.path, external: true };
          });
        },
      },
    ],
  });
  const files = ['a', 'b', 'c', 'd'];
  const cache = new Set(files);
  const writes = [];
  const batchIds = new Set();
  const storage = new Map();
  const local = {
    setItem: (key, v) => storage.set(key, v),
    getItem: (key) => storage.get(key),
    removeItem: (key) => storage.delete(key),
  };
  let toast;
  const editor = {
    selectedImage: { path: 'a' },
    adjustments: {},
    resetHistory: (value) => {
      editor.adjustments = value;
    },
  };
  const jsx = (type, props) => ({ type, props });
  const press = (label) =>
    toast.content.props.children.find((child) => child?.props?.children === label).props.onClick();
  const port = {
    default: { t: (key, values) => (key.endsWith('autoBatchProgress') ? values : key) },
    __esModule: true,
    jsx,
    jsxs: jsx,
    debouncedSave: { flush() {} },
    debouncedSetHistory: { flush() {} },
    getPendingImageSave: () => undefined,
    useEditorStore: { getState: () => editor },
    useLibraryStore: { getState: () => ({}) },
    normalizeLoadedAdjustments: (value) => value,
    Invokes: { LoadMetadata: 'read', ApplyAutoAdjustmentsToPaths: 'apply' },
    queueBatchEdit: (task) => task(),
    message: new Proxy(
      {},
      {
        get: (_, type) => (opts) => {
          toast = { type, ...opts };
        },
      },
    ),
    globalImageCache: cache,
    async invoke(cmd, args) {
      if (cmd === 'read') return { adjustments: { exposure: 0.75 } };
      const [path] = args.paths;
      writes.push(path);
      batchIds.add(args.batchId);
      if (writes.length === 2) return { failed: [[path, 'read-only']], saved: [] };
      if (writes.length === 3) {
        press('contextMenus.editor.cancel');
        assert.deepEqual(JSON.parse([...storage.values()][0]).paths, ['b', 'c', 'd']);
      }
      return { saved: [path], failed: [] };
    },
  };
  function start() {
    const instance = {};
    new Function('module', 'require', 'localStorage', bundle.outputFiles[0].text)(instance, () => port, local);
    return instance.exports;
  }
  await start().runAutoBatch(files);
  assert.equal(toast.type, 'warning');
  assert.deepEqual(editor.adjustments, { exposure: 0.75 });
  assert.deepEqual([...cache], ['b', 'd']);
  assert.deepEqual(JSON.parse([...storage.values()][0]).paths, ['b', 'd']);
  const stored = JSON.parse([...storage.values()][0]);
  assert.equal(stored.total, 4);
  assert.match(stored.id, /^[0-9a-f-]{36}$/);
  start().offerPendingAutoBatch();
  assert.deepEqual(writes, ['a', 'b', 'c']);
  press('library.actions.retry');
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(writes, ['a', 'b', 'c', 'b', 'd']);
  assert.equal(toast.type, 'success');
  assert.deepEqual(toast.content, { saved: 4, total: 4, remaining: 0, failed: 0 });
  assert.equal(storage.size, 0);
  assert.equal(cache.size, 0);
  assert.deepEqual([...batchIds], [stored.id]);
  await start().runAutoBatch(['a']);
  assert.equal(batchIds.size, 2);

  storage.set('raw-editor.autoBatch.v1', JSON.stringify(['legacy']));
  start().offerPendingAutoBatch();
  assert.equal(toast.type, 'warning');
  press('library.actions.retry');
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(writes.at(-1), 'legacy');
  assert.equal(batchIds.size, 3);
});
