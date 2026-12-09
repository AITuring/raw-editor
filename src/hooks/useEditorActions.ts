import { useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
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
import { calculateCenteredCrop, rotateCropQuarterTurn } from '../utils/cropUtils';
import { Invokes } from '../components/ui/AppProperties';
import { globalImageCache } from '../utils/ImageLRUCache';
import { LEGACY_DEFAULT_IMAGE_STATE, legacyStateToAdjustments } from '../basic/legacyAdjustmentAdapter';

export const debouncedSetHistory = debounce((newAdj: Adjustments) => {
  useEditorStore.getState().pushHistory(newAdj);
}, 500);

export const debouncedSave = debounce((path: string, adjustmentsToSave: Adjustments) => {
  invoke(Invokes.SaveMetadataAndUpdateThumbnail, { path, adjustments: adjustmentsToSave }).catch((err) => {
    console.error('Auto-save failed:', err);
    message.error(`Failed to save changes: ${err}`);
  });
}, 300);

export function useEditorActions() {
  const setEditor = useEditorStore((s) => s.setEditor);

  const setAdjustments = useCallback(
    (value: Partial<Adjustments> | ((prev: Adjustments) => Adjustments)) => {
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
    const selectedImage = useEditorStore.getState().selectedImage;
    if (!selectedImage?.isReady) return;
    try {
      const autoAdjustments: Adjustments = await invoke(Invokes.CalculateAutoAdjustments);
      setAdjustments((prev: Adjustments) => ({
        ...prev,
        ...autoAdjustments,
        sectionVisibility: { ...prev.sectionVisibility, ...autoAdjustments.sectionVisibility },
      }));
    } catch (err) {
      message.error(`Failed to apply auto adjustments: ${err}`);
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
    let sourceAdjustments: any = null;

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

      if (selectedImage && pathsToUpdate.includes(selectedImage.path)) {
        setAdjustments({ ...adjustments, ...adjustmentsToApply });
      }

      invoke(Invokes.ApplyAdjustmentsToPaths, { paths: pathsToUpdate, adjustments: adjustmentsToApply })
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
    const targetPaths = multiSelectedPaths.filter((p) => p !== selectedImage.path);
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

    targetPaths.forEach((p) => globalImageCache.delete(p));
    try {
      await invoke(Invokes.ApplyAdjustmentsToPaths, {
        paths: targetPaths,
        adjustments: adjustmentsToApply,
      });
      setProcess({ isPasted: true });
      message.success(i18n.t('ui.bottomBar.syncSuccess', { total: targetPaths.length }));
    } catch (err) {
      message.error(`Failed to sync adjustments: ${err}`);
    }
  }, []);

  const handleMatchExposureToSelected = useCallback(async () => {
    const { selectedImage, adjustments } = useEditorStore.getState();
    const { multiSelectedPaths, imageList } = useLibraryStore.getState();
    if (!selectedImage) return;
    const targetPaths = multiSelectedPaths.filter((path) => path !== selectedImage.path);
    if (targetPaths.length === 0) return;

    const parseNumeric = (val: unknown): number | null => {
      if (typeof val === 'number' && Number.isFinite(val) && val > 0) return val;
      if (typeof val !== 'string') return null;
      const trimmed = val.trim();
      const frac = trimmed.match(/^(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)/);
      if (frac) {
        const num = parseFloat(frac[1]);
        const den = parseFloat(frac[2]);
        return den > 0 ? num / den : null;
      }
      const m = trimmed.match(/(\d+(?:\.\d+)?)/);
      return m ? parseFloat(m[1]) : null;
    };

    const computeEv = (exif?: Record<string, any> | null): number | null => {
      if (!exif) return null;
      const fNum = parseNumeric(exif.FNumber ?? exif.ApertureValue);
      const expTime = parseNumeric(exif.ExposureTime);
      const iso = parseNumeric(exif.PhotographicSensitivity ?? exif.ISOSpeed ?? exif.ISO);
      if (!fNum || !expTime || !iso) return null;
      return Math.log2((fNum * fNum) / expTime) - Math.log2(iso / 100);
    };

    const refEv = computeEv(selectedImage.exif);
    const refExposure = adjustments.exposure ?? 0;
    const imageMap = new Map(imageList.map((img) => [img.path, img]));

    let updatedCount = 0;
    try {
      for (const path of targetPaths) {
        const targetImg = imageMap.get(path);
        const targetEv = computeEv((targetImg as any)?.exif);
        const matchedExposure =
          refEv !== null && targetEv !== null
            ? Math.max(-5, Math.min(5, Number((refExposure + (targetEv - refEv)).toFixed(2))))
            : refExposure;
        globalImageCache.delete(path);
        await invoke(Invokes.ApplyAdjustmentsToPaths, {
          paths: [path],
          adjustments: { exposure: matchedExposure },
        });
        updatedCount += 1;
      }
      message.success(i18n.t('ui.bottomBar.matchExposureSuccess', { total: updatedCount }));
    } catch (error) {
      console.error('Match exposure failed:', error);
      message.error(i18n.t('ui.bottomBar.matchExposureFailed'));
    }
  }, []);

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
    handleZoomChange,
  };
}
