import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { readSourceModule } from './support/source-module.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// Split modules (Rust `name/`, TypeScript `Name/` parts, CSS @imports) are read as one source.
const read = (relativePath) => readSourceModule(repoRoot, relativePath);

const dialogSource = read('src/features/export/ExportImageDialog.tsx');
const appModalsSource = read('src/components/modals/AppModals.tsx');
const stackModalSource = read('src/components/modals/ImageStackModal.tsx');
const productivitySource = read('src/hooks/useProductivityActions.ts');
const exportProcessingSource = read('src-tauri/src/export_processing.rs');
const exifProcessingSource = read('src-tauri/src/exif_processing.rs');
const stackProcessingSource = read('src-tauri/src/image_stack.rs');
const stackSaveSource = stackProcessingSource.slice(stackProcessingSource.indexOf('pub async fn save_image_stack'));

assert.match(dialogSource, /import ZoomableImagePreview from/);
assert.match(dialogSource, /role="dialog"/);
assert.match(dialogSource, /metadataModeOptions/);
assert.match(dialogSource, /aria-expanded=\{isMetadataExpanded\}/);
assert.match(dialogSource, /estimatedFileSizes/);
assert.match(dialogSource, /embedColorProfile/);
assert.match(
  dialogSource,
  /sourceSize=\{\{\s*width:\s*\(settings\.resizeWidth \* source\.width\) \/ visibleSourceWidth/,
);
assert.match(dialogSource, /settings\.format === 'jpeg' && cropEdges && !exportCrop/);
assert.match(dialogSource, /handleFormatChange\('png'\)/);
assert.match(appModalsSource, /<ExportImageDialog/);
assert.match(appModalsSource, /onEstimateSize=\{handleEstimateEditorExportSize\}/);
assert.equal(
  (appModalsSource.match(/crop: settings\.cropOverride/g) ?? []).length,
  2,
  'The explicit crop must reach both the estimate and the encoder',
);
assert.match(
  appModalsSource,
  /onPhaseChange\('choosingDestination'\)[\s\S]*?await save\([\s\S]*?if \(!selectedOutputPath\) return null;[\s\S]*?onPhaseChange\('encoding'\)/,
);
assert.match(dialogSource, /t\('export.status.choosingDestination'\)/);
assert.ok(
  dialogSource.indexOf("t('export.hdr.gainMapLabel')") < dialogSource.indexOf('group/export-advanced'),
  'The JPEG HDR control should be visible without expanding advanced metadata settings',
);
assert.match(stackModalSource, /<ExportImageDialog/);
assert.match(stackModalSource, /if \(isSaving \|\| !finalImageBase64\) return null;/);
assert.match(stackModalSource, /disabled=\{isSaving \|\| isProcessing\}/);
assert.doesNotMatch(stackModalSource, /disabled=\{isSaving \|\| isProcessing \|\| Boolean\(savedPath\)\}/);
assert.match(appModalsSource, /buildBackendExportSettings\(settings/);
assert.match(appModalsSource, /waitForCompletion:\s*true/);
assert.match(productivitySource, /buildBackendExportSettings\(settings/);
assert.match(exportProcessingSource, /metadata_overrides: Option<exif_processing::ExportMetadataOverrides>/);
assert.match(exportProcessingSource, /embed_color_profile: bool/);
assert.match(exportProcessingSource, /bit_depth: u8/);
assert.match(dialogSource, /supports16BitExport/);
assert.match(dialogSource, /settings\.bitDepth/);
assert.match(exportProcessingSource, /wait_for_completion: Option<bool>/);
assert.match(exifProcessingSource, /ExifTag::Artist/);
assert.match(exifProcessingSource, /ExifTag::Copyright/);
assert.match(exifProcessingSource, /ExifTag::UserComment/);
assert.match(stackProcessingSource, /apply_export_resize_and_watermark/);
assert.match(stackProcessingSource, /write_image_stack_output_with_settings/);
assert.match(
  stackSaveSource,
  /let \(stored_result_id, image, degradation_ledger, stack_report_path\) = result\s*\.as_ref\(\)/,
);
assert.doesNotMatch(stackSaveSource, /\*result\s*=\s*None/);
assert.match(productivitySource, /i18n\.t\(`modals\.imageStack\.outputDowngrades\.\$\{id\}`/);

const bundled = await build({
  stdin: {
    contents: `
      export * from './src/features/export/exportDialog';
      export { Panel } from './src/components/ui/AppProperties';
      export { useEditorStore } from './src/store/useEditorStore';
      export { useUIStore } from './src/store/useUIStore';
      export * from './src/features/export/exportCropEdges';
      export { resolveCropPixelRect } from './src/utils/cropUtils';
    `,
    resolveDir: repoRoot,
  },
  bundle: true,
  format: 'esm',
  platform: 'node',
  target: 'node20',
  write: false,
});
const moduleSource = Buffer.from(bundled.outputFiles[0].contents).toString('base64');
const {
  buildBackendExportSettings,
  buildExportMetadataEntries,
  buildSuggestedExportPath,
  createInitialExportDialogSettings,
  dimensionsFromPercent,
  ensureExportPathExtension,
  estimateExportFileSize,
  getEditorExportDimensions,
  getExportCropEdges,
  resizeExportForCrop,
  resolveCropPixelRect,
  Panel,
  useEditorStore,
  useUIStore,
} = await import(`data:text/javascript;base64,${moduleSource}`);

// The viewer can show a cached frame or a provisional JPEG before the native
// loader has a developed image. Neither should unlock full-resolution export.
for (const [isReady, isNativeReady, expected] of [
  [false, false, false],
  [true, false, false],
  [true, true, true],
]) {
  useEditorStore.getState().setEditor({ selectedImage: { path: '/example.nef', isReady, isNativeReady } });
  useUIStore.getState().setUI({ activeView: 'editor', isEditorExportDialogOpen: false });
  useUIStore.getState().setRightPanel(Panel.Export);
  assert.equal(useUIStore.getState().isEditorExportDialogOpen, expected);
}
assert.equal(buildSuggestedExportPath('/example.nef?vc=2', '_preview', 'jpeg'), '/example_preview.jpg');

const initial = createInitialExportDialogSettings({ width: 6480, height: 9664 }, 'jpeg', {
  Artist: 'Museum Team',
  Copyright: 'Copyright 2026',
});
assert.equal(initial.resizePercent, 100);
assert.equal(initial.sourceWidth, 6480);
assert.equal(initial.artist, 'Museum Team');
assert.equal(initial.bitDepth, 8);
assert.equal(buildBackendExportSettings(initial, null).resize, null);
assert.equal(buildBackendExportSettings(initial, null).metadataOverrides, null);

const wideGamut = buildBackendExportSettings(
  {
    ...initial,
    colorSpace: 'display-p3',
    embedColorProfile: false,
    outputSharpening: 'screen',
    outputSharpeningAmount: 'high',
  },
  null,
);
assert.equal(wideGamut.colorSpace, 'display-p3');
assert.equal(wideGamut.embedColorProfile, true);
assert.equal(wideGamut.outputSharpening, 'screen');
assert.equal(wideGamut.outputSharpeningAmount, 'high');
assert.equal(
  buildBackendExportSettings({ ...initial, hdrOutput: true, colorSpace: 'rec2020' }, null).colorSpace,
  'srgb',
);
assert.equal(buildBackendExportSettings({ ...initial, hdrOutput: true, format: 'tiff' }, null).hdrOutput, false);

const stackInitial = createInitialExportDialogSettings({ width: 6480, height: 9664 }, 'tiff');
assert.equal(stackInitial.bitDepth, 16);
assert.equal(buildBackendExportSettings(stackInitial, null).bitDepth, 16);

const resized = { ...initial, resizeWidth: 6479, resizeHeight: 9663, resizePercent: 100 };
assert.deepEqual(buildBackendExportSettings(resized, null).resize, {
  mode: 'width',
  value: 6479,
  dontEnlarge: false,
});
assert.deepEqual(dimensionsFromPercent(6480, 9664, 50), { width: 3240, height: 4832 });

assert.deepEqual(getEditorExportDimensions(6000, 4000, 1), { width: 4000, height: 6000 });
const legacyCrop = { unit: '%', x: 10, y: 10, width: 50, height: 75 };
assert.deepEqual(getEditorExportDimensions(6000, 4000, 0, legacyCrop), { width: 3000, height: 3000 });
assert.deepEqual(getEditorExportDimensions(6000, 4000, 1, legacyCrop), { width: 2000, height: 4500 });
assert.deepEqual(
  getEditorExportDimensions(6000, 4000, 0, { unit: 'px', x: 5900, y: 0, width: 200, height: 1000 }),
  { width: 100, height: 1000 },
);
assert.deepEqual(
  getEditorExportDimensions(6000, 4000, 0, { unit: 'px', x: 0, y: 0, width: 0, height: 100 }),
  { width: 6000, height: 4000 },
);

assert.deepEqual(resolveCropPixelRect(6000, 4000, 1, legacyCrop), {
  unit: 'px',
  x: 400,
  y: 600,
  width: 2000,
  height: 4500,
});
assert.equal(getExportCropEdges(5504, 8256, { orientationSteps: 1, flipHorizontal: true }), null);

const rotatedCrop = {
  orientationSteps: 0,
  rotation: 11.31,
  aspectRatio: 1,
  crop: { unit: 'px', x: 0, y: 1376, width: 5504, height: 5504 },
};
const exportCropEdges = getExportCropEdges(5504, 8256, rotatedCrop);
assert.deepEqual(exportCropEdges.currentCrop, rotatedCrop.crop);
const trimmedCrop = exportCropEdges.trimmedCrop;
assert.deepEqual(trimmedCrop, { unit: 'px', x: 414, y: 1790, width: 4676, height: 4676 });
assert.equal(getExportCropEdges(5504, 8256, { ...rotatedCrop, crop: trimmedCrop }), null);
const fullSizeJpeg = createInitialExportDialogSettings(rotatedCrop.crop, 'jpeg');
const trimmedJpeg = resizeExportForCrop(fullSizeJpeg, rotatedCrop.crop, trimmedCrop);
assert.deepEqual(trimmedJpeg.cropOverride, trimmedCrop);
assert.equal(trimmedJpeg.sourceWidth, trimmedCrop.width);
assert.equal(trimmedJpeg.resizeWidth, trimmedCrop.width);
assert.equal(trimmedJpeg.resizeHeight, trimmedCrop.height);
assert.equal(buildBackendExportSettings(trimmedJpeg, null).resize, null);
assert.deepEqual(resizeExportForCrop(trimmedJpeg, rotatedCrop.crop), { ...fullSizeJpeg, cropOverride: undefined });
const resizedJpeg = { ...fullSizeJpeg, resizeWidth: 2752, resizeHeight: 2752, resizePercent: 50 };
const resizedTrimmedJpeg = resizeExportForCrop(resizedJpeg, rotatedCrop.crop, trimmedCrop);
assert.equal(resizedTrimmedJpeg.resizeWidth, Math.round(trimmedCrop.width / 2));
assert.equal(resizedTrimmedJpeg.resizeHeight, resizedTrimmedJpeg.resizeWidth);
assert.equal(resizedTrimmedJpeg.resizePercent, 50);

const displacedCrop = {
  orientationSteps: 0,
  transformXOffset: 30,
  crop: { unit: 'px', x: 0, y: 50, width: 100, height: 80 },
};
assert.equal(
  getExportCropEdges(1000, 700, displacedCrop).trimmedCrop,
  null,
  'An empty frame offers PNG without inventing a crop elsewhere',
);

const jpegEstimate = estimateExportFileSize('jpeg', 6480, 9664, 95);
const pngEstimate = estimateExportFileSize('png', 6480, 9664, 95);
const tiffEstimate = estimateExportFileSize('tiff', 6480, 9664, 95);
assert.ok(jpegEstimate < pngEstimate);
assert.ok(pngEstimate < tiffEstimate);
assert.ok(estimateExportFileSize('png', 6480, 9664, 95, 16) > estimateExportFileSize('png', 6480, 9664, 95, 8));
assert.ok(estimateExportFileSize('tiff', 6480, 9664, 95, 16) > estimateExportFileSize('tiff', 6480, 9664, 95, 8));
assert.ok(estimateExportFileSize('jpeg', 6480, 9664, 100) > estimateExportFileSize('jpeg', 6480, 9664, 50));

const copyrightOnly = buildBackendExportSettings(
  {
    ...initial,
    contact: 'archive@example.test',
    description: 'Must not leak into copyright-only metadata',
    metadataMode: 'copyright',
  },
  null,
);
assert.equal(copyrightOnly.keepMetadata, false);
assert.equal(copyrightOnly.metadataOverrides.artist, 'Museum Team');
assert.equal(copyrightOnly.metadataOverrides.contact, 'archive@example.test');
assert.equal(copyrightOnly.metadataOverrides.description, null);

const clearedAllMetadata = buildBackendExportSettings(
  {
    ...initial,
    artist: '',
    metadataEditedFields: { ...initial.metadataEditedFields, artist: true },
    metadataMode: 'all',
  },
  null,
);
assert.equal(clearedAllMetadata.metadataOverrides.artist, '');
assert.equal(clearedAllMetadata.metadataOverrides.description, null);

const visibleMetadata = buildExportMetadataEntries(
  {
    Artist: 'Museum Team',
    GPSLatitude: '31 deg 14 min',
    LensModel: 'Archive Lens',
  },
  initial,
);
assert.deepEqual(
  visibleMetadata.map(({ key }) => key),
  ['Artist', 'LensModel'],
);
assert.deepEqual(
  buildExportMetadataEntries(null, { ...initial, contact: 'archive@example.test', metadataMode: 'copyright' }),
  [
    { key: 'Artist', value: 'Museum Team' },
    { key: 'Copyright', value: 'Copyright 2026' },
    { key: 'Contact', value: 'archive@example.test' },
  ],
);
assert.deepEqual(buildExportMetadataEntries({ Artist: 'Museum Team' }, { ...initial, metadataMode: 'none' }), []);

assert.equal(buildSuggestedExportPath('/photos/source.jpg?vc=3', '_edited', 'tiff'), '/photos/source_edited.tif');
assert.equal(ensureExportPathExtension('/photos/export.jpeg', 'jpeg'), '/photos/export.jpeg');
assert.equal(ensureExportPathExtension('/photos/export.png', 'tiff'), '/photos/export.tif');
assert.equal(ensureExportPathExtension('/photos/export', 'png'), '/photos/export.png');

const stackSaveMocks = {
  react: 'export const useCallback = (callback) => callback;',
  '@tauri-apps/api/core': 'export const invoke = (...args) => globalThis.__stackSaveContract.invoke(...args);',
  '@tauri-apps/plugin-dialog': `
    export const save = (...args) => globalThis.__stackSaveContract.save(...args);
    export const confirm = (...args) => globalThis.__stackSaveContract.confirm(...args);
  `,
  '../store/useUIStore': `
    export const useUIStore = Object.assign(
      (selector) => selector(globalThis.__stackSaveContract.ui),
      { getState: () => globalThis.__stackSaveContract.ui },
    );
  `,
  '../store/useSettingsStore': `
    export const useSettingsStore = { getState: () => ({ osPlatform: 'macos' }) };
  `,
  '../i18n': 'export default { t: (key) => key };',
};
const stackActionsBundle = await build({
  entryPoints: [path.join(repoRoot, 'src/hooks/useProductivityActions.ts')],
  bundle: true,
  format: 'esm',
  platform: 'node',
  target: 'node20',
  write: false,
  plugins: [
    {
      name: 'stack-save-contract',
      setup(builder) {
        builder.onResolve({ filter: /.*/ }, (args) =>
          Object.hasOwn(stackSaveMocks, args.path) ? { path: args.path, namespace: 'stack-save-mock' } : null,
        );
        builder.onLoad({ filter: /.*/, namespace: 'stack-save-mock' }, (args) => ({
          contents: stackSaveMocks[args.path],
          loader: 'js',
        }));
      },
    },
  ],
});
const { useProductivityActions } = await import(
  `data:text/javascript;base64,${Buffer.from(stackActionsBundle.outputFiles[0].contents).toString('base64')}`
);
const exerciseStackSave = async (notices, confirmed) => {
  const calls = [];
  const ui = {
    imageStackModalState: { sourcePaths: ['/photos/source.nef'], resultId: 'current-stack-result' },
    setUI(update) {
      Object.assign(ui, update(ui));
    },
  };
  globalThis.__stackSaveContract = {
    ui,
    async invoke(command, args) {
      calls.push([command, args]);
      if (command === 'image_stack_output_notices') return notices;
      assert.equal(command, 'save_image_stack');
      return '/photos/export.tif';
    },
    async confirm(message, options) {
      calls.push(['confirm', message, options]);
      return confirmed;
    },
    async save() {
      calls.push(['choose-path']);
      return '/photos/export.tif';
    },
  };
  try {
    const actions = useProductivityActions(
      async () => calls.push(['refresh']),
      () => {},
    );
    const result = await actions.handleSaveImageStack('focus', stackInitial);
    return { calls, result };
  } finally {
    delete globalThis.__stackSaveContract;
  }
};
const declined = await exerciseStackSave([{ id: 'output_alpha_unsupported', params: { format: 'TIFF' } }], false);
assert.equal(declined.result, null);
assert.deepEqual(
  declined.calls.map(([name]) => name),
  ['image_stack_output_notices', 'confirm'],
);
assert.deepEqual(declined.calls[0][1], { outputFormat: 'tiff', bitDepth: 16, resultId: 'current-stack-result' });
assert.equal(declined.calls[1][1], 'modals.imageStack.outputDowngrades.output_alpha_unsupported');
assert.equal(declined.calls[1][2].kind, 'warning');
const confirmed = await exerciseStackSave(
  [
    { id: 'output_bit_depth_downgraded', params: { format: 'JPEG', bitDepth: 8 } },
    { id: 'output_alpha_unsupported', params: { format: 'JPEG' } },
  ],
  true,
);
assert.equal(confirmed.result, '/photos/export.tif');
assert.deepEqual(
  confirmed.calls.map(([name]) => name),
  ['image_stack_output_notices', 'confirm', 'choose-path', 'save_image_stack', 'refresh'],
);
assert.equal(
  confirmed.calls[1][1],
  'modals.imageStack.outputDowngrades.output_bit_depth_downgraded\n\n' +
    'modals.imageStack.outputDowngrades.output_alpha_unsupported',
);
assert.equal(confirmed.calls[3][1].resultId, 'current-stack-result');
const lossless = await exerciseStackSave([], false);
assert.equal(lossless.result, '/photos/export.tif');
assert.deepEqual(
  lossless.calls.map(([name]) => name),
  ['image_stack_output_notices', 'choose-path', 'save_image_stack', 'refresh'],
);

console.log(
  'Validated the shared editor/stack export dialog, exact resize settings, format path handling, metadata modes, EXIF overrides, and ICC backend contract.',
);
