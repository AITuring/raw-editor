import { useEffect, useLayoutEffect, useRef } from 'react';
import i18n from '../i18n';
import { invoke } from '@tauri-apps/api/core';
import { useUIStore } from '../store/useUIStore';
import { message } from '../components/ui/messageApi';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { useSettingsStore } from '../store/useSettingsStore';
import { Invokes } from '../components/ui/AppProperties';
import { matchesRawDefaults, matchesRawRecipe, normalizeLoadedAdjustments } from '../utils/adjustments';
import { normalizeCropToSourcePixels } from '../utils/cropUtils';
import { createImageObjectUrl, revokeImageObjectUrlLater } from '../utils/imageObjectUrl';
import { BASIC_MODE } from '../basic/runtime';
import { debouncedSave, getPendingImageSave } from './useEditorActions';

export function useImageLoader(cachedEditStateRef: React.RefObject<any>) {
  const selectedImage = useEditorStore((s) => s.selectedImage);
  const adjustments = useEditorStore((s) => s.adjustments);
  const histogram = useEditorStore((s) => s.histogram);
  const waveform = useEditorStore((s) => s.waveform);
  const finalPreviewUrl = useEditorStore((s) => s.finalPreviewUrl);
  const provisionalPreviewSize = useEditorStore((s) => s.provisionalPreviewSize);
  const originalSize = useEditorStore((s) => s.originalSize);
  const previewSize = useEditorStore((s) => s.previewSize);
  const hasRenderedFirstFrame = useEditorStore((s) => s.hasRenderedFirstFrame);
  const imageLoadRevision = useEditorStore((s) => s.imageLoadRevision);
  const pendingProfileReload = useRef<string | null>(null);
  const prefetchedForPath = useRef<string | null>(null);

  const setEditor = useEditorStore((s) => s.setEditor);
  const resetHistory = useEditorStore((s) => s.resetHistory);
  const setLibrary = useLibraryStore((s) => s.setLibrary);
  const appSettings = useSettingsStore((s) => s.appSettings);
  const savedRawDefaults = useSettingsStore((s) => s.savedRawDefaults);

  const isWgpuActive =
    !BASIC_MODE && appSettings?.useWgpuRenderer !== false && selectedImage?.isReady && hasRenderedFirstFrame;

  const readySnapshotPath = selectedImage?.isReady ? selectedImage.path : null;
  useEffect(() => {
    if (readySnapshotPath) void useEditorStore.getState().loadSnapshots(readySnapshotPath);
  }, [imageLoadRevision, readySnapshotPath]);

  useLayoutEffect(() => {
    if (pendingProfileReload.current !== selectedImage?.path) pendingProfileReload.current = null;
    if (!selectedImage?.isReady || !selectedImage.isRaw) return;
    const sameRecipe = matchesRawRecipe(selectedImage, adjustments);
    if (sameRecipe && matchesRawDefaults(selectedImage.loadedRawDefaults, savedRawDefaults, adjustments.dcpProfilePath))
      return;
    pendingProfileReload.current = selectedImage.path;
    if (!sameRecipe) debouncedSave(selectedImage.path, adjustments);
    setEditor({
      selectedImage: { ...selectedImage, isReady: false, originalUrl: null },
      transformedOriginalUrl: null,
      uncroppedAdjustedPreviewUrl: null,
      imageLoadRevision: imageLoadRevision + 1,
    });
  }, [adjustments, imageLoadRevision, savedRawDefaults, selectedImage, setEditor]);

  useEffect(() => {
    if (selectedImage && !selectedImage.isReady && selectedImage.path) {
      let isEffectActive = true;
      const isProfileReload = pendingProfileReload.current === selectedImage.path;
      if (!isProfileReload) pendingProfileReload.current = null;
      const { dcpProfilePath = null, dcpStyle, processVersion } = useEditorStore.getState().adjustments;
      setEditor({ imageLoadError: null });

      let provisionalPreviewUrl: string | null = null;
      const loadProvisionalPreview = async () => {
        try {
          const buffer = await invoke<ArrayBuffer>(Invokes.LoadFastEmbeddedPreview, {
            path: selectedImage.path,
          });
          if (!isEffectActive || !buffer || buffer.byteLength === 0) return;
          const nextUrl = createImageObjectUrl(buffer, 'image/jpeg');
          if (!nextUrl) return;
          const image = new Image();
          try {
            image.src = nextUrl;
            await image.decode();
            const current = useEditorStore.getState();
            if (
              !isEffectActive ||
              current.selectedImage?.path !== selectedImage.path ||
              current.imageLoadRevision !== imageLoadRevision ||
              current.selectedImage.isReady ||
              !image.naturalWidth ||
              !image.naturalHeight
            )
              return;

            provisionalPreviewUrl = nextUrl;
            setEditor({
              finalPreviewUrl: nextUrl,
              provisionalPreviewSize: { width: image.naturalWidth, height: image.naturalHeight },
            });
            revokeImageObjectUrlLater(current.finalPreviewUrl);
          } finally {
            if (provisionalPreviewUrl !== nextUrl) revokeImageObjectUrlLater(nextUrl);
          }
        } catch {
          // Best-effort fast embedded preview; full RAW decode continues unaffected.
        }
      };

      const loadFullImageData = async () => {
        const isCurrentLoad = () => {
          const editor = useEditorStore.getState();
          return (
            isEffectActive &&
            editor.selectedImage?.path === selectedImage.path &&
            editor.imageLoadRevision === imageLoadRevision
          );
        };

        try {
          const pendingSave = getPendingImageSave(selectedImage.path);
          if (pendingSave) await pendingSave;
          if (!isCurrentLoad()) return;

          let loadImageResult: any;
          let lastError: unknown = null;

          for (let attempt = 0; attempt < 2; attempt += 1) {
            try {
              loadImageResult = await invoke(Invokes.LoadImage, {
                path: selectedImage.path,
                rawProfileOverride: isProfileReload ? { dcpProfilePath, dcpStyle, processVersion } : null,
              });
              lastError = null;
              break;
            } catch (error) {
              lastError = error;
              if (!isCurrentLoad() || attempt === 1 || String(error).startsWith('RAW_DECODE_FAILED:')) break;
              await new Promise((resolve) => window.setTimeout(resolve, 180));
              if (!isCurrentLoad()) return;
            }
          }

          if (lastError || !loadImageResult) throw lastError || new Error('Image data was not returned.');
          if (!isCurrentLoad()) return;

          pendingProfileReload.current = null;
          if (loadImageResult.dcp_warning)
            message.warning(i18n.t('adjustments.basic.dcpWarning', { error: loadImageResult.dcp_warning }), 10);
          const { width, height } = loadImageResult;
          if (!isProfileReload) {
            const loaded = normalizeCropToSourcePixels(
              normalizeLoadedAdjustments(loadImageResult.metadata?.adjustments || {}),
              width,
              height,
            );
            resetHistory(loaded.crop || loaded.aspectRatio ? loaded : { ...loaded, aspectRatio: width / height });
          }
          setEditor({ originalSize: { width, height } });

          if (appSettings?.editorPreviewResolution) {
            const maxSize = appSettings.editorPreviewResolution;
            const aspectRatio = width / height;

            if (width > height) {
              const pWidth = Math.min(width, maxSize);
              const pHeight = Math.round(pWidth / aspectRatio);
              setEditor({ previewSize: { width: pWidth, height: pHeight } });
            } else {
              const pHeight = Math.min(height, maxSize);
              const pWidth = Math.round(pHeight * aspectRatio);
              setEditor({ previewSize: { width: pWidth, height: pHeight } });
            }
          } else {
            setEditor({ previewSize: { width: 0, height: 0 } });
          }

          setEditor((state) => {
            if (state.selectedImage && state.selectedImage.path === selectedImage.path) {
              return {
                selectedImage: {
                  ...state.selectedImage,
                  exif: loadImageResult.exif,
                  height: loadImageResult.height,
                  isRaw: loadImageResult.is_raw,
                  isNativeReady: true,
                  isReady: true,
                  loadedRawDefaults: loadImageResult.raw_defaults,
                  loadedDcpProfilePath: loadImageResult.dcp_profile_path,
                  loadedDcpStyle: loadImageResult.dcp_style,
                  loadedSensorProcessing: loadImageResult.sensor_processing,
                  metadata: loadImageResult.metadata,
                  originalUrl: null,
                  width: loadImageResult.width,
                },
                imageLoadError: null,
              };
            }
            return state;
          });
        } catch (err) {
          if (isCurrentLoad()) {
            console.error('Failed to load image:', err);
            useUIStore.getState().setUI({ isEditorExportDialogOpen: false });
            if (!String(err).startsWith('RAW_DECODE_FAILED:')) message.error(`Failed to load image: ${err}`);
            setEditor((state) =>
              state.selectedImage?.path === selectedImage.path ? { imageLoadError: String(err) } : {},
            );
          }
        } finally {
          if (isCurrentLoad()) {
            setLibrary({ isViewLoading: false });
          }
        }
      };

      useEditorStore.getState().patchesSentToBackend.clear();
      if (!isProfileReload && !useEditorStore.getState().finalPreviewUrl) void loadProvisionalPreview();
      void loadFullImageData();

      return () => {
        isEffectActive = false;
        if (provisionalPreviewUrl && useEditorStore.getState().finalPreviewUrl !== provisionalPreviewUrl) {
          revokeImageObjectUrlLater(provisionalPreviewUrl);
          provisionalPreviewUrl = null;
        }
      };
    }
  }, [
    selectedImage?.path,
    selectedImage?.isReady,
    imageLoadRevision,
    appSettings?.editorPreviewResolution,
    resetHistory,
    setEditor,
    setLibrary,
  ]);

  const developedPreviewReady = isWgpuActive || Boolean(finalPreviewUrl && !provisionalPreviewSize);
  useEffect(() => {
    if (!readySnapshotPath || !developedPreviewReady || prefetchedForPath.current === readySnapshotPath) return;
    prefetchedForPath.current = readySnapshotPath;
    const list = useLibraryStore.getState().imageList;
    const index = list.findIndex((item) => item.path === readySnapshotPath);
    if (index < 0) return;
    const paths = [list[index + 1], list[index + 2], list[index - 1]].flatMap((item) => (item ? [item.path] : []));
    if (paths.length) void invoke(Invokes.PrefetchNeighborImages, { paths }).catch(() => {});
  }, [developedPreviewReady, readySnapshotPath]);

  useEffect(() => {
    if (
      selectedImage?.path &&
      selectedImage.isReady &&
      selectedImage.isNativeReady !== false &&
      developedPreviewReady
    ) {
      cachedEditStateRef.current = {
        adjustments,
        histogram,
        waveform,
        finalPreviewUrl,
        selectedImage,
        originalSize,
        previewSize,
      };
    } else {
      cachedEditStateRef.current = null;
    }
  }, [
    selectedImage,
    adjustments,
    histogram,
    waveform,
    finalPreviewUrl,
    originalSize,
    previewSize,
    developedPreviewReady,
    cachedEditStateRef,
  ]);
}
