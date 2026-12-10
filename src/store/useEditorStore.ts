import { invoke } from '@tauri-apps/api/core';
import { create } from 'zustand';
import { Adjustments, MaskContainer, normalizeLoadedAdjustments } from '../utils/adjustments';
import { SelectedImage, WaveformData, BrushSettings, Invokes } from '../components/ui/AppProperties';
import type { HistogramData } from '../components/ui/AppProperties';
import { ImageDimensions } from '../hooks/useImageRenderSize';
import { ToolType } from '../components/panel/right/Masks';
import type { CropGuideMode, UprightGuide, UprightMode } from '../types/crop';
import { LEGACY_DEFAULT_IMAGE_STATE, legacyStateToAdjustments } from '../basic/legacyAdjustmentAdapter';
import { revokeImageObjectUrlLater } from '../utils/imageObjectUrl';
import { message } from '../components/ui/messageApi';
import i18n from '../i18n';
import type { ColorSample, PinnedColorSampler } from '../utils/colorSampler';

export interface InteractivePatch {
  url: string;
  normX: number;
  normY: number;
  normW: number;
  normH: number;
}

const BASIC_INITIAL_ADJUSTMENTS = legacyStateToAdjustments(LEGACY_DEFAULT_IMAGE_STATE);

interface BaseRenderSize extends ImageDimensions {
  containerHeight: number;
  containerWidth: number;
  offsetX: number;
  offsetY: number;
}

interface EditorSnapshot {
  id: string;
  name: string;
  timestamp: number;
  adjustments: Adjustments;
}

type AdjustmentsUpdate = Partial<Adjustments> | ((previous: Adjustments) => Adjustments);

let snapshotWrite: Promise<void> | null = null;

interface EditorState {
  // Core Image & Adjustments
  selectedImage: SelectedImage | null;
  adjustments: Adjustments;
  previewOverride: Adjustments | null;
  cropEditBase: Adjustments | null;
  cropHistory: Adjustments[];
  cropHistoryIndex: number;
  cropHistoryInGesture: boolean;
  cropHistoryRestoreRevision: number;

  // History & Snapshots
  history: Adjustments[];
  historyIndex: number;
  openedAdjustments: Adjustments | null;
  previousImageAdjustments: Adjustments | null;
  isColorSamplerActive: boolean;
  cursorColorSample: ColorSample | null;
  pinnedColorSamplers: PinnedColorSampler[];
  maskOverlayColor: 'red' | 'green' | 'blue' | 'white' | 'black';
  maskOverlayMode: 'color' | 'whiteOnBlack' | 'blackOnWhite';
  visualizeSpots: boolean;
  visualizeSpotsThreshold: number;
  showDepthMapOverlay: boolean;
  isLensBlurFocusPickActive: boolean;
  snapshots: EditorSnapshot[];
  snapshotPath: string | null;
  snapshotSaving: boolean;
  activeSnapshotId: string | null;

  // Previews & Overlays
  finalPreviewUrl: string | null;
  provisionalPreviewSize: ImageDimensions | null;
  uncroppedAdjustedPreviewUrl: string | null;
  isCropPreviewUpdating: boolean;
  isCropPreviewDecoding: boolean;
  cropPreviewFailed: boolean;
  cropPreviewRetry: number;
  transformedOriginalUrl: string | null;
  interactivePatch: InteractivePatch | null;
  showOriginal: boolean;
  splitCompare: boolean;
  splitComparePosition: number;
  tatMode: 'off' | 'hsl-hue' | 'hsl-saturation' | 'hsl-luminance' | 'curve-luma';

  // Analytics
  histogram: HistogramData | null;
  waveform: WaveformData | null;
  isWaveformVisible: boolean;
  activeWaveformChannel: string;
  waveformHeight: number;

  // Interaction State
  isSliderDragging: boolean;
  zoom: number;
  viewportRevision: number;
  displaySize: ImageDimensions;
  previewSize: ImageDimensions;
  baseRenderSize: BaseRenderSize;
  originalSize: ImageDimensions;

  // Tools State
  isRotationActive: boolean;
  cropGuideMode: CropGuideMode;
  cropGuideRotation: number;
  isStraightenActive: boolean;
  uprightMode: UprightMode;
  uprightGuides: UprightGuide[];
  isGuidedUprightActive: boolean;
  isWbPickerActive: boolean;
  liveRotation: number | null;
  brushSettings: BrushSettings | null;

  // Masks & AI
  activeMaskContainerId: string | null;
  activeMaskId: string | null;
  activeAiPatchContainerId: string | null;
  activeAiSubMaskId: string | null;
  isMaskControlHovered: boolean;
  isGeneratingAiMask: boolean;
  isGeneratingAi: boolean;
  hasRenderedFirstFrame: boolean;
  imageLoadError: string | null;
  imageLoadRevision: number;
  patchesSentToBackend: Set<string>;

  // Clipboard
  copiedSectionAdjustments: any | null;
  copiedMask: MaskContainer | null;
  copiedAdjustments: Adjustments | null;

  // Actions
  setEditor: (updater: Partial<EditorState> | ((state: EditorState) => Partial<EditorState>)) => void;
  beginCropEdit: () => void;
  setCropDraftAdjustments: (update: AdjustmentsUpdate, amendHistory?: boolean) => void;
  finishCropEdit: (commit: boolean) => boolean;
  toggleOriginalPreview: () => void;
  toggleSplitCompare: () => void;
  pushHistory: (newAdjustments: Adjustments) => void;
  undo: () => void;
  redo: () => void;
  resetHistory: (initialState: Adjustments) => void;
  goToHistoryIndex: (index: number) => void;
  loadSnapshots: (path: string) => Promise<void>;
  saveSnapshots: (snapshots: EditorSnapshot[], activeSnapshotId: string | null) => Promise<void>;
  addSnapshot: (name?: string) => void;
  restoreSnapshot: (id: string) => void;
  deleteSnapshot: (id: string) => void;
}

function cropAdjustmentsMatch(previous: Adjustments, next: Adjustments): boolean {
  if (previous === next) return true;
  const keys = Object.keys(next) as (keyof Adjustments)[];
  return (
    keys.length === Object.keys(previous).length &&
    keys.every((key) => previous[key] === next[key] || JSON.stringify(previous[key]) === JSON.stringify(next[key]))
  );
}

function restoreCropHistory(state: EditorState, direction: -1 | 1): Partial<EditorState> {
  const cancelUncommittedGesture =
    direction === -1 &&
    !state.cropHistoryInGesture &&
    (state.isSliderDragging || state.isRotationActive || state.liveRotation !== null);
  const index = cancelUncommittedGesture ? state.cropHistoryIndex : state.cropHistoryIndex + direction;
  const adjustments = state.cropHistory[index];
  if (!adjustments) return state;

  return {
    adjustments,
    cropHistoryIndex: index,
    cropHistoryInGesture: false,
    cropHistoryRestoreRevision: state.cropHistoryRestoreRevision + 1,
    liveRotation: null,
    isRotationActive: false,
    isSliderDragging: false,
    isStraightenActive: false,
    isGuidedUprightActive: false,
    uprightMode: 'off',
    uprightGuides: [],
  };
}

export const useEditorStore = create<EditorState>((set, get) => ({
  selectedImage: null,
  adjustments: BASIC_INITIAL_ADJUSTMENTS,
  previewOverride: null,
  cropEditBase: null,
  cropHistory: [],
  cropHistoryIndex: 0,
  cropHistoryInGesture: false,
  cropHistoryRestoreRevision: 0,
  history: [BASIC_INITIAL_ADJUSTMENTS],
  historyIndex: 0,
  openedAdjustments: null,
  previousImageAdjustments: null,
  isColorSamplerActive: false,
  cursorColorSample: null,
  pinnedColorSamplers: [],
  maskOverlayColor: 'red',
  maskOverlayMode: 'color',
  visualizeSpots: false,
  visualizeSpotsThreshold: 50,
  showDepthMapOverlay: false,
  isLensBlurFocusPickActive: false,
  snapshots: [],
  snapshotPath: null,
  snapshotSaving: false,
  activeSnapshotId: null,

  finalPreviewUrl: null,
  provisionalPreviewSize: null,
  uncroppedAdjustedPreviewUrl: null,
  isCropPreviewUpdating: false,
  isCropPreviewDecoding: false,
  cropPreviewFailed: false,
  cropPreviewRetry: 0,
  showOriginal: false,
  splitCompare: false,
  splitComparePosition: 50,
  tatMode: 'off',
  histogram: null,
  waveform: null,
  isWaveformVisible: true,
  activeWaveformChannel: 'histogram',
  waveformHeight: 220,

  isSliderDragging: false,
  interactivePatch: null,
  activeMaskContainerId: null,
  activeMaskId: null,
  activeAiPatchContainerId: null,
  activeAiSubMaskId: null,

  zoom: 1,
  viewportRevision: 0,
  displaySize: { width: 0, height: 0 },
  previewSize: { width: 0, height: 0 },
  baseRenderSize: { width: 0, height: 0, offsetX: 0, offsetY: 0, containerWidth: 0, containerHeight: 0 },
  originalSize: { width: 0, height: 0 },

  isRotationActive: false,
  cropGuideMode: 'thirds',
  cropGuideRotation: 0,
  transformedOriginalUrl: null,
  isStraightenActive: false,
  uprightMode: 'off',
  uprightGuides: [],
  isGuidedUprightActive: false,
  isWbPickerActive: false,
  liveRotation: null,

  copiedSectionAdjustments: null,
  copiedMask: null,
  brushSettings: { size: 50, feather: 50, tool: ToolType.Brush },
  copiedAdjustments: null,

  isGeneratingAiMask: false,
  isGeneratingAi: false,
  isMaskControlHovered: false,
  hasRenderedFirstFrame: false,
  imageLoadError: null,
  imageLoadRevision: 0,
  patchesSentToBackend: new Set<string>(),

  setEditor: (updater) =>
    set((state) => {
      const update = typeof updater === 'function' ? updater(state) : updater;
      const previewKeys = ['uncroppedAdjustedPreviewUrl', 'transformedOriginalUrl'] as const;

      for (const key of previewKeys) {
        if (Object.prototype.hasOwnProperty.call(update, key) && update[key] !== state[key]) {
          revokeImageObjectUrlLater(state[key]);
        }
      }

      if (state.cropHistoryInGesture && update.isSliderDragging === false) {
        return { ...update, cropHistoryInGesture: false };
      }
      return update;
    }),

  beginCropEdit: () =>
    set((state) => {
      if (!state.selectedImage?.isReady || state.cropEditBase) return state;
      return {
        cropEditBase: state.adjustments,
        cropHistory: [state.adjustments],
        cropHistoryIndex: 0,
        cropHistoryInGesture: false,
      };
    }),

  setCropDraftAdjustments: (update, amendHistory = false) =>
    set((state) => {
      if (!state.cropEditBase) return state;
      const next = typeof update === 'function' ? update(state.adjustments) : { ...state.adjustments, ...update };
      if (cropAdjustmentsMatch(state.adjustments, next)) return state;

      if (amendHistory || state.cropHistoryInGesture) {
        const cropHistory = state.cropHistory.slice();
        cropHistory[state.cropHistoryIndex] = next;
        return { adjustments: next, cropHistory };
      }

      // Each drag contributes one undo step, even if a geometry slider publishes updates throughout it.
      const cropHistory = [...state.cropHistory.slice(0, state.cropHistoryIndex + 1), next].slice(-50);
      return {
        adjustments: next,
        cropHistory,
        cropHistoryIndex: cropHistory.length - 1,
        cropHistoryInGesture: state.isSliderDragging,
      };
    }),

  finishCropEdit: (commit) => {
    let committed = false;
    set((state) => {
      const { cropEditBase, adjustments, history, historyIndex } = state;
      if (!cropEditBase) return state;

      committed = commit && !cropAdjustmentsMatch(cropEditBase, adjustments);
      const nextHistory = committed
        ? [
            ...history.slice(0, historyIndex + 1),
            ...(history[historyIndex] === cropEditBase ? [] : [cropEditBase]),
            adjustments,
          ].slice(-50)
        : history;
      return {
        cropEditBase: null,
        cropHistory: [],
        cropHistoryIndex: 0,
        cropHistoryInGesture: false,
        adjustments: committed ? adjustments : cropEditBase,
        history: nextHistory,
        historyIndex: committed ? nextHistory.length - 1 : historyIndex,
        isSliderDragging: false,
        isRotationActive: false,
        liveRotation: null,
      };
    });
    return committed;
  },

  toggleOriginalPreview: () => set((state) => ({ showOriginal: !state.showOriginal, splitCompare: false })),

  toggleSplitCompare: () => set((state) => ({ showOriginal: false, splitCompare: !state.splitCompare })),

  pushHistory: (newAdj) =>
    set((state) => {
      const newHistory = state.history.slice(0, state.historyIndex + 1);
      newHistory.push(newAdj);
      if (newHistory.length > 50) newHistory.shift();
      return { history: newHistory, historyIndex: newHistory.length - 1 };
    }),

  undo: () =>
    set((state) => {
      if (state.cropEditBase) return restoreCropHistory(state, -1);
      if (state.historyIndex > 0) {
        const newIndex = state.historyIndex - 1;
        return { historyIndex: newIndex, adjustments: state.history[newIndex] };
      }
      return state;
    }),

  redo: () =>
    set((state) => {
      if (state.cropEditBase) return restoreCropHistory(state, 1);
      if (state.historyIndex < state.history.length - 1) {
        const newIndex = state.historyIndex + 1;
        return { historyIndex: newIndex, adjustments: state.history[newIndex] };
      }
      return state;
    }),

  resetHistory: (initialState) =>
    set({
      cropEditBase: null,
      cropHistory: [],
      cropHistoryIndex: 0,
      cropHistoryInGesture: false,
      history: [initialState],
      historyIndex: 0,
      adjustments: initialState,
      openedAdjustments: structuredClone(initialState),
      activeSnapshotId: null,
      splitCompare: false,
      tatMode: 'off',
      cursorColorSample: null,
      pinnedColorSamplers: [],
    }),

  goToHistoryIndex: (index) =>
    set((state) => {
      if (index >= 0 && index < state.history.length) {
        return { historyIndex: index, adjustments: state.history[index], activeSnapshotId: null };
      }
      return state;
    }),

  loadSnapshots: async (path) => {
    const revision = get().imageLoadRevision;
    const isCurrent = () => get().selectedImage?.path === path && get().imageLoadRevision === revision;
    set({ snapshots: [], snapshotPath: null, activeSnapshotId: null });
    try {
      if (snapshotWrite) await snapshotWrite.catch(() => {});
      if (!isCurrent()) return;
      const metadata = await invoke<{ editorSnapshots?: EditorSnapshot[] }>(Invokes.LoadMetadata, { path });
      if (!isCurrent()) return;
      const snapshots = (Array.isArray(metadata.editorSnapshots) ? metadata.editorSnapshots : [])
        .filter((entry) => typeof entry?.id === 'string' && typeof entry.name === 'string' && entry.adjustments)
        .map((entry) => ({ ...entry, adjustments: normalizeLoadedAdjustments(entry.adjustments) }));
      set({ snapshots, snapshotPath: path });
    } catch (error) {
      if (isCurrent()) message.error(i18n.t('editor.adjustments.snapshots.loadFailed', { error: String(error) }));
    }
  },

  saveSnapshots: async (snapshots, activeSnapshotId) => {
    const { selectedImage, snapshotPath } = get();
    if (!selectedImage?.isReady || selectedImage.path !== snapshotPath || snapshotWrite) return;
    const path = selectedImage.path;
    set({ snapshotSaving: true });
    const write = invoke<void>(Invokes.SaveEditorSnapshots, { path, snapshots });
    snapshotWrite = write;
    try {
      await write;
      if (get().snapshotPath === path && get().selectedImage?.path === path) {
        set({ snapshots, activeSnapshotId });
      }
    } catch (error) {
      message.error(i18n.t('editor.adjustments.snapshots.saveFailed', { error: String(error) }));
    } finally {
      snapshotWrite = null;
      set({ snapshotSaving: false });
    }
  },

  addSnapshot: (name) => {
    const { snapshots, adjustments, cropEditBase, saveSnapshots } = get();
    const cloned = structuredClone(cropEditBase ?? adjustments);
    delete cloned.showSharpnessMask;
    const id =
      typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
        ? crypto.randomUUID()
        : `snap-${Date.now()}-${snapshots.length}`;
    let nextIndex = snapshots.length + 1;
    while (snapshots.some((entry) => entry.name === `#${nextIndex}`)) nextIndex++;
    const entry = { id, name: name?.trim() || `#${nextIndex}`, timestamp: Date.now(), adjustments: cloned };
    void saveSnapshots([...snapshots, entry], id);
  },

  restoreSnapshot: (id) =>
    set((state) => {
      const target = state.snapshots.find((snap) => snap.id === id);
      if (!target || state.snapshotPath !== state.selectedImage?.path || state.cropEditBase) return state;
      const restored = structuredClone(target.adjustments);
      const newHistory = state.history.slice(0, state.historyIndex + 1);
      newHistory.push(restored);
      if (newHistory.length > 50) newHistory.shift();
      return {
        adjustments: restored,
        history: newHistory,
        historyIndex: newHistory.length - 1,
        activeSnapshotId: id,
      };
    }),

  deleteSnapshot: (id) => {
    const { snapshots, activeSnapshotId, saveSnapshots } = get();
    void saveSnapshots(
      snapshots.filter((snapshot) => snapshot.id !== id),
      activeSnapshotId === id ? null : activeSnapshotId,
    );
  },
}));
