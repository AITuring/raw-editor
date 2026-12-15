import { invoke } from '@tauri-apps/api/core';
// Only injected by the isolated desktop acceptance runner. Exercise the real
// library menu, toast buttons, persistent storage, IPC and native file writes.
import { useEditorStore } from '../../src/store/useEditorStore';
import { useLibraryStore } from '../../src/store/useLibraryStore';
import { useSettingsStore } from '../../src/store/useSettingsStore';
import i18n from '../../src/i18n';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const queue = () => JSON.parse(localStorage.getItem('raw-editor.autoBatch.v1') || 'null');
const report = (event, data = {}) => fetch('/event', { method: 'POST', body: JSON.stringify({ event, ...data }) });
const message = () => document.querySelector('.app-message-host')?.innerText ?? '';
async function waitFor(check, ms = 90000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    const value = check();
    if (value) return value;
    await sleep(50);
  }
  throw new Error('Timeout ' + String(check) + ' ' + message() + ' ' + document.body.innerText.slice(0, 350));
}
const button = (selector, label) =>
  waitFor(() => [...document.querySelectorAll(selector)].find((el) => el.innerText.trim() === label));

async function test() {
  const fixture = await (await fetch('/case.json', { cache: 'no-store' })).json();
  const { paths, phase, editor, delivery, formatsOnly, syncOnly, cold } = fixture;
  const n = paths.length;
  await report('boot', { phase, origin: location.origin });
  await waitFor(() => useSettingsStore.getState().appSettings);
  await sleep(700);
  if (fixture.desktopUx) {
    const { testDesktopUx } = await import('./desktop-ux.mjs');
    return testDesktopUx(fixture, { report, waitFor, sleep });
  }
  if (fixture.fullSize) {
    const { testFullSize } = await import('./full-size.mjs');
    return testFullSize(fixture, { report, waitFor, sleep });
  }
  const settings = useSettingsStore.getState().appSettings;
  useSettingsStore
    .getState()
    .setAppSettings({ ...settings, copyPasteSettings: { ...settings.copyPasteSettings, autoSync: !delivery } });
  const retry = () => button('.app-message button', i18n.t('library.actions.retry'));
  if (phase === 'start') {
    if (queue()) throw new Error('Expected a clean profile');
    let exif = {};
    if (delivery && !cold) {
      const loadStart = performance.now();
      // Separately measure library entry, including migration and the normal EXIF cache.
      exif = await invoke('read_exif_for_paths', { paths });
      for (const [index, path] of paths.entries()) {
        const meta = await invoke('load_metadata', { path });
        if (meta.fixtureId !== index || meta.adjustments.exposure != null)
          throw new Error('Unexpected fixture ' + index + ' ' + JSON.stringify(Object.keys(meta)));
      }
      await report('loaded', { exif: Object.keys(exif).length, loadMs: Math.round(performance.now() - loadStart) });
    }
    useLibraryStore.getState().setLibrary({
      imageList: paths.map((path) => ({
        path,
        is_raw: true,
        is_edited: false,
        modified: 0,
        rating: 0,
        tags: [],
        exif: exif[path] ?? null,
        is_virtual_copy: false,
        is_cloud_placeholder: false,
        group_id: null,
      })),
      multiSelectedPaths: delivery ? [paths[0]] : paths,
      libraryActivePath: paths[0],
      isTreeLoading: false,
      isViewLoading: false,
      contentState: { status: 'ready', error: null, totalFiles: n, supportedFiles: n, unreadableEntries: 0 },
    });
    const thumbnail = () =>
      waitFor(() => [...document.querySelectorAll('[data-bench-id="thumbnail"]')].find((el) => el.offsetWidth));
    let tile = await thumbnail();
    if (editor) {
      tile.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true }));
      await waitFor(() => useEditorStore.getState().selectedImage?.isNativeReady);
      const active = useEditorStore.getState().selectedImage.path;
      await sleep(700);
      if (delivery) {
        const { testDelivery } = await import('./delivery.mjs');
        return testDelivery({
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
        });
      }
      const back = await waitFor(() => document.querySelector('[data-bench-id="back-to-library"]'));
      back.click();
      useLibraryStore
        .getState()
        .setLibrary({ multiSelectedPaths: [active, ...paths.filter((path) => path !== active)] });
      tile = await thumbnail();
      await report('editor', { autoSync: useSettingsStore.getState().appSettings.copyPasteSettings.autoSync });
    }
    tile.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 160, clientY: 140, button: 2 }),
    );
    const menu = await button('button[role=menuitem]', i18n.t('contextMenus.editor.productivity'));
    menu.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));
    const auto = await button('button[role=menuitem]', i18n.t('contextMenus.thumbnail.autoAdjust', { count: n }));
    auto.click();
    const cancel = await button('.app-message button', i18n.t('contextMenus.editor.cancel'));
    if (queue()?.paths.length !== n) throw new Error('Selection mismatch');
    await report('started', { n, message: message() });
    cancel.click();
    const resume = await retry();
    const remaining = queue()?.paths.length;
    if (remaining !== n - 1) throw new Error('Expected one completed target, remaining ' + remaining);
    if (editor) {
      await sleep(1500);
      if (useLibraryStore.getState().multiSelectedPaths.length !== n) throw new Error('Selection changed');
    }
    await report('cancelled', {
      remaining,
      message: message(),
      exposure: useEditorStore.getState().adjustments.exposure,
    });
    resume.click();
    await report('resumed');
  } else {
    const resume = await retry();
    const job = queue();
    await sleep(600);
    if (!job || JSON.stringify(job) !== JSON.stringify(queue())) throw new Error('Unexpected automatic resume');
    await report('offered', { remaining: job.paths.length, message: message() });
    resume.click();
    await waitFor(() => document.querySelector('.app-message[data-type=loading]'));
    await waitFor(() => !queue() || document.querySelector('.app-message[data-type=warning] button'), 900000);
    if (queue()) throw new Error('Incomplete write ' + message());
    await waitFor(() => message().includes(n + '/' + n));
    await report('done', { message: message() });
  }
}
test().catch((error) => report('error', { error: String(error), stack: error.stack?.slice(0, 300) }));
