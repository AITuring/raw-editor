import { useEffect, useRef } from 'react';
import { listen } from '@tauri-apps/api/event';
import { convertFileSrc } from '@tauri-apps/api/core';
import { Status } from '../components/ui/ExportImportProperties';
import type { HistogramData, WaveformData } from '../components/ui/AppProperties';
import { useProcessStore } from '../store/useProcessStore';
import { useEditorStore } from '../store/useEditorStore';
import { useUIStore } from '../store/useUIStore';
import type { ImageStackResultSize, ImageStackSoftRegion, ImageStackSoftRegions } from '../store/useUIStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { BASIC_MODE } from '../basic/runtime';
import { IMAGE_STACK_PIPELINE_VERSION } from '../utils/imageStackPipeline';
import { disposeTauriListener, isMissingTauriListenerError } from '../utils/tauriListenerCleanup';

interface TauriListenerProps {
  refreshAllFolderTrees: () => void;
  handleSelectSubfolder: (path: string, isNewRoot?: boolean, preloadedImages?: any[], expandParents?: boolean) => void;
  refreshImageList: () => void;
  markGenerated: (path: string) => void;
}

const normalizeImageStackPath = (path: string): string => path.split('?vc=')[0].replace(/\\/g, '/');

const isFiniteNumber = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);

/** The soft regions of an image-stack result, or null when the payload has none or is malformed. */
const parseImageStackSoftRegions = (payload: unknown): ImageStackSoftRegions | null => {
  if (!payload || typeof payload !== 'object') return null;
  const record = payload as Record<string, unknown>;
  if (!Array.isArray(record.regions)) return null;
  const regions: ImageStackSoftRegion[] = [];
  for (const region of record.regions) {
    if (!region || typeof region !== 'object') continue;
    const { x, y, width, height, kind } = region as Record<string, unknown>;
    if (!isFiniteNumber(x) || !isFiniteNumber(y) || !isFiniteNumber(width) || !isFiniteNumber(height)) continue;
    if (kind !== 'sources_soft' && kind !== 'sharper_source_unused') continue;
    regions.push({ x, y, width, height, kind });
  }
  if (regions.length === 0) return null;
  const size = record.outputSize;
  const outputSize =
    Array.isArray(size) && size.length === 2 && isFiniteNumber(size[0]) && isFiniteNumber(size[1]) && size[0] > 0
      ? { width: size[0], height: size[1] }
      : null;
  return {
    outputSize,
    count: regions.length,
    sourcesSoft: regions.filter((region) => region.kind === 'sources_soft').length,
    overviewPath:
      typeof record.overviewPath === 'string' && record.overviewPath.length > 0
        ? convertFileSrc(record.overviewPath.replace(/\\/g, '/'))
        : null,
    regions,
  };
};

const parseImageStackResultSize = (payload: any): ImageStackResultSize | null => {
  const sourceWidth = payload?.sourceWidth;
  const sourceHeight = payload?.sourceHeight;
  const fullCanvasWidth = payload?.fullCanvasWidth;
  const fullCanvasHeight = payload?.fullCanvasHeight;
  const renderScale = payload?.renderScale;
  if (!isFiniteNumber(sourceWidth) || sourceWidth <= 0 || !isFiniteNumber(sourceHeight) || sourceHeight <= 0) {
    return null;
  }
  return {
    width: sourceWidth,
    height: sourceHeight,
    ...(isFiniteNumber(fullCanvasWidth) &&
    fullCanvasWidth > 0 &&
    isFiniteNumber(fullCanvasHeight) &&
    fullCanvasHeight > 0 &&
    isFiniteNumber(renderScale) &&
    renderScale > 0
      ? { fullCanvasWidth, fullCanvasHeight, renderScale }
      : {}),
  };
};

const parseImageStackSkippedSources = (payload: unknown): string[] =>
  Array.isArray(payload) ? payload.filter((path): path is string => typeof path === 'string') : [];

const resolveImageStackPreviewSources = (
  payload: any,
): { previewSource: string | null; detailPreviewSource: string | null } => {
  const previewPath = payload?.previewPath;
  const detailPreviewPath = payload?.detailPreviewPath;
  const previewSource =
    typeof previewPath === 'string' && previewPath.length > 0
      ? convertFileSrc(previewPath.replace(/\\/g, '/'))
      : (payload?.base64 ?? null);
  const detailPreviewSource =
    typeof detailPreviewPath === 'string' && detailPreviewPath.length > 0
      ? convertFileSrc(detailPreviewPath.replace(/\\/g, '/'))
      : previewSource;
  return { previewSource, detailPreviewSource };
};

const imageStackBasename = (path: string): string => {
  const normalized = normalizeImageStackPath(path);
  return normalized.slice(normalized.lastIndexOf('/') + 1);
};

const resolveImageStackOrder = (orderedPaths: unknown, sourcePaths: string[]): string[] | null => {
  if (
    !Array.isArray(orderedPaths) ||
    orderedPaths.length !== sourcePaths.length ||
    orderedPaths.some((path) => typeof path !== 'string' || path.length === 0)
  ) {
    return null;
  }

  const unused = new Set(sourcePaths);
  const resolved: string[] = [];
  for (const orderedPath of orderedPaths as string[]) {
    const normalized = normalizeImageStackPath(orderedPath);
    const exact = sourcePaths.find(
      (sourcePath) => unused.has(sourcePath) && normalizeImageStackPath(sourcePath) === normalized,
    );
    const match =
      exact ??
      sourcePaths.find(
        (sourcePath) => unused.has(sourcePath) && imageStackBasename(sourcePath) === imageStackBasename(orderedPath),
      );
    if (!match) return null;
    unused.delete(match);
    resolved.push(match);
  }
  return unused.size === 0 ? resolved : null;
};

export function useTauriListeners({
  refreshAllFolderTrees,
  handleSelectSubfolder,
  refreshImageList,
  markGenerated,
}: TauriListenerProps) {
  const refs = useRef({ refreshAllFolderTrees, handleSelectSubfolder, refreshImageList, markGenerated });

  useEffect(() => {
    refs.current = { refreshAllFolderTrees, handleSelectSubfolder, refreshImageList, markGenerated };
  });

  const thumbnailBuffer = useRef<Record<string, string>>({});
  const ratingBuffer = useRef<Record<string, number>>({});
  const editStatusBuffer = useRef<Record<string, boolean>>({});
  const flushHandle = useRef<number | null>(null);

  useEffect(() => {
    let isEffectActive = true;
    const resolvedUnlisteners: Array<() => void | Promise<void>> = [];

    const flushThumbnailBatch = () => {
      flushHandle.current = null;
      if (!isEffectActive) return;

      const pendingThumbs = thumbnailBuffer.current;
      const pendingRatings = ratingBuffer.current;
      const pendingEdits = editStatusBuffer.current;

      thumbnailBuffer.current = {};
      ratingBuffer.current = {};
      editStatusBuffer.current = {};

      if (Object.keys(pendingThumbs).length > 0) {
        useProcessStore.getState().setProcess((state) => ({
          thumbnails: { ...state.thumbnails, ...pendingThumbs },
        }));
      }

      if (Object.keys(pendingRatings).length > 0 || Object.keys(pendingEdits).length > 0) {
        useLibraryStore.getState().setLibrary((state) => ({
          imageRatings: { ...state.imageRatings, ...pendingRatings },
          imageList:
            Object.keys(pendingEdits).length > 0
              ? state.imageList.map((img) =>
                  pendingEdits[img.path] !== undefined ? { ...img, is_edited: pendingEdits[img.path] } : img,
                )
              : state.imageList,
        }));
      }
    };

    const scheduleFlush = () => {
      if (flushHandle.current !== null) return;
      flushHandle.current = requestAnimationFrame(flushThumbnailBatch);
    };

    const listeners = [
      listen<{ path: string; histogram: HistogramData | null; waveform: WaveformData | null }>(
        'analytics-update',
        ({ payload }) => {
          const { histogram, waveform } = payload;
          if (!isEffectActive || payload.path !== useEditorStore.getState().selectedImage?.path) return;

          const update: { histogram?: HistogramData; waveform?: WaveformData } = {};
          if (histogram != null) update.histogram = histogram;
          if (waveform != null) update.waveform = waveform;
          useEditorStore.getState().setEditor(update);
        },
      ),
      listen('open-with-file', (event: any) => {
        if (isEffectActive) useProcessStore.getState().setProcess({ initialFileToOpen: event.payload as string });
      }),
      listen('external-edit-session', (event: any) => {
        if (isEffectActive) useProcessStore.getState().setProcess({ externalEditSession: event.payload });
      }),
      listen('thumbnail-progress', (event: any) => {
        if (isEffectActive)
          useProcessStore
            .getState()
            .setProcess({ thumbnailProgress: { current: event.payload.current, total: event.payload.total } });
      }),
      listen('thumbnail-generation-complete', () => {
        if (isEffectActive) useProcessStore.getState().setProcess({ thumbnailProgress: { current: 0, total: 0 } });
      }),
      listen('thumbnail-generated', (event: any) => {
        if (!isEffectActive) return;
        const { path, thumbnailPath, rating, is_edited, data } = event.payload;

        if (thumbnailPath) {
          thumbnailBuffer.current[path] = convertFileSrc(thumbnailPath.replace(/\\/g, '/'));
          refs.current.markGenerated(path);
        } else if (data) {
          thumbnailBuffer.current[path] = data;
          refs.current.markGenerated(path);
        }
        if (rating !== undefined) {
          ratingBuffer.current[path] = rating;
        }
        if (is_edited !== undefined) {
          editStatusBuffer.current[path] = is_edited;
        }
        if (thumbnailPath || data || rating !== undefined || is_edited !== undefined) {
          scheduleFlush();
        }
      }),
      listen('image-metadata-loaded', (event: any) => {
        if (!isEffectActive) return;
        const { path, rating, is_edited, tags } = event.payload;

        useLibraryStore.getState().setLibrary((state) => ({
          imageRatings: { ...state.imageRatings, [path]: rating },
          imageList: state.imageList.map((img) =>
            img.path === path ? { ...img, is_edited, tags: tags ?? img.tags } : img,
          ),
        }));
      }),
      listen('ai-model-download-start', (event: any) => {
        if (isEffectActive) useProcessStore.getState().setProcess({ aiModelDownloadStatus: event.payload });
      }),
      listen('ai-model-download-finish', () => {
        if (isEffectActive) useProcessStore.getState().setProcess({ aiModelDownloadStatus: null });
      }),
      listen('indexing-started', () => {
        if (isEffectActive)
          useProcessStore.getState().setProcess({ isIndexing: true, indexingProgress: { current: 0, total: 0 } });
      }),
      listen('indexing-progress', (event: any) => {
        if (isEffectActive) useProcessStore.getState().setProcess({ indexingProgress: event.payload });
      }),
      listen('indexing-finished', () => {
        if (isEffectActive) {
          useProcessStore.getState().setProcess({ isIndexing: false, indexingProgress: { current: 0, total: 0 } });
          const currentPath = useLibraryStore.getState().currentFolderPath;
          if (currentPath) {
            refs.current.refreshImageList();
          }
        }
      }),
      listen('batch-export-progress', (event: any) => {
        if (isEffectActive) useProcessStore.getState().setExportState({ progress: event.payload });
      }),
      listen('export-complete', () => {
        if (isEffectActive) useProcessStore.getState().setExportState({ status: Status.Success });
      }),
      listen('export-error', (event: any) => {
        if (isEffectActive)
          useProcessStore.getState().setExportState({
            status: Status.Error,
            errorMessage: typeof event.payload === 'string' ? event.payload : 'Unknown error',
          });
      }),
      listen('export-cancelling', () => {
        if (isEffectActive) useProcessStore.getState().setExportState({ status: Status.Cancelling });
      }),
      listen('export-cancelled', () => {
        if (isEffectActive) useProcessStore.getState().setExportState({ status: Status.Cancelled });
      }),
      listen('import-start', (event: any) => {
        if (isEffectActive)
          useProcessStore.getState().setImportState({
            errorMessage: '',
            path: '',
            progress: { current: 0, total: event.payload.total },
            status: Status.Importing,
          });
      }),
      listen('import-progress', (event: any) => {
        if (isEffectActive)
          useProcessStore.getState().setImportState({
            path: event.payload.path,
            progress: { current: event.payload.current, total: event.payload.total },
          });
      }),
      listen('import-complete', () => {
        if (isEffectActive) {
          useProcessStore.getState().setImportState({ status: Status.Success });
          refs.current.refreshAllFolderTrees();
          const currentPath = useLibraryStore.getState().currentFolderPath;
          if (currentPath) {
            refs.current.handleSelectSubfolder(currentPath, false);
          }
        }
      }),
      listen('import-error', (event: any) => {
        if (isEffectActive)
          useProcessStore.getState().setImportState({
            status: Status.Error,
            errorMessage: typeof event.payload === 'string' ? event.payload : 'Unknown error',
          });
      }),
      listen('denoise-progress', (event: any) => {
        if (isEffectActive)
          useUIStore.getState().setUI((state) => ({
            denoiseModalState: { ...state.denoiseModalState, progressMessage: event.payload as string },
          }));
      }),
      listen('denoise-complete', (event: any) => {
        if (isEffectActive) {
          const payload = event.payload;
          const isObject = typeof payload === 'object' && payload !== null;
          useUIStore.getState().setUI((state) => ({
            denoiseModalState: {
              ...state.denoiseModalState,
              isProcessing: false,
              previewBase64: isObject ? payload.denoised : payload,
              originalBase64: isObject ? payload.original : null,
              progressMessage: null,
            },
          }));
        }
      }),
      listen('denoise-error', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            denoiseModalState: {
              ...state.denoiseModalState,
              isProcessing: false,
              error: String(event.payload),
              progressMessage: null,
            },
          }));
        }
      }),
      listen('wgpu-frame-ready', (event: any) => {
        if (!BASIC_MODE && isEffectActive && event.payload?.path === useEditorStore.getState().selectedImage?.path) {
          useEditorStore.getState().setEditor({ hasRenderedFirstFrame: true, provisionalPreviewSize: null });
        }
      }),
      listen('panorama-progress', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => {
            if (state.panoramaModalState.finalImageBase64 || state.panoramaModalState.error) return state;
            return { panoramaModalState: { ...state.panoramaModalState, progressMessage: event.payload } };
          });
        }
      }),
      listen('panorama-complete', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            panoramaModalState: {
              ...state.panoramaModalState,
              error: null,
              finalImageBase64: event.payload.base64,
              isProcessing: false,
              progressMessage: null,
            },
          }));
        }
      }),
      listen('panorama-error', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            panoramaModalState: {
              ...state.panoramaModalState,
              error: String(event.payload),
              finalImageBase64: null,
              isProcessing: false,
              progressMessage: null,
            },
          }));
        }
      }),
      listen('image-stack-progress', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => {
            if (state.imageStackModalState.finalImageBase64 || state.imageStackModalState.error) return state;
            return {
              imageStackModalState: {
                ...state.imageStackModalState,
                progressMessage: String(event.payload ?? ''),
              },
            };
          });
        }
      }),
      listen('image-stack-complete', (event: any) => {
        if (isEffectActive) {
          const requestId = event.payload?.requestId;
          const resultId = event.payload?.resultId;
          const pipelineVersion = event.payload?.pipelineVersion;
          const orderedPaths = event.payload?.orderedPaths;
          const resultSize = parseImageStackResultSize(event.payload);
          const softRegions = parseImageStackSoftRegions(event.payload?.softRegions);
          const stationsUnrelated = event.payload?.stationsUnrelated === true;
          const skippedSources = parseImageStackSkippedSources(event.payload?.skippedSources);
          const stackReportPath =
            typeof event.payload?.stackReportPath === 'string' && event.payload.stackReportPath.length > 0
              ? event.payload.stackReportPath
              : null;
          const { previewSource, detailPreviewSource } = resolveImageStackPreviewSources(event.payload);
          useUIStore.getState().setUI((state) => {
            if (typeof requestId !== 'string' || requestId !== state.imageStackModalState.requestId) {
              return state;
            }
            if (pipelineVersion !== IMAGE_STACK_PIPELINE_VERSION) {
              return {
                imageStackModalState: {
                  ...state.imageStackModalState,
                  detailImageBase64: null,
                  diagnosticDetailImageBase64: null,
                  diagnosticPreviewBase64: null,
                  error:
                    'The image-stack backend is out of date. Fully quit and restart RAW Editor before stacking again.',
                  finalImageBase64: null,
                  isProcessing: false,
                  progressMessage: null,
                  resultId: null,
                  lastSavedPath: null,
                  resultSize: null,
                  softRegions: null,
                  skippedSources: null,
                  stationsUnrelated: false,
                },
              };
            }
            if (typeof resultId !== 'string' || !previewSource) {
              return state;
            }
            const resolvedOrder = resolveImageStackOrder(orderedPaths, state.imageStackModalState.sourcePaths);
            return {
              imageStackModalState: {
                ...state.imageStackModalState,
                detailImageBase64: detailPreviewSource,
                diagnosticDetailImageBase64: null,
                diagnosticPreviewBase64: null,
                error: null,
                finalImageBase64: previewSource,
                isProcessing: false,
                progressMessage: null,
                resultId,
                lastSavedPath: null,
                resultSize,
                softRegions,
                skippedSources,
                stackReportPath,
                stationsUnrelated,
                ...(resolvedOrder ? { sourcePaths: resolvedOrder } : {}),
              },
            };
          });
        }
      }),
      listen('image-stack-error', (event: any) => {
        if (isEffectActive) {
          const requestId = event.payload?.requestId;
          const message = event.payload?.message ?? event.payload;
          const { previewSource, detailPreviewSource } = resolveImageStackPreviewSources(event.payload);
          const resultSize = previewSource ? parseImageStackResultSize(event.payload) : null;
          const softRegions = previewSource ? parseImageStackSoftRegions(event.payload?.softRegions) : null;
          const skippedSources = previewSource ? parseImageStackSkippedSources(event.payload?.skippedSources) : null;
          const stationsUnrelated = previewSource ? event.payload?.stationsUnrelated === true : false;
          const stackReportPath =
            typeof event.payload?.stackReportPath === 'string' && event.payload.stackReportPath.length > 0
              ? event.payload.stackReportPath
              : null;
          useUIStore.getState().setUI((state) => {
            if (typeof requestId !== 'string' || requestId !== state.imageStackModalState.requestId) return state;
            return {
              imageStackModalState: {
                ...state.imageStackModalState,
                detailImageBase64: null,
                diagnosticDetailImageBase64: detailPreviewSource,
                diagnosticPreviewBase64: previewSource,
                error: String(message),
                finalImageBase64: null,
                isProcessing: false,
                progressMessage: null,
                resultId: null,
                lastSavedPath: null,
                resultSize,
                softRegions,
                skippedSources,
                stackReportPath,
                stationsUnrelated,
              },
            };
          });
        }
      }),
      listen('hdr-progress', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            hdrModalState: {
              ...state.hdrModalState,
              error: null,
              finalImageBase64: null,
              isOpen: true,
              progressMessage: event.payload,
            },
          }));
        }
      }),
      listen('hdr-complete', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            hdrModalState: {
              ...state.hdrModalState,
              error: null,
              finalImageBase64: event.payload.base64,
              isProcessing: false,
              progressMessage: 'Hdr Ready',
            },
          }));
        }
      }),
      listen('hdr-error', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            hdrModalState: {
              ...state.hdrModalState,
              error: String(event.payload),
              finalImageBase64: null,
              isProcessing: false,
              progressMessage: 'An error occurred.',
            },
          }));
        }
      }),
      listen('culling-start', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            cullingModalState: {
              ...state.cullingModalState,
              isOpen: true,
              progress: { current: 0, total: event.payload, stage: 'Initializing...' },
              suggestions: null,
              error: null,
            },
          }));
        }
      }),
      listen('culling-progress', (event: any) => {
        if (isEffectActive) {
          useUIStore
            .getState()
            .setUI((state) => ({ cullingModalState: { ...state.cullingModalState, progress: event.payload } }));
        }
      }),
      listen('culling-complete', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            cullingModalState: { ...state.cullingModalState, progress: null, suggestions: event.payload },
          }));
        }
      }),
      listen('culling-error', (event: any) => {
        if (isEffectActive) {
          useUIStore.getState().setUI((state) => ({
            cullingModalState: { ...state.cullingModalState, progress: null, error: String(event.payload) },
          }));
        }
      }),
    ];

    listeners.forEach((listenerPromise) => {
      void listenerPromise
        .then((unlisten) => {
          if (isEffectActive) {
            resolvedUnlisteners.push(unlisten);
            return;
          }
          return disposeTauriListener(unlisten);
        })
        .catch((error) => {
          if (!isMissingTauriListenerError(error)) {
            console.error('Failed to register Tauri listener:', error);
          }
        });
    });

    return () => {
      isEffectActive = false;
      if (flushHandle.current !== null) {
        cancelAnimationFrame(flushHandle.current);
        flushHandle.current = null;
      }
      thumbnailBuffer.current = {};
      ratingBuffer.current = {};
      editStatusBuffer.current = {};
      resolvedUnlisteners.forEach((unlisten) => {
        void disposeTauriListener(unlisten);
      });
    };
  }, []);
}
