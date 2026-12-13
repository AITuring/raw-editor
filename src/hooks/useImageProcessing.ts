import React, { useCallback, useEffect, useRef, useMemo } from 'react';
import { invoke } from '@tauri-apps/api/core';
import debounce from 'lodash.debounce';
import { useEditorStore } from '../store/useEditorStore';
import { useUIStore } from '../store/useUIStore';
import { useSettingsStore } from '../store/useSettingsStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { Adjustments, COPYABLE_ADJUSTMENT_KEYS } from '../utils/adjustments';
import { Invokes, Panel } from '../components/ui/AppProperties';
import { loadedBatchEdits } from '../utils/autoBatch';
import { applyEditsToPaths, debouncedSave } from './useEditorActions';
import { globalImageCache } from '../utils/ImageLRUCache';
import { parsePreviewResponse } from '../utils/previewProtocol';
import { createImageObjectUrl, revokeImageObjectUrl } from '../utils/imageObjectUrl';
import { calculatePreviewTargetResolution, resolvePreviewRenderPlan } from '../utils/previewResolution';
import { cropForTransfer } from '../utils/cropUtils';
import { message } from '../components/ui/messageApi';
import i18n from '../i18n';
import { BASIC_MODE } from '../basic/runtime';
import { createLatestOnlyAsyncQueue } from '../utils/latestOnlyAsyncQueue';

interface UncroppedPreviewRequest {
  adjustments: Adjustments;
  key: string;
  path: string;
  revision: number;
}

interface PendingApplyRequest {
  adjustments: Adjustments;
  dragging: boolean;
  targetRes?: number;
}

// The native preview worker is latest-only as well. Keeping a single IPC
// request in flight prevents superseded renders from occupying the command
// queue while the user is still moving a slider.
const MAX_PREVIEW_REQUESTS_IN_FLIGHT = 1;
const PREVIEW_SETTLE_DELAY_MS = 16;

export function useImageProcessing(
  transformWrapperRef: any,
  prevAdjustmentsRef: React.RefObject<any>,
  renderRefs: {
    previewJobIdRef: React.RefObject<number>;
    latestRenderedJobIdRef: React.RefObject<number>;
    currentResRef: React.RefObject<number>;
  },
) {
  const { previewJobIdRef, latestRenderedJobIdRef, currentResRef } = renderRefs;

  const selectedImage = useEditorStore((state) => state.selectedImage);
  const adjustments = useEditorStore((state) => state.adjustments);
  const previewOverride = useEditorStore((state) => state.previewOverride);
  const cropEditBase = useEditorStore((state) => state.cropEditBase);
  const cropPreviewRetry = useEditorStore((state) => state.cropPreviewRetry);
  const imageLoadRevision = useEditorStore((state) => state.imageLoadRevision);
  const isWaveformVisible = useEditorStore((state) => state.isWaveformVisible);
  const activeWaveformChannel = useEditorStore((state) => state.activeWaveformChannel);
  const displaySize = useEditorStore((state) => state.displaySize);
  const viewportRevision = useEditorStore((state) => state.viewportRevision);
  const baseRenderSize = useEditorStore((state) => state.baseRenderSize);
  const originalSize = useEditorStore((state) => state.originalSize);
  const showOriginal = useEditorStore((state) => state.showOriginal);
  const splitCompare = useEditorStore((state) => state.splitCompare);
  const needsOriginalPreview = showOriginal || splitCompare;
  const isSliderDragging = useEditorStore((state) => state.isSliderDragging);
  const transformedOriginalUrl = useEditorStore((state) => state.transformedOriginalUrl);
  const setEditor = useEditorStore((state) => state.setEditor);

  const activeView = useUIStore((state) => state.activeView);
  const activeRightPanel = useUIStore((state) => state.activeRightPanel);
  const appSettings = useSettingsStore((state) => state.appSettings);
  const multiSelectedPaths = useLibraryStore((state) => state.multiSelectedPaths);

  const inFlightCountRef = useRef(0);
  const pendingApplyRef = useRef<PendingApplyRequest | null>(null);
  const currentOriginalResRef = useRef<number>(0);
  const originalPreviewJobIdRef = useRef(0);
  const requestedUncroppedPreviewRef = useRef<string | null>(null);
  const cropPreviewSessionRef = useRef(0);
  const lastViewportRequestKeyRef = useRef<string | null>(null);
  const dragIdleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const activeWaveformChannelRef = useRef(activeWaveformChannel);
  activeWaveformChannelRef.current = activeWaveformChannel;

  const selectedImagePathRef = useRef<string | null>(null);
  useEffect(() => {
    selectedImagePathRef.current = selectedImage?.path ?? null;
  }, [selectedImage?.path]);

  const uncroppedPreviewAdjustmentsRef = useRef(adjustments);
  uncroppedPreviewAdjustmentsRef.current = adjustments;

  const uncroppedPreviewKey = useMemo(() => {
    const previewAdjustments: Partial<Adjustments> = { ...adjustments };
    delete previewAdjustments.crop;
    delete previewAdjustments.aspectRatio;
    delete previewAdjustments.constrainCrop;
    delete previewAdjustments.rotation;
    return JSON.stringify(previewAdjustments);
  }, [adjustments]);

  const geometricAdjustmentsKey = useMemo(() => {
    if (!adjustments) return '';
    const {
      crop,
      rotation,
      flipHorizontal,
      flipVertical,
      orientationSteps,
      transformDistortion,
      transformProjection,
      transformVertical,
      transformHorizontal,
      transformRotate,
      transformAspect,
      transformScale,
      transformXOffset,
      transformYOffset,
      lensDistortionAmount,
      lensVignetteAmount,
      lensTcaAmount,
      lensDistortionEnabled,
      lensTcaEnabled,
      lensVignetteEnabled,
      lensDistortionParams,
    } = adjustments;
    return JSON.stringify({
      crop,
      rotation,
      flipHorizontal,
      flipVertical,
      orientationSteps,
      transformDistortion,
      transformProjection,
      transformVertical,
      transformHorizontal,
      transformRotate,
      transformAspect,
      transformScale,
      transformXOffset,
      transformYOffset,
      lensDistortionAmount,
      lensVignetteAmount,
      lensTcaAmount,
      lensDistortionEnabled,
      lensTcaEnabled,
      lensVignetteEnabled,
      lensDistortionParams,
    });
  }, [
    adjustments?.crop,
    adjustments?.rotation,
    adjustments?.flipHorizontal,
    adjustments?.flipVertical,
    adjustments?.orientationSteps,
    adjustments?.transformDistortion,
    adjustments?.transformProjection,
    adjustments?.transformVertical,
    adjustments?.transformHorizontal,
    adjustments?.transformRotate,
    adjustments?.transformAspect,
    adjustments?.transformScale,
    adjustments?.transformXOffset,
    adjustments?.transformYOffset,
    adjustments?.lensDistortionAmount,
    adjustments?.lensVignetteAmount,
    adjustments?.lensTcaAmount,
    adjustments?.lensDistortionEnabled,
    adjustments?.lensTcaEnabled,
    adjustments?.lensVignetteEnabled,
    adjustments?.lensDistortionParams,
  ]);

  const calculateROI = useCallback(() => {
    if (!transformWrapperRef.current) return null;
    const state = transformWrapperRef.current.instance.transformState;
    if (!state) return null;

    if (!baseRenderSize) return null;

    const { scale, positionX, positionY } = state;
    const { width: baseW, height: baseH, offsetX, offsetY, containerWidth, containerHeight } = baseRenderSize;

    if (!baseW || !baseH || !containerWidth || !containerHeight) return null;
    if (scale <= 1.01) return null;

    const overscanScreenPixels = 96;
    const paddingX = overscanScreenPixels / (baseW * scale);
    const paddingY = overscanScreenPixels / (baseH * scale);

    const visibleLeft = -positionX / scale;
    const visibleTop = -positionY / scale;
    const visibleRight = visibleLeft + containerWidth / scale;
    const visibleBottom = visibleTop + containerHeight / scale;

    const imgLeft = offsetX;
    const imgTop = offsetY;
    const imgRight = offsetX + baseW;
    const imgBottom = offsetY + baseH;

    const intersectLeft = Math.max(visibleLeft, imgLeft);
    const intersectTop = Math.max(visibleTop, imgTop);
    const intersectRight = Math.min(visibleRight, imgRight);
    const intersectBottom = Math.min(visibleBottom, imgBottom);

    if (intersectLeft >= intersectRight || intersectTop >= intersectBottom) {
      return null;
    }

    const roiX = (intersectLeft - imgLeft) / baseW;
    const roiY = (intersectTop - imgTop) / baseH;
    const roiW = (intersectRight - intersectLeft) / baseW;
    const roiH = (intersectBottom - intersectTop) / baseH;

    const clampedX = Math.max(0, roiX - paddingX);
    const clampedY = Math.max(0, roiY - paddingY);
    const clampedRight = Math.min(1, roiX + roiW + paddingX);
    const clampedBottom = Math.min(1, roiY + roiH + paddingY);
    const clampedW = clampedRight - clampedX;
    const clampedH = clampedBottom - clampedY;

    if (clampedW > 0.999 && clampedH > 0.999) return null;

    return [clampedX, clampedY, clampedW, clampedH] as [number, number, number, number];
  }, [baseRenderSize, transformWrapperRef]);

  const executeApplyAdjustments = useCallback(
    async (currentAdjustments: Adjustments, dragging: boolean = false, targetRes?: number) => {
      const currentPath = selectedImage?.path;
      if (!currentPath) return;

      const payload = structuredClone(currentAdjustments);
      const { patchesSentToBackend } = useEditorStore.getState();
      const newlySentPatches = new Set<string>();

      const processSubMasks = (subMasks: any[]) => {
        if (!Array.isArray(subMasks)) return;
        subMasks.forEach((sm: any) => {
          if (sm.id && sm.parameters) {
            const keys = ['mask_data_base64', 'maskDataBase64'];
            let foundMaskData = false;

            for (const key of keys) {
              if (sm.parameters[key] !== undefined && sm.parameters[key] !== null) {
                foundMaskData = true;
                if (patchesSentToBackend.has(sm.id)) {
                  sm.parameters[key] = null;
                }
              }
            }
            if (foundMaskData && !patchesSentToBackend.has(sm.id)) {
              newlySentPatches.add(sm.id);
            }
          }
        });
      };

      if (payload.aiPatches && Array.isArray(payload.aiPatches)) {
        payload.aiPatches.forEach((p: any) => {
          // A fully erased stroke patch stores null as its actual state.
          if (
            p.subMasks?.some(
              (mask: { type: string }) => mask.type === 'remove-line' || mask.type === 'reduce-reflection',
            )
          )
            return;
          if (p.id && p.patchData && !p.isLoading) {
            if (patchesSentToBackend.has(p.id)) {
              p.patchData = null;
            } else {
              newlySentPatches.add(p.id);
            }
          }
          if (p.subMasks) processSubMasks(p.subMasks);
        });
      }

      if (payload.masks && Array.isArray(payload.masks)) {
        payload.masks.forEach((container: any) => {
          if (container.subMasks) processSubMasks(container.subMasks);
        });
      }

      const jobId = ++previewJobIdRef.current;
      const roi = calculateROI();
      const renderPlan = resolvePreviewRenderPlan({
        requestedResolution: targetRes ?? appSettings?.editorPreviewResolution ?? 1920,
        originalSize,
        isInteractive: dragging,
        hasViewportRoi: roi !== null,
        editorPreviewResolution: appSettings?.editorPreviewResolution,
        livePreviewQuality: appSettings?.livePreviewQuality,
      });

      try {
        const buffer: ArrayBuffer = await invoke(Invokes.ApplyAdjustments, {
          jsAdjustments: payload,
          isInteractive: dragging,
          targetResolution: renderPlan.targetResolution,
          renderTier: renderPlan.tier,
          roi: roi || null,
          computeWaveform: !dragging && !!isWaveformVisible && !BASIC_MODE,
          activeWaveformChannel: !dragging && !BASIC_MODE ? activeWaveformChannelRef.current || null : null,
          // The native display surface is still available in full/debug mode.
          // Basic mode keeps the processed JPEG in the WebView so a failed
          // native-surface handoff can never leave the editor blank.
          preferNativeDisplay: !BASIC_MODE,
        });

        if (newlySentPatches.size > 0) {
          newlySentPatches.forEach((id) => patchesSentToBackend.add(id));
        }

        if (currentPath !== selectedImagePathRef.current) return;

        if (buffer && buffer.byteLength > 0 && jobId >= latestRenderedJobIdRef.current) {
          latestRenderedJobIdRef.current = jobId;

          const response = parsePreviewResponse(buffer);
          if (response.kind === 'wgpu') {
            setEditor((state) => {
              if (state.interactivePatch && state.interactivePatch.url) URL.revokeObjectURL(state.interactivePatch.url);
              return { interactivePatch: null };
            });
            return;
          }

          if (response.kind === 'patch') {
            const blob = new Blob([response.imageBuffer], { type: 'image/jpeg' });
            const url = URL.createObjectURL(blob);

            setEditor((state) => {
              const previousPatchUrl = state.interactivePatch?.url;
              if (previousPatchUrl) setTimeout(() => URL.revokeObjectURL(previousPatchUrl), 100);
              return {
                interactivePatch: {
                  url,
                  normX: response.normX,
                  normY: response.normY,
                  normW: response.normW,
                  normH: response.normH,
                },
              };
            });
          } else {
            const blob = new Blob([response.imageBuffer], { type: 'image/jpeg' });
            const url = URL.createObjectURL(blob);

            if (currentPath !== selectedImagePathRef.current || jobId < latestRenderedJobIdRef.current) {
              URL.revokeObjectURL(url);
              return;
            }

            setEditor((state) => {
              const prevUrl = state.finalPreviewUrl;
              if (prevUrl && prevUrl.startsWith('blob:') && !globalImageCache.isProtected(prevUrl)) {
                setTimeout(() => {
                  if (!globalImageCache.isProtected(prevUrl)) {
                    URL.revokeObjectURL(prevUrl);
                  }
                }, 250);
              }
              return { finalPreviewUrl: url, provisionalPreviewSize: null };
            });

            setEditor((state) => {
              const previousPatchUrl = state.interactivePatch?.url;
              if (previousPatchUrl) setTimeout(() => URL.revokeObjectURL(previousPatchUrl), 500);
              return { interactivePatch: null };
            });
          }
        }
      } catch (err) {
        if (err !== 'Superseded or worker failed') {
          console.error('Failed to apply adjustments:', err);
        }
        if (!dragging) {
          setEditor((state) => {
            if (state.interactivePatch && state.interactivePatch.url) URL.revokeObjectURL(state.interactivePatch.url);
            return { interactivePatch: null };
          });
        }
      }
    },
    [
      selectedImage?.path,
      calculateROI,
      isWaveformVisible,
      setEditor,
      previewJobIdRef,
      latestRenderedJobIdRef,
      appSettings?.editorPreviewResolution,
      appSettings?.livePreviewQuality,
      originalSize,
    ],
  );

  const flushPipeline = useCallback(() => {
    if (inFlightCountRef.current >= MAX_PREVIEW_REQUESTS_IN_FLIGHT) return;
    if (!pendingApplyRef.current) return;

    const { adjustments, dragging, targetRes } = pendingApplyRef.current;
    pendingApplyRef.current = null;

    inFlightCountRef.current += 1;

    executeApplyAdjustments(adjustments, dragging, targetRes).finally(() => {
      inFlightCountRef.current -= 1;
      if (pendingApplyRef.current) {
        queueMicrotask(() => flushPipeline());
      }
    });
  }, [executeApplyAdjustments]);

  const applyAdjustments = useCallback(
    (currentAdjustments: Adjustments, dragging: boolean = false, targetRes?: number) => {
      if (!selectedImage?.isReady) return;

      // Settled renders use the same latest-only lane as interactive renders.
      // This keeps a release render from racing a still-running drag frame.
      pendingApplyRef.current = { adjustments: currentAdjustments, dragging, targetRes };
      flushPipeline();
    },
    [selectedImage?.isReady, flushPipeline],
  );

  const isCurrentCropPreview = useCallback((request: UncroppedPreviewRequest) => {
    const editor = useEditorStore.getState();
    const ui = useUIStore.getState();
    return (
      requestedUncroppedPreviewRef.current === request.key &&
      editor.selectedImage?.path === request.path &&
      editor.imageLoadRevision === request.revision &&
      ui.activeView === 'editor' &&
      ui.activeRightPanel === Panel.Crop
    );
  }, []);

  const uncroppedPreviewQueue = useMemo(
    () =>
      createLatestOnlyAsyncQueue<UncroppedPreviewRequest, ArrayBuffer>({
        execute: (request) =>
          invoke(Invokes.GenerateUncroppedPreview, {
            jsAdjustments: request.adjustments,
            path: request.path,
          }),
        getKey: (request) => request.key,
        onBusyChange: (busy) => setEditor({ isCropPreviewUpdating: busy }),
        onError: (error, request) => {
          if (isCurrentCropPreview(request)) {
            console.error('Failed to generate uncropped preview:', error);
            setEditor({ uncroppedAdjustedPreviewUrl: null, cropPreviewFailed: true });
          }
        },
        onResult: (buffer, request) => {
          if (!isCurrentCropPreview(request)) return;
          const url = createImageObjectUrl(buffer, 'image/jpeg');
          if (!url) {
            setEditor({ uncroppedAdjustedPreviewUrl: null, cropPreviewFailed: true });
            return;
          }
          // Keep the developed image visible until the crop bitmap can be drawn.
          const image = new Image();
          setEditor({ isCropPreviewDecoding: true });
          image.src = url;
          void image.decode().then(
            () => {
              if (isCurrentCropPreview(request)) {
                setEditor({ uncroppedAdjustedPreviewUrl: url, isCropPreviewDecoding: false, cropPreviewFailed: false });
              } else {
                revokeImageObjectUrl(url);
              }
            },
            () => {
              revokeImageObjectUrl(url);
              if (isCurrentCropPreview(request)) {
                setEditor({ uncroppedAdjustedPreviewUrl: null, isCropPreviewDecoding: false, cropPreviewFailed: true });
              }
            },
          );
        },
      }),
    [isCurrentCropPreview, setEditor],
  );

  // React Strict Mode replays effect cleanup in development without recreating
  // this memoized queue. A permanent dispose here leaves crop preview submits
  // inert and produces a stable white workspace after switching to Crop.
  useEffect(
    () => () => {
      requestedUncroppedPreviewRef.current = null;
      cropPreviewSessionRef.current += 1;
      uncroppedPreviewQueue.cancel();
    },
    [uncroppedPreviewQueue],
  );

  const generateUncroppedPreview = useCallback(() => {
    const currentPath = selectedImage?.path;
    if (!selectedImage?.isReady || selectedImage.isNativeReady === false || !currentPath) return;
    const key = `${currentPath}:${imageLoadRevision}:${cropPreviewSessionRef.current}:${cropPreviewRetry}:${uncroppedPreviewKey}`;
    requestedUncroppedPreviewRef.current = key;
    setEditor({ cropPreviewFailed: false, isCropPreviewDecoding: false });
    uncroppedPreviewQueue.submit({
      adjustments: uncroppedPreviewAdjustmentsRef.current,
      key,
      path: currentPath,
      revision: imageLoadRevision,
    });
  }, [
    cropPreviewRetry,
    imageLoadRevision,
    selectedImage?.isNativeReady,
    selectedImage?.isReady,
    selectedImage?.path,
    setEditor,
    uncroppedPreviewKey,
    uncroppedPreviewQueue,
  ]);

  const calculateTargetRes = useCallback(() => {
    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
    return calculatePreviewTargetResolution({
      displaySize,
      baseRenderSize,
      originalSize,
      editorPreviewResolution: appSettings?.editorPreviewResolution,
      enableZoomHifi: appSettings?.enableZoomHifi,
      useFullDpiRendering: appSettings?.useFullDpiRendering,
      highResZoomMultiplier: appSettings?.highResZoomMultiplier,
      devicePixelRatio: dpr,
    });
  }, [
    appSettings?.enableZoomHifi,
    appSettings?.editorPreviewResolution,
    appSettings?.highResZoomMultiplier,
    appSettings?.useFullDpiRendering,
    displaySize.width,
    displaySize.height,
    baseRenderSize.width,
    baseRenderSize.height,
    originalSize,
  ]);

  const requestHiFiZoom = useMemo(
    () =>
      debounce((currentAdjustments: Adjustments, targetRes: number) => {
        currentResRef.current = targetRes;
        applyAdjustments(currentAdjustments, false, targetRes);
      }, 50),
    [applyAdjustments, currentResRef],
  );

  const generateOriginalPreview = useCallback(
    async (currentAdjustments: Adjustments, targetRes: number) => {
      const currentPath = selectedImagePathRef.current;
      if (!currentPath) return false;

      const imageRevision = useEditorStore.getState().imageLoadRevision;
      const jobId = ++originalPreviewJobIdRef.current;
      const buffer: ArrayBuffer = await invoke(Invokes.GenerateOriginalTransformedPreview, {
        jsAdjustments: currentAdjustments,
        path: currentPath,
        targetResolution: targetRes,
      });
      if (
        jobId !== originalPreviewJobIdRef.current ||
        currentPath !== selectedImagePathRef.current ||
        imageRevision !== useEditorStore.getState().imageLoadRevision
      ) {
        return false;
      }

      const url = createImageObjectUrl(buffer, 'image/jpeg');
      if (!url) throw new Error('Original preview returned no image data');
      currentOriginalResRef.current = targetRes;
      setEditor({ transformedOriginalUrl: url });
      return true;
    },
    [setEditor],
  );

  const requestHiFiOriginalZoom = useMemo(
    () =>
      debounce(async (currentAdjustments: Adjustments, targetRes: number) => {
        if (targetRes <= currentOriginalResRef.current) return;

        try {
          await generateOriginalPreview(currentAdjustments, targetRes);
        } catch (e) {
          console.error('Failed to generate hi-fi original preview:', e);
        }
      }, 200),
    [generateOriginalPreview],
  );

  useEffect(() => {
    if (activeView === 'editor' && activeRightPanel === Panel.Crop && selectedImage?.isReady) {
      generateUncroppedPreview();
    } else {
      requestedUncroppedPreviewRef.current = null;
      cropPreviewSessionRef.current += 1;
      uncroppedPreviewQueue.cancel();
      setEditor({
        uncroppedAdjustedPreviewUrl: null,
        isCropPreviewUpdating: false,
        isCropPreviewDecoding: false,
        cropPreviewFailed: false,
      });
    }
  }, [
    activeView,
    activeRightPanel,
    selectedImage?.isReady,
    generateUncroppedPreview,
    setEditor,
    uncroppedPreviewQueue,
  ]);

  useEffect(() => {
    if (activeView === 'editor' && selectedImage?.isReady && displaySize.width > 0 && !isSliderDragging) {
      let baseRes = calculateTargetRes();
      if (originalSize.width > 0 && originalSize.height > 0) {
        const maxRes = Math.max(originalSize.width, originalSize.height);
        if (baseRes > maxRes) baseRes = maxRes;
      }
      const finalRes = Math.round(baseRes);

      const roi = calculateROI();
      const roiKey = roi ? roi.map((value) => value.toFixed(5)).join(':') : 'full';
      const requestKey = `${selectedImage.path}:${finalRes}:${roiKey}`;
      if (requestKey !== lastViewportRequestKeyRef.current) {
        lastViewportRequestKeyRef.current = requestKey;
        requestHiFiZoom(adjustments, finalRes);
      }
    }
    return () => {
      requestHiFiZoom.cancel();
    };
  }, [
    activeView,
    displaySize.width,
    displaySize.height,
    viewportRevision,
    calculateTargetRes,
    calculateROI,
    selectedImage?.isReady,
    selectedImage?.path,
    isSliderDragging,
    requestHiFiZoom,
    originalSize,
  ]);

  useEffect(() => {
    if (!selectedImage?.isReady) return;

    if (dragIdleTimer.current) clearTimeout(dragIdleTimer.current);

    const targetRes = calculateTargetRes();
    const renderAdjustments = previewOverride ?? adjustments;

    // The crop workspace renders its draft through the uncropped queue.
    // Render and save the main preview once the crop is committed.
    if (activeView === 'editor' && activeRightPanel === Panel.Crop) {
      return;
    }

    if (activeView !== 'editor') {
      if (isSliderDragging) return;
    }

    if (isSliderDragging) {
      if (appSettings?.enableLivePreviews !== false) {
        applyAdjustments(renderAdjustments, true, targetRes);
      }
    } else {
      dragIdleTimer.current = setTimeout(() => {
        currentResRef.current = targetRes;

        applyAdjustments(renderAdjustments, false, targetRes);

        const editor = useEditorStore.getState();
        if (previewOverride || editor.cropEditBase) return;
        const previous = prevAdjustmentsRef.current;
        if (previous?.path === selectedImage.path && previous.adjustments === adjustments) return;
        if (
          loadedBatchEdits.delete(adjustments) ||
          (previous?.path !== selectedImage.path && editor.history[0] === adjustments)
        ) {
          prevAdjustmentsRef.current = { path: selectedImage.path, adjustments };
          return;
        }

        debouncedSave(selectedImage.path, adjustments);

        const otherPaths = multiSelectedPaths.filter((p) => p !== selectedImage.path);
        if (appSettings?.copyPasteSettings?.autoSync && otherPaths.length > 0) {
          const prev = prevAdjustmentsRef.current;
          if (prev && prev.path === selectedImage.path) {
            const delta: Partial<Adjustments> = {};
            const includedKeys = appSettings?.copyPasteSettings?.includedAdjustments || COPYABLE_ADJUSTMENT_KEYS;
            for (const key of Object.keys(adjustments) as Array<keyof Adjustments>) {
              if (includedKeys.includes(key as string)) {
                if (JSON.stringify(adjustments[key]) !== JSON.stringify(prev.adjustments[key])) {
                  (delta as any)[key] = adjustments[key];
                }
              }
            }
            if (Object.keys(delta).length > 0) {
              if (
                (delta.orientationSteps !== undefined || delta.aspectRatio !== undefined) &&
                includedKeys.includes('crop') &&
                adjustments.crop
              ) {
                delta.crop = adjustments.crop;
              }
              if (delta.crop) {
                delta.crop = cropForTransfer(
                  delta.crop,
                  selectedImage.width,
                  selectedImage.height,
                  adjustments.orientationSteps ?? 0,
                );
              }
              otherPaths.forEach((p) => globalImageCache.delete(p));
              applyEditsToPaths(otherPaths, delta, adjustments.processVersion).catch((err) => {
                message.error(i18n.t('editor.crop.transferFailed', { error: String(err) }));
              });
            }
          }
        }
        prevAdjustmentsRef.current = { path: selectedImage.path, adjustments };
      }, PREVIEW_SETTLE_DELAY_MS);
    }

    return () => {
      if (dragIdleTimer.current) clearTimeout(dragIdleTimer.current);
    };
  }, [
    activeView,
    activeRightPanel,
    adjustments,
    cropEditBase,
    previewOverride,
    selectedImage?.path,
    selectedImage?.isReady,
    isSliderDragging,
    multiSelectedPaths,
    appSettings?.enableLivePreviews,
    appSettings?.copyPasteSettings?.includedAdjustments,
    appSettings?.copyPasteSettings?.autoSync,
    isWaveformVisible,
  ]);

  useEffect(() => {
    originalPreviewJobIdRef.current += 1;
    setEditor({ transformedOriginalUrl: null });
    currentOriginalResRef.current = 0;
  }, [geometricAdjustmentsKey, imageLoadRevision, selectedImage?.path, setEditor]);

  useEffect(() => {
    if (
      activeView === 'editor' &&
      needsOriginalPreview &&
      selectedImage?.isReady &&
      displaySize.width > 0 &&
      !isSliderDragging
    ) {
      const targetRes = calculateTargetRes();
      if (targetRes > currentOriginalResRef.current) {
        requestHiFiOriginalZoom(adjustments, targetRes);
      }
    }
    return () => {
      requestHiFiOriginalZoom.cancel();
    };
  }, [
    activeView,
    needsOriginalPreview,
    displaySize.width,
    displaySize.height,
    calculateTargetRes,
    selectedImage?.isReady,
    isSliderDragging,
    requestHiFiOriginalZoom,
    originalSize,
  ]);

  useEffect(() => {
    let isEffectActive = true;
    const generate = async () => {
      if (activeView === 'editor' && needsOriginalPreview && selectedImage?.path && !transformedOriginalUrl) {
        try {
          const targetRes = calculateTargetRes();
          await generateOriginalPreview(adjustments, targetRes);
        } catch (e) {
          if (isEffectActive) {
            console.error('Failed to generate original preview:', e);
            setEditor({ showOriginal: false, splitCompare: false });
          }
        }
      }
    };
    generate();
    return () => {
      isEffectActive = false;
      originalPreviewJobIdRef.current += 1;
    };
  }, [
    activeView,
    needsOriginalPreview,
    selectedImage?.path,
    adjustments,
    transformedOriginalUrl,
    calculateTargetRes,
    generateOriginalPreview,
    setEditor,
  ]);

  return {
    applyAdjustments,
    executeApplyAdjustments,
  };
}
