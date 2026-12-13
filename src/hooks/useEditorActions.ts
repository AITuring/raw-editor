import { useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import i18n from '../i18n';
import debounce from 'lodash.debounce';
import { message } from '../components/ui/messageApi';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { useSettingsStore } from '../store/useSettingsStore';
import { useProcessStore } from '../store/useProcessStore';
import {
  Adjustments,
  INITIAL_ADJUSTMENTS,
  COPYABLE_ADJUSTMENT_KEYS,
  PasteMode,
  LensAdjustment,
  normalizeLoadedAdjustments,
} from '../utils/adjustments';
import { calculateCenteredCrop, cropForTransfer, fitTransferredCrop, rotateCropQuarterTurn } from '../utils/cropUtils';
import { Invokes } from '../components/ui/AppProperties';
import { globalImageCache } from '../utils/ImageLRUCache';
import { convertProcessUnits, exposureInEV, exposureFromEV } from '../utils/processUnits';
import { getExifExposureValue } from '../utils/exifFormatting';
import { cameraRawTintToRelative, inferAsShotKelvin, kelvinToRelativeTemperature } from '../utils/whiteBalance';
import { LEGACY_DEFAULT_IMAGE_STATE, legacyStateToAdjustments } from '../basic/legacyAdjustmentAdapter';

export const debouncedSetHistory = debounce((newAdj: Adjustments) => {
  const editor = useEditorStore.getState();
  if ((editor.cropEditBase ?? editor.adjustments) === newAdj && editor.history[editor.historyIndex] !== newAdj) {
    editor.pushHistory(newAdj);
  }
}, 500);

const pendingImageSaves = new Map<string, Promise<boolean>>();

export function getPendingImageSave(path: string): Promise<boolean> | undefined {
  return pendingImageSaves.get(path);
}

export const debouncedSave = debounce((path: string, adjustmentsToSave: Adjustments) => {
  const save = Promise.resolve(getPendingImageSave(path))
    .then(() => invoke(Invokes.SaveMetadataAndUpdateThumbnail, { path, adjustments: adjustmentsToSave }))
    .then(
      () => true,
      (err) => {
        console.error('Auto-save failed:', err);
        message.error(`Failed to save changes: ${err}`);
        return false;
      },
    );
  pendingImageSaves.set(path, save);
  void save.then((saved) => {
    // Hold a failed result so a stale sidecar cannot replace this photo's cached edits.
    if (saved && getPendingImageSave(path) === save) pendingImageSaves.delete(path);
  });
  return save;
}, 300);

let pendingBatchEdit = Promise.resolve();

export function queueBatchEdit<T>(task: () => Promise<T>): Promise<T> {
  const applied = pendingBatchEdit.then(task);
  pendingBatchEdit = applied.then(
    () => {},
    () => {},
  );
  return applied;
}

// Track only writes touching this selection. The serial queue itself recovers
// after errors and cannot tell an overlapping export that its sync failed.
const pendingTransfers = new Map<Promise<void>, Set<string>>();

async function waitForSaves(paths: string[]) {
  const results = await Promise.all(paths.map(getPendingImageSave));
  if (results.includes(false)) throw new Error(i18n.t('editor.crop.syncTargetSaveFailed'));
}

export async function waitForExportEdits(paths: string[]) {
  debouncedSave.flush();
  const transfers = [...pendingTransfers].filter(([, targets]) => paths.some((path) => targets.has(path)));
  await Promise.all([waitForSaves(paths), ...transfers.map(([task]) => task)]);
}

export function applyEditsToPaths(
  paths: string[],
  adjustments: Partial<Adjustments>,
  sourceProcessVersion?: number,
  referencePath?: string,
): Promise<void> {
  // Repeated syncs must reach disk in the order in which the edits were made.
  // A crop transfer may wait for the target RAW to be decoded.
  const targets = new Set(paths);
  const dependencies = [...targets];
  if (referencePath) dependencies.push(referencePath);
  const transfer = queueBatchEdit(async () => {
    await waitForSaves(dependencies);
    await invoke<void>(Invokes.ApplyAdjustmentsToPaths, { paths: [...targets], adjustments, sourceProcessVersion });
  });
  pendingTransfers.set(transfer, targets);
  return transfer.finally(() => {
    pendingTransfers.delete(transfer);
  });
}

export function useEditorActions() {
  const setEditor = useEditorStore((s) => s.setEditor);

  const setAdjustments = useCallback(
    (value: Partial<Adjustments> | ((prev: Adjustments) => Adjustments), options?: { amendCropHistory?: boolean }) => {
      const editor = useEditorStore.getState();
      if (editor.cropEditBase) {
        editor.setCropDraftAdjustments(value, options?.amendCropHistory);
        return;
      }

      setEditor((state) => {
        const prev = state.adjustments;
        const newAdjustments = typeof value === 'function' ? value(prev) : { ...prev, ...value };
        if (newAdjustments === prev) return state;
        debouncedSetHistory(newAdjustments);
        return { adjustments: newAdjustments };
      });
    },
    [setEditor],
  );

  const handleRotate = useCallback(
    (degrees: number) => {
      const { selectedImage, adjustments } = useEditorStore.getState();
      const increment = degrees > 0 ? 1 : 3;
      const direction = degrees > 0 ? 1 : -1;
      const newAspectRatio =
        adjustments.aspectRatio && adjustments.aspectRatio !== 0 ? 1 / adjustments.aspectRatio : null;
      const newOrientationSteps = ((adjustments.orientationSteps || 0) + increment) % 4;
      const newCrop =
        selectedImage?.width && selectedImage?.height
          ? adjustments.crop
            ? rotateCropQuarterTurn(
                adjustments.crop,
                selectedImage.width,
                selectedImage.height,
                adjustments.orientationSteps || 0,
                direction,
              )
            : calculateCenteredCrop(
                selectedImage.width,
                selectedImage.height,
                newOrientationSteps,
                newAspectRatio,
                0,
                adjustments.constrainCrop ?? false,
                adjustments,
              )
          : null;

      setAdjustments((prev) => ({
        ...prev,
        aspectRatio: newAspectRatio,
        orientationSteps: newOrientationSteps,
        rotation: 0,
        crop: newCrop,
      }));
    },
    [setAdjustments],
  );

  const handleAutoAdjustments = useCallback(async () => {
    const { selectedImage, imageLoadRevision, adjustments } = useEditorStore.getState();
    if (!selectedImage?.isReady || selectedImage.isNativeReady === false) return;
    const isCurrentImage = () => {
      const editor = useEditorStore.getState();
      return editor.selectedImage?.path === selectedImage.path && editor.imageLoadRevision === imageLoadRevision;
    };
    try {
      const autoAdjustments = await invoke<
        Pick<Adjustments, 'exposure' | 'contrast' | 'highlights' | 'shadows' | 'whites' | 'blacks'>
      >(Invokes.CalculateAutoAdjustments, { path: selectedImage.path, processVersion: adjustments.processVersion });
      const current = useEditorStore.getState();
      if (!isCurrentImage() || current.adjustments !== adjustments || current.cropEditBase) return;
      const light = {
        exposure: autoAdjustments.exposure,
        contrast: autoAdjustments.contrast,
        highlights: autoAdjustments.highlights,
        shadows: autoAdjustments.shadows,
        whites: autoAdjustments.whites,
        blacks: autoAdjustments.blacks,
      };
      const keys = Object.keys(light) as Array<keyof typeof light>;
      if (keys.every((key) => adjustments[key] === light[key])) return;
      debouncedSetHistory.flush();
      setAdjustments(light);
      debouncedSetHistory.flush();
    } catch (err) {
      if (isCurrentImage()) message.error(`Failed to apply auto adjustments: ${err}`);
    }
  }, [setAdjustments]);

  const handleLutSelect = useCallback(
    async (path: string) => {
      const isAndroid = useSettingsStore.getState().osPlatform === 'android';
      try {
        const result: { size: number } = await invoke('load_and_parse_lut', { path });
        const name =
          isAndroid && path.startsWith('content://')
            ? await invoke<string>('resolve_android_content_uri_name', { uriStr: path })
            : path.split(/[\\/]/).pop() || 'LUT';
        setAdjustments((prev: Adjustments) => ({
          ...prev,
          lutPath: path,
          lutName: name,
          lutSize: result.size,
          lutIntensity: 100,
          sectionVisibility: { ...(prev.sectionVisibility || INITIAL_ADJUSTMENTS.sectionVisibility), effects: true },
        }));
      } catch (err) {
        message.error(`Failed to load LUT: ${err}`);
      }
    },
    [setAdjustments],
  );

  const setLutPreviewOverride = useCallback(
    (path: string | null) => {
      setEditor((state) => {
        if (!path) return { previewOverride: null };
        const name = path.split(/[\\/]/).pop() || 'LUT';
        return {
          previewOverride: {
            ...state.adjustments,
            lutPath: path,
            lutName: name,
            lutIntensity: state.adjustments.lutIntensity,
          },
        };
      });
    },
    [setEditor],
  );

  const handleResetAdjustments = useCallback(
    (paths?: string[]) => {
      const { multiSelectedPaths, libraryActivePath, setLibrary } = useLibraryStore.getState();
      const { selectedImage, resetHistory } = useEditorStore.getState();
      const pathsToReset = paths || multiSelectedPaths;
      if (pathsToReset.length === 0) return;

      pathsToReset.forEach((p) => globalImageCache.delete(p));
      debouncedSetHistory.cancel();

      invoke(Invokes.ResetAdjustmentsForPaths, { paths: pathsToReset })
        .then(() => {
          if (libraryActivePath && pathsToReset.includes(libraryActivePath))
            setLibrary({ libraryActiveAdjustments: { ...INITIAL_ADJUSTMENTS } });
          if (selectedImage && pathsToReset.includes(selectedImage.path)) {
            const aspect =
              selectedImage.width && selectedImage.height ? selectedImage.width / selectedImage.height : null;
            const resetData = legacyStateToAdjustments(LEGACY_DEFAULT_IMAGE_STATE, {
              ...INITIAL_ADJUSTMENTS,
              aspectRatio: aspect,
              aiPatches: [],
            });
            resetHistory(resetData);
            setEditor({ adjustments: resetData });
          }
        })
        .catch((err) => message.error(`Failed to reset adjustments: ${err}`));
    },
    [setEditor],
  );

  const handleCopyAdjustments = useCallback(async (pathOrEvent?: string | any) => {
    const pathOverride = typeof pathOrEvent === 'string' ? pathOrEvent : undefined;
    const { selectedImage, adjustments } = useEditorStore.getState();
    const { libraryActivePath, multiSelectedPaths } = useLibraryStore.getState();
    let sourceAdjustments: Adjustments | null = null;

    const pathToCopyFrom =
      pathOverride || (selectedImage ? selectedImage.path : libraryActivePath || multiSelectedPaths[0]);

    if (selectedImage && pathToCopyFrom === selectedImage.path) {
      sourceAdjustments = adjustments;
    } else if (pathToCopyFrom) {
      try {
        const meta: any = await invoke(Invokes.LoadMetadata, { path: pathToCopyFrom });
        if (meta?.adjustments && !meta.adjustments.is_null) {
          sourceAdjustments = normalizeLoadedAdjustments(meta.adjustments);
        } else {
          sourceAdjustments = INITIAL_ADJUSTMENTS;
        }
      } catch (err) {
        message.error(`Failed to load metadata for copying: ${err}`);
        return;
      }
    }

    if (!sourceAdjustments) return;

    const adjustmentsToCopy: any = {};

    for (const key of COPYABLE_ADJUSTMENT_KEYS) {
      if (Object.prototype.hasOwnProperty.call(sourceAdjustments, key)) {
        adjustmentsToCopy[key] = structuredClone(sourceAdjustments[key]);
      }
    }
    if (adjustmentsToCopy.crop && adjustmentsToCopy.crop.unit !== '%') {
      try {
        const dimensions =
          selectedImage?.path === pathToCopyFrom && selectedImage.isReady
            ? selectedImage
            : await invoke<{ width: number; height: number }>(Invokes.ReadCropSourceDimensions, {
                path: pathToCopyFrom,
              });
        adjustmentsToCopy.crop = cropForTransfer(
          adjustmentsToCopy.crop,
          dimensions.width,
          dimensions.height,
          sourceAdjustments.orientationSteps ?? 0,
        );
      } catch (error) {
        message.error(i18n.t('editor.crop.transferFailed', { error: String(error) }));
        return;
      }
    }
    useEditorStore.getState().setEditor({ copiedAdjustments: adjustmentsToCopy });
    useProcessStore.getState().setProcess({ isCopied: true });
  }, []);

  const handlePasteAdjustments = useCallback(
    (paths?: string[]) => {
      const { copiedAdjustments, selectedImage, adjustments } = useEditorStore.getState();
      const { multiSelectedPaths } = useLibraryStore.getState();
      const { appSettings } = useSettingsStore.getState();
      const { setProcess } = useProcessStore.getState();

      if (!copiedAdjustments || !appSettings?.copyPasteSettings) return;

      const { mode, includedAdjustments } = appSettings.copyPasteSettings;
      const adjustmentsToApply: Partial<Adjustments> = {};

      for (const key of includedAdjustments) {
        if (Object.prototype.hasOwnProperty.call(copiedAdjustments, key)) {
          const value = copiedAdjustments[key as keyof Adjustments];
          if (mode === PasteMode.Merge) {
            const defaultValue = INITIAL_ADJUSTMENTS[key as keyof Adjustments];
            if (JSON.stringify(value) !== JSON.stringify(defaultValue))
              adjustmentsToApply[key as keyof Adjustments] = value;
          } else {
            adjustmentsToApply[key as keyof Adjustments] = value;
          }
        }
      }

      if (includedAdjustments.includes(LensAdjustment.LensMaker)) {
        if (!adjustmentsToApply.lensMaker) {
          adjustmentsToApply.lensDistortionParams = null;
        }
      }

      if (Object.keys(adjustmentsToApply).length === 0) {
        setProcess({ isPasted: true });
        return;
      }

      const pathsToUpdate =
        paths || (multiSelectedPaths.length > 0 ? multiSelectedPaths : selectedImage ? [selectedImage.path] : []);
      if (pathsToUpdate.length === 0) return;

      pathsToUpdate.forEach((p) => globalImageCache.delete(p));

      if (selectedImage?.isReady && pathsToUpdate.includes(selectedImage.path)) {
        const version = adjustmentsToApply.processVersion ?? adjustments.processVersion ?? 2;
        const next = {
          ...convertProcessUnits(adjustments, adjustments.processVersion ?? 2, version),
          ...convertProcessUnits(adjustmentsToApply, copiedAdjustments.processVersion ?? 2, version),
        };
        if (adjustmentsToApply.crop?.unit === '%') {
          next.crop = fitTransferredCrop(
            adjustmentsToApply.crop,
            selectedImage.width,
            selectedImage.height,
            next.orientationSteps ?? 0,
            next.aspectRatio,
          );
        }
        setAdjustments(next);
      }

      applyEditsToPaths(pathsToUpdate, adjustmentsToApply, copiedAdjustments.processVersion)
        .then(() => {
          if (selectedImage && pathsToUpdate.includes(selectedImage.path)) {
            invoke('load_metadata', { path: selectedImage.path }).then((meta: any) => {
              if (meta.adjustments) {
                setAdjustments((prev: any) => ({
                  ...prev,
                  lensMaker: meta.adjustments.lensMaker,
                  lensModel: meta.adjustments.lensModel,
                  lensDistortionParams: meta.adjustments.lensDistortionParams,
                }));
              }
            });
          }
        })
        .catch((err) => message.error(`Failed to paste adjustments: ${err}`));

      setProcess({ isPasted: true });
    },
    [setAdjustments],
  );

  const handleSyncAdjustmentsToSelected = useCallback(async () => {
    const { selectedImage, adjustments } = useEditorStore.getState();
    const { multiSelectedPaths } = useLibraryStore.getState();
    const { appSettings } = useSettingsStore.getState();
    const { setProcess } = useProcessStore.getState();

    if (!selectedImage) return;
    const targetPaths = [...new Set(multiSelectedPaths)].filter((p) => p !== selectedImage.path);
    if (targetPaths.length === 0) return;

    const copyPaste = appSettings?.copyPasteSettings;
    const mode = copyPaste?.mode ?? PasteMode.Replace;
    const includedKeys =
      copyPaste?.includedAdjustments && copyPaste.includedAdjustments.length > 0
        ? copyPaste.includedAdjustments
        : COPYABLE_ADJUSTMENT_KEYS;

    const adjustmentsToApply: Partial<Adjustments> = {};
    for (const key of includedKeys) {
      if (Object.prototype.hasOwnProperty.call(adjustments, key)) {
        const typedKey = key as keyof Adjustments;
        const value = structuredClone(adjustments[typedKey]);
        if (mode === PasteMode.Merge) {
          const defaultValue = INITIAL_ADJUSTMENTS[typedKey];
          if (JSON.stringify(value) !== JSON.stringify(defaultValue)) {
            (adjustmentsToApply as Record<string, unknown>)[typedKey] = value;
          }
        } else {
          (adjustmentsToApply as Record<string, unknown>)[typedKey] = value;
        }
      }
    }

    if (includedKeys.includes(LensAdjustment.LensMaker) && !adjustmentsToApply.lensMaker) {
      adjustmentsToApply.lensDistortionParams = null;
    }

    if (Object.keys(adjustmentsToApply).length === 0) {
      setProcess({ isPasted: true });
      return;
    }

    try {
      if (adjustmentsToApply.crop) {
        adjustmentsToApply.crop = cropForTransfer(
          adjustmentsToApply.crop,
          selectedImage.width,
          selectedImage.height,
          adjustments.orientationSteps ?? 0,
        );
      }
      targetPaths.forEach((p) => globalImageCache.delete(p));
      // Flush before queuing the transfer, without committing a temporary crop draft.
      if (useEditorStore.getState().cropEditBase) throw new Error(i18n.t('editor.crop.syncTargetSaveFailed'));
      debouncedSave(selectedImage.path, adjustments);
      debouncedSave.flush();
      await applyEditsToPaths(targetPaths, adjustmentsToApply, adjustments.processVersion, selectedImage.path);
      setProcess({ isPasted: true });
      message.success(i18n.t('ui.bottomBar.syncSuccess', { total: targetPaths.length }));
    } catch (err) {
      message.error(i18n.t('editor.crop.transferFailed', { error: String(err) }));
    }
  }, []);

  const handleMatchExposureToSelected = useCallback(async () => {
    const { selectedImage, adjustments } = useEditorStore.getState();
    const { multiSelectedPaths, imageList } = useLibraryStore.getState();
    if (!selectedImage?.isReady) return;
    const targetPaths = multiSelectedPaths.filter((path) => path !== selectedImage.path);
    if (targetPaths.length === 0) return;

    const paths = [selectedImage.path, ...targetPaths];
    const imageMap = new Map(imageList.map((image) => [image.path, image]));
    const exposureValues = new Map(paths.map((path) => [path, getExifExposureValue(imageMap.get(path)?.exif)]));
    const selectedEv = getExifExposureValue(selectedImage.exif);
    if (selectedEv !== null) exposureValues.set(selectedImage.path, selectedEv);

    try {
      const missingPaths = paths.filter((path) => exposureValues.get(path) == null);
      if (missingPaths.length > 0) {
        const metadata = await invoke<Record<string, Record<string, string>>>(Invokes.ReadExifForPaths, {
          paths: missingPaths,
        });
        for (const path of missingPaths) exposureValues.set(path, getExifExposureValue(metadata[path]));
      }
      const refEv = exposureValues.get(selectedImage.path);
      if (refEv == null) {
        message.error(i18n.t('ui.bottomBar.matchExposureMissingReference'));
        return;
      }

      const pathsByExposure = new Map<number, string[]>();
      let skipped = 0;
      for (const path of targetPaths) {
        const targetEv = exposureValues.get(path);
        if (targetEv == null) {
          skipped += 1;
          continue;
        }
        const exposure = exposureFromEV(
          Number((exposureInEV(adjustments.exposure ?? 0, adjustments.processVersion) + targetEv - refEv).toFixed(2)),
          21,
        );
        const group = pathsByExposure.get(exposure) ?? [];
        group.push(path);
        pathsByExposure.set(exposure, group);
      }
      for (const [exposure, group] of pathsByExposure) {
        group.forEach((path) => globalImageCache.delete(path));
        await applyEditsToPaths(group, { exposure }, 21);
      }
      const total = targetPaths.length - skipped;
      if (skipped > 0) {
        message.info(i18n.t('ui.bottomBar.matchExposureSkipped', { total, skipped }));
      } else {
        message.success(i18n.t('ui.bottomBar.matchExposureSuccess', { total }));
      }
    } catch (error) {
      console.error('Match exposure failed:', error);
      message.error(i18n.t('ui.bottomBar.matchExposureFailed'));
    }
  }, []);

  const handleImportCameraRawSettings = useCallback(async () => {
    const { selectedImage } = useEditorStore.getState();
    if (!selectedImage?.isReady) return;

    try {
      const filePath = await open({ multiple: false, filters: [{ name: 'XMP', extensions: ['xmp'] }] });
      if (typeof filePath !== 'string') return;
      const imported = await invoke<{
        adjustments: Partial<Adjustments>;
        asShotWhiteBalance: boolean;
        kelvin: number | null;
        tint: number | null;
        crop: Adjustments['crop'];
      }>(Invokes.ReadCameraRawSidecar, { filePath });
      if (useEditorStore.getState().selectedImage?.path !== selectedImage.path) return;

      const version = useEditorStore.getState().adjustments.processVersion ?? 2;
      const next = { ...imported.adjustments };
      if (typeof next.exposure === 'number') next.exposure = exposureFromEV(next.exposure, version);
      if (imported.asShotWhiteBalance) {
        Object.assign(next, { whiteBalanceMode: 'asShot', temperature: 0, tint: 0 });
      } else if (imported.kelvin !== null || imported.tint !== null) {
        next.whiteBalanceMode = 'custom';
        if (imported.kelvin !== null) {
          next.temperature = kelvinToRelativeTemperature(
            imported.kelvin,
            inferAsShotKelvin(selectedImage.exif),
            version,
          );
        }
        if (imported.tint !== null) next.tint = cameraRawTintToRelative(imported.tint);
      }
      const crop = imported.crop && {
        unit: 'px' as const,
        x: imported.crop.x * (selectedImage.width / 100),
        y: imported.crop.y * (selectedImage.height / 100),
        width: imported.crop.width * (selectedImage.width / 100),
        height: imported.crop.height * (selectedImage.height / 100),
      };
      setAdjustments((previous) => ({
        ...previous,
        ...next,
        pointCurves: next.pointCurves
          ? { ...(previous.pointCurves ?? previous.curves), ...next.pointCurves }
          : previous.pointCurves,
        ...(crop &&
        !previous.orientationSteps &&
        !previous.rotation &&
        !previous.flipHorizontal &&
        !previous.flipVertical
          ? { crop, aspectRatio: null }
          : {}),
      }));
    } catch (error) {
      message.error(String(error));
    }
  }, [setAdjustments]);

  const handleZoomChange = useCallback((zoomValue: number, fitToWindow: boolean = false) => {
    const { originalSize, baseRenderSize, adjustments } = useEditorStore.getState();
    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
    let targetZoomPercent: number;

    const orientationSteps = adjustments.orientationSteps || 0;
    const isSwapped = orientationSteps === 1 || orientationSteps === 3;
    const effectiveOriginalWidth = isSwapped ? originalSize.height : originalSize.width;
    const effectiveOriginalHeight = isSwapped ? originalSize.width : originalSize.height;

    if (fitToWindow) {
      if (
        effectiveOriginalWidth > 0 &&
        effectiveOriginalHeight > 0 &&
        baseRenderSize.width > 0 &&
        baseRenderSize.height > 0
      ) {
        const originalAspect = effectiveOriginalWidth / effectiveOriginalHeight;
        const baseAspect = baseRenderSize.width / baseRenderSize.height;
        targetZoomPercent =
          originalAspect > baseAspect
            ? baseRenderSize.width / effectiveOriginalWidth
            : baseRenderSize.height / effectiveOriginalHeight;
      } else {
        targetZoomPercent = 1.0;
      }
    } else {
      targetZoomPercent = zoomValue / dpr;
    }

    targetZoomPercent = Math.max(0.1 / dpr, Math.min(2.0, targetZoomPercent));

    let transformZoom = 1.0;
    if (
      effectiveOriginalWidth > 0 &&
      effectiveOriginalHeight > 0 &&
      baseRenderSize.width > 0 &&
      baseRenderSize.height > 0
    ) {
      const originalAspect = effectiveOriginalWidth / effectiveOriginalHeight;
      const baseAspect = baseRenderSize.width / baseRenderSize.height;
      if (originalAspect > baseAspect) {
        transformZoom = (targetZoomPercent * effectiveOriginalWidth) / baseRenderSize.width;
      } else {
        transformZoom = (targetZoomPercent * effectiveOriginalHeight) / baseRenderSize.height;
      }
    }
    useEditorStore.getState().setEditor({ zoom: transformZoom });
  }, []);

  return {
    setAdjustments,
    handleRotate,
    handleAutoAdjustments,
    handleLutSelect,
    setLutPreviewOverride,
    handleResetAdjustments,
    handleCopyAdjustments,
    handlePasteAdjustments,
    handleSyncAdjustmentsToSelected,
    handleMatchExposureToSelected,
    handleImportCameraRawSettings,
    handleZoomChange,
  };
}
