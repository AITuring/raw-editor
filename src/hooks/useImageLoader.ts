import { useEffect, useLayoutEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { message } from '../components/ui/messageApi';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { useSettingsStore } from '../store/useSettingsStore';
import { Invokes } from '../components/ui/AppProperties';
import { normalizeLoadedAdjustments } from '../utils/adjustments';
import { normalizeCropToSourcePixels } from '../utils/cropUtils';
import { createImageObjectUrl, revokeImageObjectUrlLater } from '../utils/imageObjectUrl';
import { BASIC_MODE } from '../basic/runtime';
import { debouncedSave } from './useEditorActions';

export function useImageLoader(cachedEditStateRef: React.RefObject<any>) {
  const selectedImage = useEditorStore((s) => s.selectedImage);
  const adjustments = useEditorStore((s) => s.adjustments);
  const histogram = useEditorStore((s) => s.histogram);
  const waveform = useEditorStore((s) => s.waveform);
  const finalPreviewUrl = useEditorStore((s) => s.finalPreviewUrl);
  const uncroppedAdjustedPreviewUrl = useEditorStore((s) => s.uncroppedAdjustedPreviewUrl);
  const originalSize = useEditorStore((s) => s.originalSize);
  const previewSize = useEditorStore((s) => s.previewSize);
  const hasRenderedFirstFrame = useEditorStore((s) => s.hasRenderedFirstFrame);
  const imageLoadRevision = useEditorStore((s) => s.imageLoadRevision);
  const pendingProfileReload = useRef<string | null>(null);

  const setEditor = useEditorStore((s) => s.setEditor);
  const resetHistory = useEditorStore((s) => s.resetHistory);
  const setLibrary = useLibraryStore((s) => s.setLibrary);
  const appSettings = useSettingsStore((s) => s.appSettings);

  const isWgpuActive =
    !BASIC_MODE && appSettings?.useWgpuRenderer !== false && selectedImage?.isReady && hasRenderedFirstFrame;

  useLayoutEffect(() => {
    if (pendingProfileReload.current !== selectedImage?.path) pendingProfileReload.current = null;
    if (!selectedImage?.isReady || !selectedImage.isRaw) return;
    if ((selectedImage.loadedDcpProfilePath ?? null) === (adjustments.dcpProfilePath ?? null)) return;
    pendingProfileReload.current = selectedImage.path;
    debouncedSave(selectedImage.path, adjustments);
    setEditor({
      selectedImage: { ...selectedImage, isReady: false, originalUrl: null },
      transformedOriginalUrl: null,
      uncroppedAdjustedPreviewUrl: null,
      imageLoadRevision: imageLoadRevision + 1,
    });
  }, [adjustments, imageLoadRevision, selectedImage, setEditor]);

  useEffect(() => {
    if (selectedImage && !selectedImage.isReady && selectedImage.path) {
      let isEffectActive = true;
      const isProfileReload = pendingProfileReload.current === selectedImage.path;
      if (!isProfileReload) pendingProfileReload.current = null;
      const dcpProfilePath = useEditorStore.getState().adjustments.dcpProfilePath ?? null;
      setEditor({ imageLoadError: null });

      let provisionalPreviewUrl: string | null = null;
      const loadProvisionalPreview = async () => {
        try {
          const buffer = await invoke<ArrayBuffer>(Invokes.LoadFastEmbeddedPreview, {
            path: selectedImage.path,
          });
          if (!isEffectActive || !buffer || buffer.byteLength === 0) return;
          const currentState = useEditorStore.getState();
          if (currentState.selectedImage?.path !== selectedImage.path || currentState.selectedImage?.isReady) {
            return;
          }
          const nextUrl = createImageObjectUrl(buffer, 'image/jpeg');
          if (!nextUrl) return;
          const prevUrl = currentState.finalPreviewUrl;
          provisionalPreviewUrl = nextUrl;
          setEditor({ finalPreviewUrl: nextUrl });
          if (prevUrl && prevUrl !== nextUrl) {
            revokeImageObjectUrlLater(prevUrl);
          }
        } catch {
          // Best-effort fast embedded preview; full RAW decode continues unaffected.
        }
      };

      const loadFullImageData = async () => {
        try {
          let loadImageResult: any;
          let lastError: unknown = null;

          for (let attempt = 0; attempt < 2; attempt += 1) {
            try {
              loadImageResult = await invoke(Invokes.LoadImage, {
                path: selectedImage.path,
                rawProfileOverride: isProfileReload ? { dcpProfilePath } : null,
              });
              lastError = null;
              break;
            } catch (error) {
              lastError = error;
              if (!isEffectActive || attempt === 1) break;
              await new Promise((resolve) => window.setTimeout(resolve, 180));
            }
          }

          if (lastError || !loadImageResult) throw lastError || new Error('Image data was not returned.');
          if (!isEffectActive) return;

          pendingProfileReload.current = null;
          const { width, height } = loadImageResult;
          if (!isProfileReload) {
            const loaded = normalizeCropToSourcePixels(
              normalizeLoadedAdjustments(loadImageResult.metadata?.adjustments || {}),
              width,
              height,
            );
            setEditor({ adjustments: loaded });
            resetHistory(loaded);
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
                  loadedDcpProfilePath: loadImageResult.dcp_profile_path,
                  metadata: loadImageResult.metadata,
                  originalUrl: null,
                  width: loadImageResult.width,
                },
                imageLoadError: null,
              };
            }
            return state;
          });

          setEditor((state) => {
            if (!state.adjustments.aspectRatio && !state.adjustments.crop) {
              return {
                adjustments: { ...state.adjustments, aspectRatio: loadImageResult.width / loadImageResult.height },
              };
            }
            return state;
          });

          const list = useLibraryStore.getState().imageList;
          const currentIndex = list.findIndex((item) => item.path === selectedImage.path);
          if (currentIndex >= 0 && !isProfileReload) {
            const neighborPaths = [currentIndex + 1, currentIndex + 2, currentIndex - 1]
              .filter((idx) => idx >= 0 && idx < list.length)
              .map((idx) => list[idx].path)
              .filter(Boolean);
            if (neighborPaths.length > 0) {
              invoke(Invokes.PrefetchNeighborImages, { paths: neighborPaths }).catch(() => {});
            }
          }
        } catch (err) {
          if (isEffectActive) {
            console.error('Failed to load image:', err);
            message.error(`Failed to load image: ${err}`);
            setEditor((state) =>
              state.selectedImage?.path === selectedImage.path ? { imageLoadError: String(err) } : {},
            );
          }
        } finally {
          if (isEffectActive) {
            setLibrary({ isViewLoading: false });
          }
        }
      };

      useEditorStore.getState().patchesSentToBackend.clear();
      if (!isProfileReload) void loadProvisionalPreview();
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

  useEffect(() => {
    if (selectedImage?.path && selectedImage.isReady && (finalPreviewUrl || isWgpuActive)) {
      cachedEditStateRef.current = {
        adjustments,
        histogram,
        waveform,
        finalPreviewUrl,
        uncroppedPreviewUrl: uncroppedAdjustedPreviewUrl,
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
    uncroppedAdjustedPreviewUrl,
    originalSize,
    previewSize,
    isWgpuActive,
    cachedEditStateRef,
  ]);
}
