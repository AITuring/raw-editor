import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';

const bundle = await build({
  entryPoints: ['src/hooks/useEditorActions.ts'],
  bundle: true,
  format: 'cjs',
  platform: 'node',
  write: false,
  plugins: [
    {
      name: 'desktop-ports',
      setup(builder) {
        builder.onResolve({ filter: /.*/ }, ({ kind, path }) => {
          if (kind === 'entry-point' || path === 'lodash.debounce') return;
          return { path, external: true };
        });
      },
    },
  ],
});

function controller(invoke) {
  const instance = {};
  const ports = {
    __esModule: true,
    default: { t: (key) => key },
    Invokes: { ApplyAdjustmentsToPaths: 'apply', SaveMetadataAndUpdateThumbnail: 'save' },
    message: { error() {} },
    invoke,
  };
  new Function('module', 'require', bundle.outputFiles[0].text)(instance, () => ports);
  return instance.exports;
}

test('export waits only for selected edits and sync does not race a previous save', async () => {
  let resume;
  const barrier = new Promise((resolve) => {
    resume = resolve;
  });
  const calls = [];
  const api = controller(async (cmd, args) => {
    calls.push([cmd, args.paths ?? args.path]);
    if (cmd === 'save') await barrier;
  });
  api.debouncedSave('b', { saturation: 10 });
  api.debouncedSave.flush();
  const sync = api.applyEditsToPaths(['b', 'c', 'b'], { exposure: 1 }, 21);
  const pending = api.waitForExportEdits(['c']).then(() => calls.push('export'));
  await api.waitForExportEdits(['other']);
  assert.deepEqual(calls, [['save', 'b']]);
  resume();
  await Promise.all([pending, sync]);
  assert.deepEqual(calls, [['save', 'b'], ['apply', ['b', 'c']], 'export']);
});

test('an overlapping export observes sync failure even if a later sync succeeds', async () => {
  let calls = 0;
  const api = controller(async () => {
    if (++calls === 1) throw new Error('read-only target');
  });
  const failed = api.applyEditsToPaths(['a'], { exposure: 1 });
  const retry = api.applyEditsToPaths(['a'], { contrast: 3 });
  await Promise.all([
    assert.rejects(failed, /read-only target/),
    assert.rejects(api.waitForExportEdits(['a']), /read-only target/),
    retry,
  ]);
  await api.waitForExportEdits(['a']);
  assert.equal(calls, 2);
});
