import { invoke } from '@tauri-apps/api/core';
import { useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { Invokes } from '../components/ui/AppProperties';
import { message } from '../components/ui/messageApi';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { useUIStore } from '../store/useUIStore';
import { type Adjustments, INITIAL_ADJUSTMENTS, normalizeLoadedAdjustments } from '../utils/adjustments';
import { type CropSyncMode, getCropSyncEdits } from '../utils/cropUtils';
import { globalImageCache } from '../utils/ImageLRUCache';
import { applyEditsToPaths, getPendingImageSave } from './useEditorActions';

export function useCropSync() {
  const { t } = useTranslation();
  const isSyncing = useUIStore((s) => s.isCropSyncing);
  const syncCrop = useCallback(
    async (mode: CropSyncMode) => {
      const { adjustments, selectedImage } = useEditorStore.getState();
      const { isCropSyncing, setUI } = useUIStore.getState();
      if (isCropSyncing || !selectedImage?.isReady || !selectedImage.width || !selectedImage.height) return;

      const targets = [...new Set(useLibraryStore.getState().multiSelectedPaths)].filter(
        (path) => path !== selectedImage.path,
      );
      if (!targets.length) return;

      const source = { width: selectedImage.width, height: selectedImage.height, adjustments };
      const failures: string[] = [];
      let synced = 0;
      setUI({ isCropSyncing: true });
      try {
        // Keep only one full RAW decode in flight, matching the crop transfer in the native batch path.
        for (const path of targets) {
          try {
            const pendingSave = getPendingImageSave(path);
            if (pendingSave && !(await pendingSave)) throw new Error(t('editor.crop.syncTargetSaveFailed'));

            const metadata = await invoke<{ adjustments?: Adjustments }>(Invokes.LoadMetadata, { path });
            const dimensions = await invoke<{ width: number; height: number }>(Invokes.ReadCropSourceDimensions, {
              path,
            });
            const edits = getCropSyncEdits(mode, source, {
              ...dimensions,
              adjustments: normalizeLoadedAdjustments(metadata?.adjustments ?? INITIAL_ADJUSTMENTS),
            });
            if (!edits) throw new Error(t('editor.crop.syncFrameOutsideImage'));
            if (useEditorStore.getState().selectedImage?.path === path)
              throw new Error(t('editor.crop.syncTargetInUse'));

            globalImageCache.delete(path);
            await applyEditsToPaths([path], edits);
            synced += 1;
          } catch (error) {
            failures.push(
              `${path.split(/[\\/]/).at(-1) ?? path} · ${error instanceof Error ? error.message : String(error)}`,
            );
          }
        }
        if (synced) message.success(t('ui.bottomBar.syncSuccess', { total: synced }));
        if (failures.length)
          message.error(t('editor.crop.syncPartialFailure', { total: failures.length, error: failures[0] }));
      } finally {
        setUI({ isCropSyncing: false });
      }
    },
    [t],
  );

  return { isSyncing, syncCrop };
}
