import { create } from 'zustand';
import type { ButtonVariant } from '../components/ui/Button';
import { ImageFile, Panel, UiVisibility, CullingSuggestions, PanelRegion } from '../components/ui/AppProperties';
import { useEditorStore } from './useEditorStore';

export type SwitcherPlacement = 'bottom' | 'right' | 'left' | 'top';

export function isCanvasToolPanel(panel: Panel | null): boolean {
  return panel === Panel.Crop || panel === Panel.Masks || panel === Panel.Ai;
}

export interface CollapsibleSectionsState {
  basic: boolean;
  calibration: boolean;
  color: boolean;
  colorGrading: boolean;
  colorMixer: boolean;
  curves: boolean;
  details: boolean;
  effects: boolean;
  geometry: boolean;
  lensBlur: boolean;
  optics: boolean;
}

export interface ConfirmModalState {
  confirmText?: string;
  confirmVariant?: ButtonVariant;
  isOpen: boolean;
  message?: string;
  onConfirm?(): void;
  title?: string;
}

export interface CollageModalState {
  isOpen: boolean;
  sourceImages: Array<Pick<ImageFile, 'path'>>;
}

export interface PanoramaModalState {
  error: string | null;
  finalImageBase64: string | null;
  isOpen: boolean;
  isProcessing: boolean;
  progressMessage: string | null;
  stitchingSourcePaths: Array<string>;
}

export type ImageStackBlendMode = 'focus' | 'panorama';
export type ImageStackAlignmentMode = 'auto' | 'perspective' | 'cylindrical' | 'spherical' | 'position';
export interface ImageStackResultSize {
  height: number;
  width: number;
  fullCanvasHeight?: number;
  fullCanvasWidth?: number;
  renderScale?: number;
}

/** One region of a focus-scan result that stays soft, in result pixels. */
export interface ImageStackSoftRegion {
  x: number;
  y: number;
  width: number;
  height: number;
  /** `sources_soft`: every photo is soft there; `sharper_source_unused`: a sharper photo could not be aligned. */
  kind: 'sources_soft' | 'sharper_source_unused';
}

/** The soft regions a focus scan reported, and the overview they are circled on. */
export interface ImageStackSoftRegions {
  count: number;
  sourcesSoft: number;
  overviewPath: string | null;
  /** The size of the result the region boxes are measured in. */
  outputSize?: { width: number; height: number } | null;
  regions: ImageStackSoftRegion[];
}

export interface ImageStackModalState {
  detailImageBase64: string | null;
  diagnosticDetailImageBase64?: string | null;
  diagnosticPreviewBase64?: string | null;
  error: string | null;
  finalImageBase64: string | null;
  softRegions?: ImageStackSoftRegions | null;
  /** Photos a scan went on without because they aligned with none of the others. */
  skippedSources?: string[] | null;
  /** Path to the latest Stack_Report JSON emitted by the backend, if present. */
  stackReportPath?: string | null;
  /** The capture positions did not all relate; the photos were composed on their own positions. */
  stationsUnrelated?: boolean;
  isOpen: boolean;
  isProcessing: boolean;
  progressMessage: string | null;
  requestId: string | null;
  resultId: string | null;
  lastSavedPath: string | null;
  resultSize: ImageStackResultSize | null;
  sourcePaths: string[];
  blendMode: ImageStackBlendMode;
  alignmentMode: ImageStackAlignmentMode;
}

export interface HdrModalState {
  error: string | null;
  finalImageBase64: string | null;
  isOpen: boolean;
  isProcessing: boolean;
  progressMessage: string | null;
  stitchingSourcePaths: Array<string>;
}

export interface DenoiseModalState {
  isOpen: boolean;
  isProcessing: boolean;
  previewBase64: string | null;
  originalBase64?: string | null;
  error: string | null;
  targetPaths: string[];
  progressMessage: string | null;
  isRaw: boolean;
}

export interface BatchGeometryModalState {
  isOpen: boolean;
}

export interface NegativeConversionModalState {
  isOpen: boolean;
  targetPaths: Array<string>;
}

export interface CullingModalState {
  isOpen: boolean;
  suggestions: CullingSuggestions | null;
  progress: { current: number; total: number; stage: string } | null;
  error: string | null;
  pathsToCull: Array<string>;
}

interface UIState {
  activeView: string;
  isFullScreen: boolean;
  isWindowFullScreen: boolean;
  isInstantTransition: boolean;
  isLayoutReady: boolean;
  uiVisibility: UiVisibility;
  libraryContextPanel: Panel | null;
  isLibraryQuickPreviewOpen: boolean;
  isEditorExportDialogOpen: boolean;
  cropResultPreviewPath: string | null;
  isCropSyncing: boolean;
  isSettingsOpen: boolean;

  leftPanelWidth: number;
  rightPanelWidth: number;
  bottomPanelHeight: number;
  leftTopHeight: number;
  rightTopHeight: number;
  compactEditorPanelHeightOverride: number | null;

  panelLayout: Record<PanelRegion, Panel[]>;
  activePanels: Record<PanelRegion, Panel | null>;
  activeLayoutDragItem: Panel | null;
  setLayoutDragItem: (panel: Panel | null) => void;
  movePanel: (panel: Panel, toRegion: PanelRegion) => void;
  movePanelToIndex: (panel: Panel, toRegion: PanelRegion, index: number) => void;
  setActivePanel: (region: PanelRegion, panel: Panel | null) => void;

  panelSwitcherPlacement: Record<PanelRegion, SwitcherPlacement>;
  setPanelSwitcherPlacement: (region: PanelRegion, placement: SwitcherPlacement) => void;

  activeRightPanel: Panel | null;
  renderedRightPanel: Panel | null;
  slideDirection: number;
  collapsibleSectionsState: CollapsibleSectionsState;

  isCreateFolderModalOpen: boolean;
  isRenameFolderModalOpen: boolean;
  isRenameFileModalOpen: boolean;
  renameTargetPaths: Array<string>;
  isImportModalOpen: boolean;
  isCopyPasteSettingsModalOpen: boolean;
  importTargetFolder: string | null;
  importSourcePaths: Array<string>;
  folderActionTarget: string | null;

  isCreateAlbumModalOpen: boolean;
  isCreateAlbumGroupModalOpen: boolean;
  isRenameAlbumModalOpen: boolean;
  albumActionTarget: string | null;

  confirmModalState: ConfirmModalState;
  panoramaModalState: PanoramaModalState;
  imageStackModalState: ImageStackModalState;
  hdrModalState: HdrModalState;
  negativeModalState: NegativeConversionModalState;
  denoiseModalState: DenoiseModalState;
  batchGeometryModalState: BatchGeometryModalState;
  cullingModalState: CullingModalState;
  collageModalState: CollageModalState;

  setUI: (updater: Partial<UIState> | ((state: UIState) => Partial<UIState>)) => void;
  setRightPanel: (panel: Panel | null) => void;
  customEscapeHandler: (() => void) | null;
  setCustomEscapeHandler: (handler: (() => void) | null) => void;
  searchFocusRequest: number;
  requestSearchFocus: () => void;
}

export const useUIStore = create<UIState>((set, get) => ({
  activeView: 'library',
  isFullScreen: false,
  isWindowFullScreen: false,
  isInstantTransition: false,
  isLayoutReady: false,
  uiVisibility: { folderTree: true, filmstrip: true },
  libraryContextPanel: null,
  isLibraryQuickPreviewOpen: false,
  isEditorExportDialogOpen: false,
  isSettingsOpen: false,

  leftPanelWidth: 320,
  rightPanelWidth: 368,
  bottomPanelHeight: 120,
  leftTopHeight: 450,
  rightTopHeight: 450,
  compactEditorPanelHeightOverride: null,

  panelLayout: {
    leftTop: [Panel.Metadata, Panel.FolderTree, Panel.Export],
    leftBottom: [],
    rightTop: [Panel.Adjustments, Panel.Crop, Panel.Masks, Panel.Ai, Panel.Presets],
    rightBottom: [],
  },
  activePanels: {
    leftTop: Panel.FolderTree,
    leftBottom: null,
    rightTop: Panel.Adjustments,
    rightBottom: null,
  },
  activeLayoutDragItem: null,

  panelSwitcherPlacement: {
    leftTop: 'bottom',
    leftBottom: 'bottom',
    rightTop: 'right',
    rightBottom: 'right',
  },
  setPanelSwitcherPlacement: (region, placement) =>
    set((state) => ({
      panelSwitcherPlacement: { ...state.panelSwitcherPlacement, [region]: placement },
    })),

  activeRightPanel: Panel.Adjustments,
  renderedRightPanel: Panel.Adjustments,
  cropResultPreviewPath: null,
  isCropSyncing: false,
  slideDirection: 1,
  collapsibleSectionsState: {
    basic: true,
    calibration: false,
    color: true,
    colorGrading: false,
    colorMixer: false,
    curves: false,
    details: false,
    effects: false,
    geometry: false,
    lensBlur: false,
    optics: false,
  },

  isCreateFolderModalOpen: false,
  isRenameFolderModalOpen: false,
  isRenameFileModalOpen: false,
  renameTargetPaths: [],
  isImportModalOpen: false,
  isCopyPasteSettingsModalOpen: false,
  importTargetFolder: null,
  importSourcePaths: [],
  folderActionTarget: null,
  isCreateAlbumModalOpen: false,
  isCreateAlbumGroupModalOpen: false,
  isRenameAlbumModalOpen: false,
  albumActionTarget: null,

  confirmModalState: { isOpen: false },
  panoramaModalState: {
    error: null,
    finalImageBase64: null,
    isOpen: false,
    isProcessing: false,
    progressMessage: '',
    stitchingSourcePaths: [],
  },
  imageStackModalState: {
    detailImageBase64: null,
    diagnosticDetailImageBase64: null,
    diagnosticPreviewBase64: null,
    error: null,
    finalImageBase64: null,
    isOpen: false,
    isProcessing: false,
    progressMessage: null,
    requestId: null,
    resultId: null,
    lastSavedPath: null,
    resultSize: null,
    softRegions: null,
    skippedSources: null,
    stackReportPath: null,
    stationsUnrelated: false,
    sourcePaths: [],
    blendMode: 'focus',
    alignmentMode: 'auto',
  },
  hdrModalState: {
    error: null,
    finalImageBase64: null,
    isOpen: false,
    isProcessing: false,
    progressMessage: '',
    stitchingSourcePaths: [],
  },
  negativeModalState: { isOpen: false, targetPaths: [] },
  denoiseModalState: {
    isOpen: false,
    isProcessing: false,
    previewBase64: null,
    error: null,
    targetPaths: [],
    progressMessage: null,
    isRaw: false,
  },
  batchGeometryModalState: { isOpen: false },
  cullingModalState: { isOpen: false, suggestions: null, progress: null, error: null, pathsToCull: [] },
  collageModalState: { isOpen: false, sourceImages: [] },

  setUI: (updater) => set((state) => (typeof updater === 'function' ? updater(state) : updater)),

  setLayoutDragItem: (panel) => set({ activeLayoutDragItem: panel }),

  movePanel: (panel, toRegion) =>
    set((state) => {
      const layout = {
        leftTop: [...state.panelLayout.leftTop],
        leftBottom: [...state.panelLayout.leftBottom],
        rightTop: [...state.panelLayout.rightTop],
        rightBottom: [...state.panelLayout.rightBottom],
      };
      const active = { ...state.activePanels };

      const fromRegion =
        (Object.keys(layout) as PanelRegion[]).find((region) => layout[region].includes(panel)) ?? null;
      if (fromRegion) layout[fromRegion] = layout[fromRegion].filter((candidate) => candidate !== panel);

      if (!layout[toRegion].includes(panel)) layout[toRegion].push(panel);

      if (fromRegion && active[fromRegion] === panel) {
        active[fromRegion] = layout[fromRegion].length > 0 ? layout[fromRegion][0] : null;
      }

      active[toRegion] = panel;

      return {
        panelLayout: layout,
        activePanels: active,
        activeLayoutDragItem: null,
        activeRightPanel: panel,
        renderedRightPanel: panel,
      };
    }),

  movePanelToIndex: (panel, toRegion, index) =>
    set((state) => {
      const layout = {
        leftTop: [...state.panelLayout.leftTop],
        leftBottom: [...state.panelLayout.leftBottom],
        rightTop: [...state.panelLayout.rightTop],
        rightBottom: [...state.panelLayout.rightBottom],
      };
      const active = { ...state.activePanels };

      const fromRegion =
        (Object.keys(layout) as PanelRegion[]).find((region) => layout[region].includes(panel)) ?? null;
      if (fromRegion) layout[fromRegion] = layout[fromRegion].filter((candidate) => candidate !== panel);

      const clampedIndex = Math.max(0, Math.min(index, layout[toRegion].length));
      layout[toRegion].splice(clampedIndex, 0, panel);

      if (fromRegion && active[fromRegion] === panel) {
        active[fromRegion] = layout[fromRegion].length > 0 ? layout[fromRegion][0] : null;
      }
      active[toRegion] = panel;

      return {
        panelLayout: layout,
        activePanels: active,
        activeLayoutDragItem: null,
        activeRightPanel: panel,
        renderedRightPanel: panel,
      };
    }),

  setActivePanel: (region, panel) =>
    set((state) => {
      if (!panel) return state;
      const updates: Partial<UIState> = {
        activePanels: { ...state.activePanels, [region]: panel },
        activeRightPanel: panel,
        renderedRightPanel: panel,
      };
      return updates;
    }),

  setRightPanel: (panelId) => {
    const state = get();
    if (!panelId) return;

    const targetRegion = (Object.keys(state.panelLayout) as PanelRegion[]).find((region) =>
      state.panelLayout[region].includes(panelId),
    );

    if (state.activeView === 'editor') {
      const editor = useEditorStore.getState();
      if (panelId === Panel.Export) {
        if (editor.selectedImage?.isReady && editor.selectedImage.isNativeReady !== false) {
          if (state.activeRightPanel === Panel.Crop) state.setRightPanel(Panel.Adjustments);
          set({ isEditorExportDialogOpen: true });
        }
        return;
      }
      if (panelId === Panel.FolderTree) return;

      if (state.activeRightPanel !== panelId) {
        if (state.activeRightPanel === Panel.Crop) editor.finishCropEdit(true);
        if (panelId === Panel.Crop) editor.beginCropEdit();

        editor.setEditor({
          activeMaskContainerId: null,
          activeMaskId: null,
          activeAiPatchContainerId: null,
          activeAiSubMaskId: null,
          isMaskControlHovered: false,
          isWbPickerActive: false,
          isStraightenActive: false,
          liveRotation: null,
          isGuidedUprightActive: false,
          uprightGuides: [],
          uprightMode: 'off',
          isColorSamplerActive: false,
          isLensBlurFocusPickActive: false,
          showDepthMapOverlay: false,
          tatMode: 'off',
          ...(isCanvasToolPanel(panelId) && { showOriginal: false, splitCompare: false }),
        });
      }

      set({
        activeRightPanel: panelId,
        renderedRightPanel: panelId,
        ...(panelId !== state.activeRightPanel && { cropResultPreviewPath: null }),
        activePanels: targetRegion ? { ...state.activePanels, [targetRegion]: panelId } : state.activePanels,
        rightPanelWidth: state.rightPanelWidth < 200 ? 368 : state.rightPanelWidth,
      });
      return;
    }

    if (targetRegion) state.setActivePanel(targetRegion, panelId);
  },

  customEscapeHandler: null,
  setCustomEscapeHandler: (handler) => set({ customEscapeHandler: handler }),
  searchFocusRequest: 0,
  requestSearchFocus: () => set((state) => ({ searchFocusRequest: state.searchFocusRequest + 1 })),
}));
