import type { HdrMergeOptions } from '../components/modals/HdrModal';
import type { PanoramaStitchOptions } from '../components/modals/PanoramaModal';
import { useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { confirm, save } from '@tauri-apps/plugin-dialog';
import { useUIStore } from '../store/useUIStore';
import { useSettingsStore } from '../store/useSettingsStore';
import type { ImageStackAlignmentMode, ImageStackBlendMode } from '../store/useUIStore';
import { Invokes } from '../components/ui/AppProperties';
import i18n from '../i18n';
import { IMAGE_STACK_MAX_SOURCES, IMAGE_STACK_PIPELINE_VERSION } from '../utils/imageStackPipeline';
import {
  buildSuggestedExportPath,
  buildBackendExportSettings,
  ensureExportPathExtension,
} from '../features/export/exportDialog';
import type { ExportDialogFormat, ExportDialogSettings } from '../features/export/exportDialog';

const IMAGE_STACK_EXPORT_FORMATS: Record<ExportDialogFormat, { filterName: string; extensions: string[] }> = {
  tiff: { filterName: 'TIFF (16-bit)', extensions: ['tif', 'tiff'] },
  png: { filterName: 'PNG (16-bit)', extensions: ['png'] },
  jpeg: { filterName: 'JPEG', extensions: ['jpg', 'jpeg'] },
};

type ImageStackOutputNotice = {
  id: string;
  params: {
    format: string;
    bitDepth?: number;
  };
};

const getImageStackSuggestedPath = (
  firstPath: string,
  blendMode: ImageStackBlendMode,
  exportFormat: ExportDialogFormat,
) => {
  const suffix = blendMode === 'focus' ? 'FocusStack' : 'Panorama';
  return buildSuggestedExportPath(firstPath, `_${suffix}`, exportFormat);
};

export function useProductivityActions(refreshImageList: () => Promise<void>, pauseThumbnailQueue: () => void) {
  const setUI = useUIStore((state) => state.setUI);

  const handleStartPanorama = useCallback(
    (paths: string[], options?: PanoramaStitchOptions) => {
      pauseThumbnailQueue();
      setUI((state) => ({
        panoramaModalState: {
          ...state.panoramaModalState,
          isProcessing: true,
          error: null,
          finalImageBase64: null,
          progressMessage: 'Starting panorama process...',
        },
      }));
      invoke(Invokes.StitchPanorama, {
        paths,
        projection: options?.projection ?? 'spherical',
        boundaryWarp: options?.boundaryWarp ?? 0,
        fillEdges: options?.fillEdges ?? false,
        autoCrop: options?.autoCrop ?? true,
      }).catch((err) => {
        setUI((state) => ({
          panoramaModalState: { ...state.panoramaModalState, isProcessing: false, error: String(err) },
        }));
      });
    },
    [pauseThumbnailQueue, setUI],
  );

  const handleSavePanorama = useCallback(async (): Promise<string> => {
    const { panoramaModalState } = useUIStore.getState();
    if (panoramaModalState.stitchingSourcePaths.length === 0) {
      const err = 'Source paths for panorama not found.';
      setUI((state) => ({ panoramaModalState: { ...state.panoramaModalState, error: err } }));
      throw new Error(err);
    }
    try {
      const savedPath: string = await invoke(Invokes.SavePanorama, {
        firstPathStr: panoramaModalState.stitchingSourcePaths[0],
      });
      await refreshImageList();
      return savedPath;
    } catch (err) {
      console.error('Failed to save panorama:', err);
      setUI((state) => ({ panoramaModalState: { ...state.panoramaModalState, error: String(err) } }));
      throw err;
    }
  }, [refreshImageList, setUI]);

  const handleStartImageStack = useCallback(
    (paths: string[], blendMode: ImageStackBlendMode, alignmentMode: ImageStackAlignmentMode) => {
      if (paths.length < 2 || paths.length > IMAGE_STACK_MAX_SOURCES) {
        setUI((state) => ({
          imageStackModalState: {
            ...state.imageStackModalState,
            error: i18n.t('library.splash.multiImageSelectionHint'),
          },
        }));
        return;
      }
      const requestId = crypto.randomUUID();
      setUI((state) => ({
        imageStackModalState: {
          ...state.imageStackModalState,
          detailImageBase64: null,
          diagnosticDetailImageBase64: null,
          diagnosticPreviewBase64: null,
          isProcessing: true,
          error: null,
          finalImageBase64: null,
          progressMessage: 'Starting image alignment process…',
          requestId,
          resultId: null,
          lastSavedPath: null,
          resultSize: null,
          softRegions: null,
          skippedSources: null,
          stackReportPath: null,
          stationsUnrelated: false,
          sourcePaths: paths,
          blendMode,
          alignmentMode,
        },
      }));
      // Once full-resolution processing starts, queued thumbnail decoding should
      // not compete with a large stack for CPU and disk bandwidth.
      pauseThumbnailQueue();
      invoke(Invokes.ProcessImageStack, {
        paths,
        blendMode,
        alignmentMode,
        pipelineVersion: IMAGE_STACK_PIPELINE_VERSION,
        requestId,
      }).catch((err) => {
        setUI((state) => {
          if (state.imageStackModalState.requestId !== requestId) return state;
          const hasDiagnosticPreview = Boolean(state.imageStackModalState.diagnosticPreviewBase64);
          return {
            imageStackModalState: {
              ...state.imageStackModalState,
              isProcessing: false,
              error: state.imageStackModalState.error ?? String(err),
              resultId: null,
              ...(hasDiagnosticPreview
                ? {}
                : {
                    resultSize: null,
                    softRegions: null,
                    skippedSources: null,
                    stationsUnrelated: false,
                  }),
            },
          };
        });
      });
    },
    [pauseThumbnailQueue, setUI],
  );

  const handleSaveImageStack = useCallback(
    async (blendMode: ImageStackBlendMode, settings: ExportDialogSettings): Promise<string | null> => {
      const { imageStackModalState } = useUIStore.getState();
      if (imageStackModalState.sourcePaths.length === 0) {
        const error = 'Source paths for image stack not found.';
        setUI((state) => ({ imageStackModalState: { ...state.imageStackModalState, error } }));
        throw new Error(error);
      }
      if (!imageStackModalState.resultId) {
        const error = 'The visible image-stack preview is not available to save.';
        setUI((state) => ({ imageStackModalState: { ...state.imageStackModalState, error } }));
        throw new Error(error);
      }
      try {
        const firstPath = imageStackModalState.sourcePaths[0];
        const exportFormat = settings.format;
        const format = IMAGE_STACK_EXPORT_FORMATS[exportFormat];
        const outputNotices = await invoke<ImageStackOutputNotice[]>(Invokes.ImageStackOutputNotices, {
          outputFormat: exportFormat,
          bitDepth: settings.bitDepth,
          resultId: imageStackModalState.resultId,
        });
        if (outputNotices.length > 0) {
          // An identifier without a translation must still reach the user, so
          // it falls back to the stable identifier rather than an empty line.
          const translatedNotices = outputNotices.map(({ id, params }) =>
            i18n.t(`modals.imageStack.outputDowngrades.${id}`, { ...params, defaultValue: id }),
          );
          const accepted = await confirm(translatedNotices.join('\n\n'), {
            title: i18n.t('modals.imageStack.save'),
            kind: 'warning',
            okLabel: i18n.t('modals.imageStack.save'),
            cancelLabel: i18n.t('modals.imageStack.cancel'),
          });
          if (!accepted) return null;
        }
        const outputPath =
          useSettingsStore.getState().osPlatform === 'android'
            ? null
            : await save({
                title: i18n.t('modals.imageStack.save'),
                defaultPath: imageStackModalState.lastSavedPath
                  ? ensureExportPathExtension(imageStackModalState.lastSavedPath, exportFormat)
                  : getImageStackSuggestedPath(firstPath, blendMode, exportFormat),
                filters: [{ name: format.filterName, extensions: format.extensions }],
              });
        if (useSettingsStore.getState().osPlatform !== 'android' && !outputPath) return null;

        const savedPath: string = await invoke(Invokes.SaveImageStack, {
          firstPathStr: firstPath,
          blendMode,
          outputFormat: exportFormat,
          exportSettings: buildBackendExportSettings(settings, null),
          resultId: imageStackModalState.resultId,
          outputPathStr: outputPath,
        });
        setUI((state) => {
          if (state.imageStackModalState.resultId !== imageStackModalState.resultId) return state;
          return {
            imageStackModalState: {
              ...state.imageStackModalState,
              error: null,
              lastSavedPath: savedPath,
            },
          };
        });
        try {
          await refreshImageList();
        } catch (refreshError) {
          console.warn('Image stack was saved, but the current library could not be refreshed:', refreshError);
        }
        return savedPath;
      } catch (err) {
        setUI((state) => ({
          imageStackModalState: { ...state.imageStackModalState, error: String(err) },
        }));
        throw err;
      }
    },
    [refreshImageList, setUI],
  );

  const handleStartHdr = useCallback(
    (paths: string[], options?: HdrMergeOptions) => {
      setUI((state) => ({
        hdrModalState: {
          ...state.hdrModalState,
          isProcessing: true,
          error: null,
          finalImageBase64: null,
          progressMessage: 'Starting HDR process...',
        },
      }));
      invoke(Invokes.MergeHdr, {
        paths,
        autoAlign: options?.autoAlign ?? true,
        autoTone: options?.autoTone ?? true,
        deghostAmount: options?.deghostAmount ?? 'low',
      }).catch((err) => {
        setUI((state) => ({ hdrModalState: { ...state.hdrModalState, isProcessing: false, error: String(err) } }));
      });
    },
    [setUI],
  );

  const handleSaveHdr = useCallback(async (): Promise<string> => {
    const { hdrModalState } = useUIStore.getState();
    if (hdrModalState.stitchingSourcePaths.length === 0) {
      const err = 'Source paths for HDR not found.';
      setUI((state) => ({ hdrModalState: { ...state.hdrModalState, error: err } }));
      throw new Error(err);
    }
    try {
      const savedPath: string = await invoke(Invokes.SaveHdr, { firstPathStr: hdrModalState.stitchingSourcePaths[0] });
      await refreshImageList();
      return savedPath;
    } catch (err) {
      console.error('Failed to save HDR image:', err);
      setUI((state) => ({ hdrModalState: { ...state.hdrModalState, error: String(err) } }));
      throw err;
    }
  }, [refreshImageList, setUI]);

  const handleApplyDenoise = useCallback(
    async (intensity: number, method: 'ai' | 'bm3d') => {
      const { denoiseModalState } = useUIStore.getState();
      if (denoiseModalState.targetPaths.length === 0) return;

      setUI((state) => ({
        denoiseModalState: {
          ...state.denoiseModalState,
          isProcessing: true,
          error: null,
          progressMessage: 'Starting engine...',
        },
      }));

      try {
        await invoke(Invokes.ApplyDenoising, {
          path: denoiseModalState.targetPaths[0],
          intensity: intensity,
          method: method,
        });
      } catch (err) {
        setUI((state) => ({
          denoiseModalState: { ...state.denoiseModalState, isProcessing: false, error: String(err) },
        }));
      }
    },
    [setUI],
  );

  const handleBatchDenoise = useCallback(
    async (intensity: number, method: 'ai' | 'bm3d', paths: string[]) => {
      try {
        const savedPaths: string[] = await invoke('batch_denoise_images', { paths, intensity, method });
        await refreshImageList();
        return savedPaths;
      } catch (err) {
        setUI((state) => ({ denoiseModalState: { ...state.denoiseModalState, error: String(err) } }));
        throw err;
      }
    },
    [refreshImageList, setUI],
  );

  const handleSaveDenoisedImage = useCallback(async (): Promise<string> => {
    const { denoiseModalState } = useUIStore.getState();
    if (denoiseModalState.targetPaths.length === 0) throw new Error('No target path');
    const savedPath = await invoke<string>(Invokes.SaveDenoisedImage, {
      originalPathStr: denoiseModalState.targetPaths[0],
    });
    await refreshImageList();
    return savedPath;
  }, [refreshImageList]);

  const handleSaveCollage = useCallback(
    async (base64Data: string, firstPath: string): Promise<string> => {
      try {
        const savedPath: string = await invoke(Invokes.SaveCollage, { base64Data, firstPathStr: firstPath });
        await refreshImageList();
        return savedPath;
      } catch (err) {
        console.error('Failed to save collage:', err);
        throw err;
      }
    },
    [refreshImageList],
  );

  return {
    handleStartPanorama,
    handleSavePanorama,
    handleStartImageStack,
    handleSaveImageStack,
    handleStartHdr,
    handleSaveHdr,
    handleApplyDenoise,
    handleBatchDenoise,
    handleSaveDenoisedImage,
    handleSaveCollage,
  };
}
