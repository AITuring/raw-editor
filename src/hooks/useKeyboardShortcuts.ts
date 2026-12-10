import { useCallback, useEffect, useRef } from 'react';
import { message } from '../components/ui/messageApi';
import { ImageFile, Panel, ExifOverlay } from '../components/ui/AppProperties';
import { KEYBIND_DEFINITIONS, normalizeCombo, shouldIgnoreShortcutEvent } from '../utils/keyboardUtils';
import { toggleClippingWarning } from '../utils/adjustments/clippingWarnings';
import { getAdjacentEditorPhoto } from '../utils/editorPhotoNavigation';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { useSettingsStore } from '../store/useSettingsStore';
import { isCanvasToolPanel, useUIStore } from '../store/useUIStore';
import { useProcessStore } from '../store/useProcessStore';
import { useEditorActions } from './useEditorActions';
import { useLibraryActions } from './useLibraryActions';

interface KeyboardShortcutsProps {
  sortedImageList: Array<ImageFile>;
  handleBackToLibrary(): void;
  handleDeleteSelected(): void;
  handleImageSelect(path: string, openInEditor?: boolean): void;
  handlePasteFiles(str: string): void;
  handleToggleFullScreen(): void;
  handleZoomChange(zoomValue: number, fitToWindow?: boolean): void;
}

export const useKeyboardShortcuts = ({
  sortedImageList,
  handleBackToLibrary,
  handleDeleteSelected,
  handleImageSelect,
  handlePasteFiles,
  handleToggleFullScreen,
  handleZoomChange,
}: KeyboardShortcutsProps) => {
  const { handleRotate, handleCopyAdjustments, handlePasteAdjustments, setAdjustments } = useEditorActions();
  const { handleRate, handleSetColorLabel } = useLibraryActions();

  const sortedListRef = useRef(sortedImageList);
  useEffect(() => {
    sortedListRef.current = sortedImageList;
  }, [sortedImageList]);

  const handleCopyImagePaths = useCallback(async (paths: Array<string>) => {
    const physicalPaths = [...new Set(paths.map((path) => path.split('?vc=')[0]))];
    if (physicalPaths.length === 0) {
      return;
    }
    try {
      await navigator.clipboard.writeText(physicalPaths.join('\n'));
    } catch (err) {
      console.error('Failed to copy image path to clipboard', err);
      message.error(`Failed to copy path: ${err}`);
    }
  }, []);

  useEffect(() => {
    const getStoreState = () => ({
      editor: useEditorStore.getState(),
      library: useLibraryStore.getState(),
      ui: useUIStore.getState(),
      settings: useSettingsStore.getState(),
      process: useProcessStore.getState(),
    });

    const canCompare = ({ editor, library, ui }: ReturnType<typeof getStoreState>) =>
      ui.activeView === 'editor' &&
      !!editor.selectedImage?.isReady &&
      !library.isViewLoading &&
      !isCanvasToolPanel(ui.activeRightPanel);

    const canEnterCrop = ({ editor, ui }: ReturnType<typeof getStoreState>) =>
      ui.activeView === 'editor' && !!editor.selectedImage?.isReady;

    const comboMap = new Map<string, string>();
    const keybinds = useSettingsStore.getState().appSettings?.keybinds;

    for (const def of KEYBIND_DEFINITIONS) {
      const userCombo = keybinds?.[def.action];
      const effective = userCombo && userCombo.length > 0 ? userCombo : def.defaultCombo;
      if (effective) {
        comboMap.set(effective.join('+'), def.action);
      }
    }

    const getImagePathsForCopy = (s: any): Array<string> => {
      if (s.editor.selectedImage) {
        return [s.editor.selectedImage.path];
      }
      const { libraryActivePath, multiSelectedPaths } = s.library;
      if (multiSelectedPaths.length > 0) {
        const listOrder = new Map(sortedListRef.current.map((image: ImageFile, index: number) => [image.path, index]));
        return [...multiSelectedPaths].sort(
          (a: string, b: string) =>
            (listOrder.get(a) ?? Number.MAX_SAFE_INTEGER) - (listOrder.get(b) ?? Number.MAX_SAFE_INTEGER),
        );
      }
      return libraryActivePath ? [libraryActivePath] : [];
    };

    const navigateEditorPhoto = (
      direction: -1 | 1,
      event: KeyboardEvent,
      { editor, library }: ReturnType<typeof getStoreState>,
    ) => {
      const currentPath = editor.selectedImage?.path;
      if (!currentPath) return;
      const path = getAdjacentEditorPhoto(sortedListRef.current, currentPath, library.multiSelectedPaths, direction);
      if (!path) return;
      event.preventDefault();
      handleImageSelect(path, true);
    };

    const editorPhotoShortcut = (direction: -1 | 1) => ({
      shouldFire: ({ editor, ui }: ReturnType<typeof getStoreState>) =>
        ui.activeView === 'editor' && !!editor.selectedImage && ui.activeRightPanel !== Panel.Crop,
      execute: (event: KeyboardEvent, state: ReturnType<typeof getStoreState>) =>
        navigateEditorPhoto(direction, event, state),
    });

    const actions: Record<string, any> = {
      open_image: {
        shouldFire: (s: any) => s.ui.activeView === 'library' && s.library.libraryActivePath !== null,
        execute: (e: any, s: any) => {
          e.preventDefault();
          handleImageSelect(s.library.libraryActivePath!, true);
        },
      },
      copy_adjustments: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleCopyAdjustments();
        },
      },
      paste_adjustments: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handlePasteAdjustments();
        },
      },
      copy_image_path: {
        shouldFire: (s: any) => getImagePathsForCopy(s).length > 0,
        execute: (e: any, s: any) => {
          e.preventDefault();
          handleCopyImagePaths(getImagePathsForCopy(s));
        },
      },
      copy_files: {
        shouldFire: (s: any) => s.library.multiSelectedPaths.length > 0,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.process.setProcess({ copiedFilePaths: s.library.multiSelectedPaths });
        },
      },
      paste_files: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handlePasteFiles('copy');
        },
      },
      select_all: {
        shouldFire: () => sortedListRef.current.length > 0,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.library.setLibrary({ multiSelectedPaths: sortedListRef.current.map((f: ImageFile) => f.path) });
          if (s.ui.activeView === 'library') {
            const lastPath = sortedListRef.current[sortedListRef.current.length - 1].path;
            s.library.setLibrary({ libraryActivePath: lastPath, selectionAnchorPath: lastPath });
          }
        },
      },
      delete_selected: {
        shouldFire: (s: any) => s.ui.activeView === 'library',
        execute: (e: any) => {
          e.preventDefault();
          handleDeleteSelected();
        },
      },
      preview_prev: editorPhotoShortcut(-1),
      preview_next: editorPhotoShortcut(1),
      zoom_in_step: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const currentPercent =
            s.editor.originalSize?.width > 0 && s.editor.displaySize?.width > 0
              ? (s.editor.displaySize.width * dpr) / s.editor.originalSize.width
              : 1.0;
          handleZoomChange(Math.min(currentPercent + 0.1, 2.0));
        },
      },
      zoom_out_step: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const currentPercent =
            s.editor.originalSize?.width > 0 && s.editor.displaySize?.width > 0
              ? (s.editor.displaySize.width * dpr) / s.editor.originalSize.width
              : 1.0;
          handleZoomChange(Math.max(currentPercent - 0.1, 0.1));
        },
      },
      cycle_zoom: {
        shouldFire: (s: any) =>
          (s.ui.activeView === 'editor' && !!s.editor.selectedImage) ||
          (s.ui.activeView === 'library' && !!s.library.libraryActivePath),
        execute: (e: any, s: any) => {
          e.preventDefault();
          if (s.ui.activeView === 'library') {
            s.ui.setUI({
              isLibraryQuickPreviewOpen: !s.ui.isLibraryQuickPreviewOpen,
              libraryContextPanel: null,
            });
            return;
          }
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const { originalSize, displaySize, baseRenderSize } = s.editor;
          const currentPercent =
            originalSize?.width > 0 && displaySize?.width > 0
              ? Math.round(((displaySize.width * dpr) / originalSize.width) * 100)
              : 100;
          let fitPercent = 100;

          if (originalSize?.width > 0 && baseRenderSize?.width > 0) {
            const originalAspect = originalSize.width / originalSize.height;
            const baseAspect = baseRenderSize.width / baseRenderSize.height;
            fitPercent =
              originalAspect > baseAspect
                ? Math.round(((baseRenderSize.width * dpr) / originalSize.width) * 100)
                : Math.round(((baseRenderSize.height * dpr) / originalSize.height) * 100);
          }

          const doubleFitPercent = fitPercent * 2;
          if (Math.abs(currentPercent - fitPercent) < 5) {
            handleZoomChange(doubleFitPercent < 100 ? doubleFitPercent / 100 : 1.0);
          } else if (Math.abs(currentPercent - doubleFitPercent) < 5 && doubleFitPercent < 100) {
            handleZoomChange(1.0);
          } else {
            handleZoomChange(0, true);
          }
        },
      },
      zoom_in: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const currentPercent =
            s.editor.originalSize?.width > 0 && s.editor.displaySize?.width > 0
              ? (s.editor.displaySize.width * dpr) / s.editor.originalSize.width
              : 1.0;
          handleZoomChange(Math.min(currentPercent * 1.2, 2.0));
        },
      },
      zoom_out: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const currentPercent =
            s.editor.originalSize?.width > 0 && s.editor.displaySize?.width > 0
              ? (s.editor.displaySize.width * dpr) / s.editor.originalSize.width
              : 1.0;
          handleZoomChange(Math.max(currentPercent / 1.2, 0.1));
        },
      },
      zoom_fit: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any) => {
          e.preventDefault();
          handleZoomChange(0, true);
        },
      },
      zoom_100: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any) => {
          e.preventDefault();
          handleZoomChange(1.0);
        },
      },
      rotate_left: {
        shouldFire: (s: any) => !!s.editor.selectedImage || !!s.library.libraryActivePath,
        execute: (e: any) => {
          e.preventDefault();
          handleRotate(-90);
        },
      },
      rotate_right: {
        shouldFire: (s: any) => !!s.editor.selectedImage || !!s.library.libraryActivePath,
        execute: (e: any) => {
          e.preventDefault();
          handleRotate(90);
        },
      },
      undo: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage && s.editor.historyIndex > 0,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.undo();
        },
      },
      redo: {
        shouldFire: (s: any) =>
          s.ui.activeView === 'editor' &&
          !!s.editor.selectedImage &&
          s.editor.historyIndex < s.editor.history.length - 1,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.redo();
        },
      },
      toggle_fullscreen: {
        shouldFire: (s: any) => !!s.editor.selectedImage,
        execute: (e: any) => {
          e.preventDefault();
          handleToggleFullScreen();
        },
      },
      toggle_clipping: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.setEditor({
            adjustments: toggleClippingWarning(s.editor.adjustments),
          });
        },
      },
      toggle_split_compare: {
        shouldFire: canCompare,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.toggleSplitCompare();
        },
      },
      toggle_original_backslash: {
        shouldFire: canCompare,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.toggleOriginalPreview();
        },
      },
      zoom_cycle_100: {
        shouldFire: (s: any) => s.ui.activeView === 'editor' && !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const { originalSize, displaySize, baseRenderSize } = s.editor;
          const currentRatio =
            originalSize?.width > 0 && displaySize?.width > 0 ? (displaySize.width * dpr) / originalSize.width : 1.0;
          let fitRatio = 1.0;
          if (originalSize?.width > 0 && baseRenderSize?.width > 0) {
            const originalAspect = originalSize.width / originalSize.height;
            const baseAspect = baseRenderSize.width / baseRenderSize.height;
            fitRatio =
              originalAspect > baseAspect
                ? (baseRenderSize.width * dpr) / originalSize.width
                : (baseRenderSize.height * dpr) / originalSize.height;
          }
          if (Math.abs(currentRatio - fitRatio) < 0.06 || currentRatio < 0.94) {
            handleZoomChange(1.0);
          } else if (Math.abs(currentRatio - 1.0) < 0.08) {
            handleZoomChange(2.0);
          } else {
            handleZoomChange(0, true);
          }
        },
      },
      show_original: {
        shouldFire: canCompare,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.toggleOriginalPreview();
        },
      },
      toggle_adjustments: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.setRightPanel(Panel.Adjustments);
        },
      },
      toggle_crop_panel: {
        shouldFire: (s: ReturnType<typeof getStoreState>) =>
          canEnterCrop(s) || (s.ui.activeView === 'editor' && s.ui.activeRightPanel === Panel.Crop),
        execute: (e: KeyboardEvent, s: ReturnType<typeof getStoreState>) => {
          e.preventDefault();
          if (e.repeat) return;
          s.ui.setRightPanel(s.ui.activeRightPanel === Panel.Crop ? Panel.Adjustments : Panel.Crop);
        },
      },
      toggle_masks: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.setRightPanel(Panel.Masks);
        },
      },
      toggle_ai: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.setRightPanel(Panel.Ai);
        },
      },
      toggle_presets: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.setRightPanel(Panel.Presets);
        },
      },
      toggle_metadata: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          if (s.ui.activeView === 'library') {
            s.ui.setUI({ libraryContextPanel: s.ui.libraryContextPanel === Panel.Metadata ? null : Panel.Metadata });
          } else {
            s.ui.setRightPanel(Panel.Metadata);
          }
        },
      },
      toggle_analytics: {
        shouldFire: (s: any) => !!s.editor.selectedImage,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.editor.setEditor({ isWaveformVisible: !s.editor.isWaveformVisible });
        },
      },
      toggle_export: {
        shouldFire: (s: any) =>
          s.ui.activeView === 'library' || (s.ui.activeView === 'editor' && !!s.editor.selectedImage?.isReady),
        execute: (e: any, s: any) => {
          e.preventDefault();
          if (s.ui.activeView === 'editor') {
            s.ui.setRightPanel(Panel.Export);
          } else {
            s.ui.setUI({ libraryContextPanel: s.ui.libraryContextPanel === Panel.Export ? null : Panel.Export });
          }
        },
      },
      toggle_library_exif: {
        shouldFire: (s: any) => s.ui.activeView === 'library',
        execute: (e: any, s: any) => {
          e.preventDefault();
          const current = s.settings.appSettings?.exifOverlay || ExifOverlay.Off;
          const nextState = {
            [ExifOverlay.Off]: ExifOverlay.Hover,
            [ExifOverlay.Hover]: ExifOverlay.Always,
            [ExifOverlay.Always]: ExifOverlay.Off,
          }[current as ExifOverlay];
          s.settings.handleSettingsChange({ ...s.settings.appSettings, exifOverlay: nextState });
        },
      },
      open_settings: {
        shouldFire: () => true,
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.setUI({ isSettingsOpen: true });
        },
      },
      focus_search: {
        shouldFire: (s: any) => s.ui.activeView === 'library',
        execute: (e: any, s: any) => {
          e.preventDefault();
          s.ui.requestSearchFocus();
        },
      },
      toggle_crop: {
        shouldFire: canEnterCrop,
        execute: (e: KeyboardEvent, s: ReturnType<typeof getStoreState>) => {
          e.preventDefault();
          if (e.repeat) return;
          if (s.ui.activeRightPanel === Panel.Crop) {
            s.editor.setEditor({ isStraightenActive: !s.editor.isStraightenActive });
          } else {
            s.ui.setRightPanel(Panel.Crop);
            s.editor.setEditor({ isStraightenActive: true });
          }
        },
      },
      rate_0: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(0);
        },
      },
      rate_1: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(1);
        },
      },
      rate_2: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(2);
        },
      },
      rate_3: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(3);
        },
      },
      rate_4: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(4);
        },
      },
      rate_5: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleRate(5);
        },
      },
      color_label_none: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel(null);
        },
      },
      color_label_red: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel('red');
        },
      },
      color_label_yellow: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel('yellow');
        },
      },
      color_label_green: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel('green');
        },
      },
      color_label_blue: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel('blue');
        },
      },
      color_label_purple: {
        shouldFire: () => true,
        execute: (e: any) => {
          e.preventDefault();
          handleSetColorLabel('purple');
        },
      },
      brush_size_up: {
        shouldFire: (s: any) =>
          s.ui.activeView === 'editor' &&
          !!s.editor.selectedImage &&
          !!s.editor.brushSettings &&
          s.ui.activeRightPanel === Panel.Masks,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const newSize = Math.min((s.editor.brushSettings.size || 50) + 10, 200);
          s.editor.setEditor({ brushSettings: { ...s.editor.brushSettings, size: newSize } });
        },
      },
      brush_size_down: {
        shouldFire: (s: any) =>
          s.ui.activeView === 'editor' &&
          !!s.editor.selectedImage &&
          !!s.editor.brushSettings &&
          s.ui.activeRightPanel === Panel.Masks,
        execute: (e: any, s: any) => {
          e.preventDefault();
          const newSize = Math.max((s.editor.brushSettings.size || 50) - 10, 1);
          s.editor.setEditor({ brushSettings: { ...s.editor.brushSettings, size: newSize } });
        },
      },
    };

    const builtinShortcuts = [
      {
        match: (event: KeyboardEvent, { editor, ui }: ReturnType<typeof getStoreState>) =>
          ui.activeView === 'editor' &&
          ui.activeRightPanel === Panel.Crop &&
          !!editor.selectedImage &&
          (event.metaKey || event.ctrlKey) &&
          !event.altKey &&
          !event.shiftKey &&
          (event.code === 'ArrowLeft' || event.code === 'ArrowRight'),
        execute: (event: KeyboardEvent, state: ReturnType<typeof getStoreState>) => {
          event.preventDefault();
          const { isSliderDragging, isRotationActive } = state.editor;
          if (isSliderDragging || isRotationActive) return;
          navigateEditorPhoto(event.code === 'ArrowLeft' ? -1 : 1, event, state);
        },
      },
      {
        match: (e: KeyboardEvent) => e.code === 'Escape',
        execute: (e: KeyboardEvent, s: ReturnType<typeof getStoreState>) => {
          e.preventDefault();
          if (e.repeat) return;
          if (s.ui.activeView === 'library' && s.ui.isLibraryQuickPreviewOpen) {
            s.ui.setUI({ isLibraryQuickPreviewOpen: false });
          } else if (s.editor.isStraightenActive) s.editor.setEditor({ isStraightenActive: false });
          else if (
            s.editor.isWbPickerActive ||
            s.editor.isColorSamplerActive ||
            s.editor.isLensBlurFocusPickActive ||
            s.editor.tatMode !== 'off'
          ) {
            s.editor.setEditor({
              isWbPickerActive: false,
              isColorSamplerActive: false,
              isLensBlurFocusPickActive: false,
              tatMode: 'off',
            });
          } else if (s.ui.customEscapeHandler) s.ui.customEscapeHandler();
          else if (s.editor.activeAiSubMaskId) s.editor.setEditor({ activeAiSubMaskId: null });
          else if (s.editor.activeAiPatchContainerId) s.editor.setEditor({ activeAiPatchContainerId: null });
          else if (s.editor.activeMaskId) s.editor.setEditor({ activeMaskId: null });
          else if (s.editor.activeMaskContainerId) s.editor.setEditor({ activeMaskContainerId: null });
          else if (s.ui.activeView === 'editor' && s.ui.activeRightPanel === Panel.Crop) {
            s.editor.finishCropEdit(false);
            s.ui.setRightPanel(Panel.Adjustments);
          } else if (s.ui.isFullScreen) handleToggleFullScreen();
          else if (s.ui.activeView === 'editor') handleBackToLibrary();
        },
      },
      {
        match: (e: KeyboardEvent, s: any) => {
          const isDeleteKey = e.code === 'Delete' || (s.settings.osPlatform === 'macos' && e.code === 'Backspace');
          return (
            isDeleteKey &&
            s.ui.activeView === 'editor' &&
            ((s.ui.activeRightPanel === Panel.Masks && !!s.editor.activeMaskContainerId) ||
              (s.ui.activeRightPanel === Panel.Ai && !!s.editor.activeAiPatchContainerId))
          );
        },
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          if (s.ui.activeRightPanel === Panel.Masks) {
            setAdjustments((state) => ({
              ...state,
              masks: state.masks.filter((mask) => mask.id !== s.editor.activeMaskContainerId),
            }));
            s.editor.setEditor({ activeMaskContainerId: null, activeMaskId: null });
          } else {
            setAdjustments((state) => ({
              ...state,
              aiPatches: state.aiPatches.filter((patch) => patch.id !== s.editor.activeAiPatchContainerId),
            }));
            s.editor.setEditor({ activeAiPatchContainerId: null, activeAiSubMaskId: null });
          }
        },
      },
      {
        match: (e: KeyboardEvent, s: any) =>
          s.ui.activeView === 'library' && ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.code),
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          const isNext = e.code === 'ArrowRight' || e.code === 'ArrowDown';
          const activePath = s.library.libraryActivePath;
          if (!activePath || sortedListRef.current.length === 0) return;
          const currentIndex = sortedListRef.current.findIndex((img) => img.path === activePath);
          if (currentIndex === -1) return;
          let nextIndex = isNext ? currentIndex + 1 : currentIndex - 1;
          if (nextIndex >= sortedListRef.current.length) nextIndex = 0;
          if (nextIndex < 0) nextIndex = sortedListRef.current.length - 1;
          const nextImage = sortedListRef.current[nextIndex];
          if (nextImage) {
            s.library.setLibrary({
              libraryActivePath: nextImage.path,
              multiSelectedPaths: [nextImage.path],
              selectionAnchorPath: nextImage.path,
            });
          }
        },
      },
    ];

    builtinShortcuts.push(
      {
        match: (e: KeyboardEvent, s: any) =>
          !e.metaKey &&
          !e.ctrlKey &&
          !e.altKey &&
          e.code === 'KeyJ' &&
          s.ui.activeView === 'editor' &&
          !!s.editor.selectedImage &&
          !comboMap.has(normalizeCombo(e, s.settings.osPlatform).join('+')),
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          s.editor.setEditor({ adjustments: toggleClippingWarning(s.editor.adjustments) });
        },
      },
      {
        match: (e: KeyboardEvent, s: any) =>
          !e.metaKey &&
          !e.ctrlKey &&
          !e.altKey &&
          e.code === 'Backslash' &&
          canCompare(s) &&
          !comboMap.has(normalizeCombo(e, s.settings.osPlatform).join('+')),
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          s.editor.toggleOriginalPreview();
        },
      },
      {
        match: (e: KeyboardEvent, s: any) =>
          !e.metaKey &&
          !e.ctrlKey &&
          !e.altKey &&
          e.code === 'KeyY' &&
          canCompare(s) &&
          !comboMap.has(normalizeCombo(e, s.settings.osPlatform).join('+')),
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          s.editor.toggleSplitCompare();
        },
      },
      {
        match: (e: KeyboardEvent, s: any) =>
          !e.metaKey &&
          !e.ctrlKey &&
          !e.altKey &&
          !e.shiftKey &&
          e.code === 'KeyZ' &&
          s.ui.activeView === 'editor' &&
          !!s.editor.selectedImage &&
          !comboMap.has(normalizeCombo(e, s.settings.osPlatform).join('+')),
        execute: (e: KeyboardEvent, s: any) => {
          e.preventDefault();
          const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
          const { originalSize, displaySize, baseRenderSize } = s.editor;
          const currentRatio =
            originalSize?.width > 0 && displaySize?.width > 0 ? (displaySize.width * dpr) / originalSize.width : 1.0;
          let fitRatio = 1.0;
          if (originalSize?.width > 0 && baseRenderSize?.width > 0) {
            const originalAspect = originalSize.width / originalSize.height;
            const baseAspect = baseRenderSize.width / baseRenderSize.height;
            fitRatio =
              originalAspect > baseAspect
                ? (baseRenderSize.width * dpr) / originalSize.width
                : (baseRenderSize.height * dpr) / originalSize.height;
          }
          if (Math.abs(currentRatio - fitRatio) < 0.06 || currentRatio < 0.94) {
            handleZoomChange(1.0);
          } else if (Math.abs(currentRatio - 1.0) < 0.08) {
            handleZoomChange(2.0);
          } else {
            handleZoomChange(0, true);
          }
        },
      },
    );

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const state = getStoreState();

      const isModalOpen =
        state.ui.isCreateFolderModalOpen ||
        state.ui.isRenameFolderModalOpen ||
        state.ui.isRenameFileModalOpen ||
        state.ui.isImportModalOpen ||
        state.ui.isCopyPasteSettingsModalOpen ||
        state.ui.isEditorExportDialogOpen ||
        state.ui.confirmModalState.isOpen ||
        state.ui.panoramaModalState.isOpen ||
        state.ui.imageStackModalState.isOpen ||
        state.ui.cullingModalState.isOpen ||
        state.ui.collageModalState.isOpen ||
        state.ui.denoiseModalState.isOpen ||
        state.ui.negativeModalState.isOpen;

      if (isModalOpen) return;

      if (state.ui.isSettingsOpen) {
        if (event.code === 'Escape' && !event.isComposing && event.keyCode !== 229) {
          event.preventDefault();
          state.ui.setUI({ isSettingsOpen: false });
        }
        return;
      }

      if (shouldIgnoreShortcutEvent(event)) return;

      for (const builtin of builtinShortcuts) {
        if (builtin.match(event, state)) {
          builtin.execute(event, state);
          return;
        }
      }

      const normalized = normalizeCombo(event, state.settings.osPlatform);
      const action = comboMap.get(normalized.join('+'));

      if (action) {
        const handler = actions[action];
        if (handler && (!handler.shouldFire || handler.shouldFire(state))) {
          handler.execute(event, state);
          return;
        }
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [
    handleBackToLibrary,
    handleDeleteSelected,
    handleImageSelect,
    handlePasteFiles,
    handleToggleFullScreen,
    handleZoomChange,
    handleRotate,
    handleCopyAdjustments,
    handleCopyImagePaths,
    handlePasteAdjustments,
    setAdjustments,
    handleRate,
    handleSetColorLabel,
  ]);
};
