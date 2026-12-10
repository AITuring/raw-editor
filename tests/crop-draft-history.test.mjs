import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';

const { outputFiles } = await build({
  entryPoints: ['src/store/useEditorStore.ts'],
  bundle: true,
  format: 'esm',
  write: false,
});
const { useEditorStore } = await import(
  `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`
);
const editor = useEditorStore.getState;
const defaults = editor().adjustments;
const crop = (x, y = 10) => ({ unit: 'px', x, y, width: 80, height: 60 });

function beginCrop(path = '/test/first.nef') {
  const base = { ...defaults, crop: null };
  editor().resetHistory(base);
  editor().setEditor({ selectedImage: { path, isReady: true } });
  editor().beginCropEdit();
  return base;
}

test('undo and redo visit individual crop steps while reflow adjusts the current step', () => {
  const base = beginCrop();
  const originalFrame = crop(0);
  editor().setCropDraftAdjustments({ crop: originalFrame }, true);
  assert.equal(editor().cropEditBase, base);
  assert.equal(editor().cropHistory.length, 1);

  const movedFrame = crop(20);
  editor().setCropDraftAdjustments({ crop: movedFrame });
  editor().setEditor({ isRotationActive: true, liveRotation: 8 });
  editor().undo();
  assert.equal(editor().adjustments.crop, movedFrame);
  assert.equal(editor().liveRotation, null);
  assert.equal(editor().cropHistoryIndex, 1);

  editor().setCropDraftAdjustments({ rotation: 10 });
  const reflowedFrame = crop(22);
  editor().setCropDraftAdjustments({ crop: reflowedFrame }, true);

  assert.equal(editor().cropHistory.length, 3);
  const revision = editor().cropHistoryRestoreRevision;
  editor().undo();
  assert.equal(editor().cropHistoryRestoreRevision, revision + 1);
  assert.equal(editor().adjustments.crop, movedFrame);
  assert.equal(editor().adjustments.rotation, 0);
  editor().undo();
  assert.equal(editor().adjustments.crop, originalFrame);
  editor().redo();
  editor().redo();
  assert.equal(editor().adjustments.crop, reflowedFrame);
  assert.equal(editor().adjustments.rotation, 10);

  editor().undo();
  editor().setCropDraftAdjustments({ crop: crop(32) });
  editor().redo();
  assert.equal(editor().adjustments.crop.x, 32);
  assert.equal(editor().cropHistory.length, 3);
});

test('continuous slider edits produce one undo step per gesture', () => {
  beginCrop();
  editor().setEditor({ isSliderDragging: true });
  editor().setCropDraftAdjustments({ transformVertical: 3 });
  editor().setCropDraftAdjustments({ transformVertical: 7 });
  editor().setEditor({ isSliderDragging: false });
  editor().setCropDraftAdjustments({ crop: crop(3) }, true);
  editor().setCropDraftAdjustments({ crop: crop(3) });
  assert.equal(editor().cropHistory.length, 2);

  editor().setEditor({ isSliderDragging: true });
  editor().setCropDraftAdjustments({ transformVertical: 12 });
  editor().setCropDraftAdjustments({ transformVertical: 15 });
  editor().setEditor({ isSliderDragging: false });
  assert.equal(editor().cropHistory.length, 3);
  editor().undo();
  assert.equal(editor().adjustments.transformVertical, 7);
  assert.deepEqual(editor().adjustments.crop, crop(3));
  editor().undo();
  assert.equal(editor().adjustments.transformVertical, defaults.transformVertical);
});

test('finishing yields one main-history edit and cancel restores the untouched base', () => {
  const base = beginCrop();
  editor().setCropDraftAdjustments({ crop: crop(8) });
  editor().setCropDraftAdjustments({ crop: crop(16) });
  editor().undo();
  assert.equal(editor().finishCropEdit(true), true);
  assert.equal(editor().history.length, 2);
  assert.equal(editor().history[0], base);
  assert.deepEqual(editor().history[1].crop, crop(8));
  assert.deepEqual(editor().cropHistory, []);

  editor().beginCropEdit();
  editor().setCropDraftAdjustments({ crop: crop(9) }, true);
  editor().setCropDraftAdjustments({ crop: crop(10) });
  assert.equal(editor().finishCropEdit(false), false);
  assert.deepEqual(editor().adjustments.crop, crop(8));
  assert.equal(editor().history.length, 2);
  editor().undo();
  assert.equal(editor().adjustments, base);
  editor().redo();
  assert.deepEqual(editor().adjustments.crop, crop(8));
});

test('loaded photos cannot restore crop history from a prior photo', () => {
  beginCrop();
  editor().setCropDraftAdjustments({ crop: crop(30), rotation: 5 });
  editor().undo();
  assert.equal(editor().cropHistory.length, 2);

  const nextBase = beginCrop('/test/second.nef');
  editor().redo();
  assert.equal(editor().adjustments, nextBase);
  assert.equal(editor().cropHistory.length, 1);
  assert.equal(editor().cropHistoryIndex, 0);

  editor().setEditor({ isRotationActive: true, liveRotation: 3 });
  const revision = editor().cropHistoryRestoreRevision;
  editor().undo();
  assert.equal(editor().cropHistoryRestoreRevision, revision + 1);
  assert.equal(editor().liveRotation, null);
  assert.equal(editor().adjustments, nextBase);
});
