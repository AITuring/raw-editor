import { create } from 'zustand';
import { Adjustments, MaskContainer } from '../utils/adjustments';
import { SelectedImage, WaveformData, BrushSettings } from '../components/ui/AppProperties';
import { ChannelConfig } from '../components/adjustments/Curves';
import { ImageDimensions } from '../hooks/useImageRenderSize';
import { ToolType } from '../components/panel/right/Masks';
import type { CropGuideMode, UprightGuide, UprightMode } from '../types/crop';
import { LEGACY_DEFAULT_IMAGE_STATE, legacyStateToAdjustments } from '../basic/legacyAdjustmentAdapter';
import { revokeImageObjectUrlLater } from '../utils/imageObjectUrl';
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

interface EditorState {
  // Core Image & Adjustments
  selectedImage: SelectedImage | null;
  adjustments: Adjustments;
  previewOverride: Adjustments | null;
  cropEditBase: Adjustments | null;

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
  snapshots: Array<{
    id: string;
    name: string;
    timestamp: number;
    adjustments: Adjustments;
  }>;
  activeSnapshotId: string | null;

  // Previews & Overlays
  finalPreviewUrl: string | null;
  uncroppedAdjustedPreviewUrl: string | null;
  isCropPreviewUpdating: boolean;
  transformedOriginalUrl: string | null;
  interactivePatch: InteractivePatch | null;
  showOriginal: boolean;
  splitCompare: boolean;
  splitComparePosition: number;
  tatMode: 'off' | 'hsl-hue' | 'hsl-saturation' | 'hsl-luminance' | 'curve-luma';

  // Analytics
  histogram: ChannelConfig | null;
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
  finishCropEdit: (commit: boolean) => boolean;
  toggleOriginalPreview: () => void;
  toggleSplitCompare: () => void;
  pushHistory: (newAdjustments: Adjustments) => void;
  undo: () => void;
  redo: () => void;
  resetHistory: (initialState: Adjustments) => void;
  goToHistoryIndex: (index: number) => void;
  addSnapshot: (name?: string) => void;
  restoreSnapshot: (id: string) => void;
  deleteSnapshot: (id: string) => void;
}

export const useEditorStore = create<EditorState>((set) => ({
  selectedImage: null,
  adjustments: BASIC_INITIAL_ADJUSTMENTS,
  previewOverride: null,
  cropEditBase: null,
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
  activeSnapshotId: null,

  finalPreviewUrl: null,
  uncroppedAdjustedPreviewUrl: null,
  isCropPreviewUpdating: false,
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

      return update;
    }),

  beginCropEdit: () =>
    set((state) => (state.selectedImage?.isReady && !state.cropEditBase ? { cropEditBase: state.adjustments } : state)),

  finishCropEdit: (commit) => {
    let committed = false;
    set((state) => {
      const { cropEditBase, adjustments, history, historyIndex } = state;
      if (!cropEditBase) return state;

      const changed = adjustments !== cropEditBase && JSON.stringify(adjustments) !== JSON.stringify(cropEditBase);
      committed = commit && changed;
      const nextHistory = committed
        ? [
            ...history.slice(0, historyIndex + 1),
            ...(history[historyIndex] === cropEditBase ? [] : [cropEditBase]),
            adjustments,
          ].slice(-50)
        : history;
      return {
        cropEditBase: null,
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
      if (state.cropEditBase) {
        return { adjustments: state.cropEditBase, liveRotation: null, isRotationActive: false, isSliderDragging: false };
      }
      if (state.historyIndex > 0) {
        const newIndex = state.historyIndex - 1;
        return { historyIndex: newIndex, adjustments: state.history[newIndex] };
      }
      return state;
    }),

  redo: () =>
    set((state) => {
      if (state.cropEditBase) return state;
      if (state.historyIndex < state.history.length - 1) {
        const newIndex = state.historyIndex + 1;
        return { historyIndex: newIndex, adjustments: state.history[newIndex] };
      }
      return state;
    }),

  resetHistory: (initialState) =>
    set((state) => ({
      cropEditBase: null,
      history: [initialState],
      historyIndex: 0,
      adjustments: initialState,
      openedAdjustments: structuredClone(initialState),
      previousImageAdjustments: state.selectedImage ? structuredClone(state.adjustments) : state.previousImageAdjustments,
      snapshots: [],
      activeSnapshotId: null,
      splitCompare: false,
      tatMode: 'off',
      cursorColorSample: null,
      pinnedColorSamplers: [],
    })),

  goToHistoryIndex: (index) =>
    set((state) => {
      if (index >= 0 && index < state.history.length) {
        return { historyIndex: index, adjustments: state.history[index], activeSnapshotId: null };
      }
      return state;
    }),

  addSnapshot: (name) =>
    set((state) => {
      const nextIndex = state.snapshots.length + 1;
      const snapshotId =
        typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
          ? crypto.randomUUID()
          : `snap-${Date.now()}-${nextIndex}`;
      const cloned = structuredClone(state.adjustments);
      delete cloned.showSharpnessMask;
      const entry = {
        id: snapshotId,
        name: name?.trim() || `#${nextIndex}`,
        timestamp: Date.now(),
        adjustments: cloned,
      };
      return {
        snapshots: [...state.snapshots, entry],
        activeSnapshotId: snapshotId,
      };
    }),

  restoreSnapshot: (id) =>
    set((state) => {
      const target = state.snapshots.find((snap) => snap.id === id);
      if (!target) return state;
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

  deleteSnapshot: (id) =>
    set((state) => ({
      snapshots: state.snapshots.filter((snap) => snap.id !== id),
      activeSnapshotId: state.activeSnapshotId === id ? null : state.activeSnapshotId,
    })),
}));
