import { useEditorStore } from '../../src/store/useEditorStore';
import { useLibraryStore } from '../../src/store/useLibraryStore';
import { useProcessStore } from '../../src/store/useProcessStore';
import { useSettingsStore } from '../../src/store/useSettingsStore';
import i18n from '../../src/i18n';

const patch = { exposure: 0.75, contrast: 14, tint: 6, temperature: 8, shadows: 17 };
const state = () => useProcessStore.getState().exportState;
const store = () => useSettingsStore.getState();
const panel = '.app-modal-backdrop .ui-panel-root';
const action = () => document.querySelector(panel + ' .ui-panel-footer button');
const close = () => document.querySelector('.app-modal-backdrop .library-context-close');

export async function testDelivery({
  paths,
  active,
  delivery,
  formatsOnly,
  syncOnly,
  report,
  sleep,
  waitFor,
  button,
  message,
}) {
  const n = paths.length;
  await report('reference', { index: paths.indexOf(active) });
  store().setAppSettings({
    ...store().appSettings,
    copyPasteSettings: {
      ...store().appSettings.copyPasteSettings,
      autoSync: false,
      mode: 'replace',
      includedAdjustments: Object.keys(patch),
    },
  });
  for (const modifier of ['metaKey', 'ctrlKey']) {
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'a', code: 'KeyA', [modifier]: true, bubbles: true, cancelable: true }),
    );
    await sleep(120);
    if (useLibraryStore.getState().multiSelectedPaths.length === n) break;
  }
  const selected = useLibraryStore.getState().multiSelectedPaths;
  if (selected.length !== n || !paths.every((path) => selected.includes(path)))
    throw new Error('Select all failed: ' + selected.length);
  const editor = useEditorStore.getState();
  editor.setEditor({ adjustments: { ...editor.adjustments, processVersion: 21, ...patch } });
  const dock = await waitFor(() =>
    [...document.querySelectorAll('.editor-dock-popover-trigger button')].find(
      (el) => el.getAttribute('aria-label') === i18n.t('ui.bottomBar.adjustmentSettings'),
    ),
  );
  dock.click();
  const sync = await button('.editor-dock-menu-item', i18n.t('ui.bottomBar.syncSettings') + ' (' + (n - 1) + ')');
  const start = performance.now();
  sync.click();
  const success = i18n.t('ui.bottomBar.syncSuccess', { total: n - 1 });
  await waitFor(() => message().includes(success), 30000);
  const ms = Math.round(performance.now() - start);
  await report('synced', { n, ms, message: message() });
  if (syncOnly) return report('done');

  async function batch(name, fileFormat, bitDepth, colorSpace, subset, expected = 'success') {
    const settings = store().appSettings;
    const preset = {
      ...settings.exportPresets[0],
      id: '__last_used__',
      name: '__last_used__',
      fileFormat,
      bitDepth,
      colorSpace,
      jpegQuality: 91,
      enableResize: true,
      resizeMode: 'longEdge',
      resizeValue: 1280,
      dontEnlarge: true,
      keepMetadata: true,
      preserveFolders: false,
      stripGps: true,
      filenameTemplate: '{original_filename}',
      enableWatermark: false,
    };
    store().setAppSettings({
      ...settings,
      exportPresets: [preset, ...settings.exportPresets.filter((p) => p.id !== preset.id)],
    });
    useLibraryStore.getState().setLibrary({ multiSelectedPaths: subset });
    await sleep(120);
    const open = document.querySelector('.editor-dock-export');
    if (!open?.getAttribute('aria-label')?.includes('(' + subset.length + ')'))
      throw new Error('Wrong selection ' + open?.outerHTML);
    open.click();
    const submit = await waitFor(action, 5000);
    await sleep(200);
    let picked = false;
    window.__chooseTestFolder = async ({ directory }) => {
      if (!directory || picked) throw new Error('Unexpected destination');
      picked = true;
      return delivery + '/' + name;
    };
    const started = performance.now();
    await report('exporting', { name, count: subset.length, fileFormat, bitDepth, colorSpace });
    submit.click();
    await waitFor(() => picked && ['exporting', 'error'].includes(state().status), 15000);
    let last = 0;
    let cancelled = false;
    while (['exporting', 'cancelling'].includes(state().status)) {
      const { current, total } = state().progress;
      if (total !== subset.length) throw new Error('Wrong export count ' + total);
      if (current > last) {
        last = current;
        await report('progress', { name, current, total });
        if (expected === 'cancelled' && !cancelled) {
          action().click();
          cancelled = true;
        }
      }
      if (performance.now() - started > 1800000) throw new Error('Export stalled');
      await sleep(75);
    }
    const { status, errorMessage, progress } = state();
    if (status !== expected || (status === 'success' && progress.current !== subset.length))
      throw new Error(JSON.stringify(state()));
    await report('exported', { name, status, errorMessage, ms: Math.round(performance.now() - started) });
    await waitFor(() => close() && !close().disabled);
    close().click();
    await waitFor(() => !action());
  }

  const pair = [active, paths.find((path) => path !== active)];
  if (!formatsOnly) {
    await batch('all', 'jpeg', 8, 'srgb', selected);
    await batch('cancel', 'jpeg', 8, 'srgb', selected, 'cancelled');
    await batch('readonly', 'jpeg', 8, 'srgb', pair, 'error');
    await batch('retry', 'jpeg', 8, 'srgb', pair);
  }
  for (const [format, depth, space] of [
    ['webp', 8, 'rec2020'],
    ['jxl', 8, 'srgb'],
    ['png', 8, 'display-p3'],
    ['png', 16, 'rec2020'],
    ['tiff', 8, 'srgb'],
    ['tiff', 16, 'display-p3'],
  ])
    await batch(format + depth, format, depth, space, pair);
  await report('done');
}
