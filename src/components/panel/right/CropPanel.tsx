import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  ChevronRight,
  Copy,
  Eye,
  FlipHorizontal,
  FlipVertical,
  Grid2X2,
  Loader2,
  Lock,
  LockOpen,
  RectangleHorizontal,
  RectangleVertical,
  RotateCcw,
  RotateCw,
  Ruler,
  Sparkles,
  X,
} from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import { message } from '../../ui/messageApi';
import { Adjustments, INITIAL_ADJUSTMENTS } from '../../../utils/adjustments';
import clsx from 'clsx';
import { Invokes, Orientation, Panel } from '../../ui/AppProperties';
import Text from '../../ui/Text';
import Button from '../../ui/Button';
import Dropdown from '../../ui/Dropdown';
import Slider from '../../ui/Slider';
import { TextColors, TextVariants, TextWeights } from '../../../types/typography';
import { useEditorStore } from '../../../store/useEditorStore';
import { useUIStore } from '../../../store/useUIStore';
import { useLibraryStore } from '../../../store/useLibraryStore';
import { useEditorActions } from '../../../hooks/useEditorActions';
import { useCropSync } from '../../../hooks/useCropSync';
import { useContextMenu } from '../../../context/ContextMenuContext';
import {
  calculateAreaPreservingCrop,
  calculateCenteredCrop,
  getCropOutputDimensions,
  isCropWithinBounds,
  resolveCropForConstraintChange,
  rotateCropQuarterTurn,
} from '../../../utils/cropUtils';
import { Crop } from 'react-image-crop';
import GeometryPanel from '../../adjustments/Geometry';
import {
  getCropGuideOrientationCount,
  getNextCropGuide,
  ROTATABLE_CROP_GUIDES,
  type CropGuideMode,
  type UprightMode,
} from '../../../types/crop';
import { shouldIgnoreShortcutEvent } from '../../../utils/keyboardUtils';
import { mapOrientedUprightCorrection, snapUprightGuides, solveGuidedUpright } from '../../../utils/upright';
import { BASE_RATIO, ORIGINAL_RATIO, RATIO_TOLERANCE, orientRatio, type CropPreset } from './CropPanel/aspectRatios';
import { type StraightenAnalysisResult, type UprightAnalysisResult } from './CropPanel/analysisResults';
import { createCropResetSnapshot } from './CropPanel/cropSnapshots';
import { useCropGuideMenu } from '../editor/overlays/useCropGuideMenu';

const CROP_NUDGE_DIRECTIONS = new Map<string, [number, number]>([
  ['ArrowLeft', [-1, 0]],
  ['ArrowRight', [1, 0]],
  ['ArrowUp', [0, -1]],
  ['ArrowDown', [0, 1]],
]);

function focusCropCanvas() {
  document.querySelector<HTMLElement>('[data-crop-canvas]')?.focus({ preventScroll: true });
}

export default function CropPanel() {
  const imagePath = useEditorStore((s) => s.selectedImage?.path);
  return <CropPanelSession key={imagePath} />;
}

function CropPanelSession() {
  const { t } = useTranslation();
  const selectedImage = useEditorStore((s) => s.selectedImage);
  const adjustments = useEditorStore((s) => s.adjustments);
  const liveRotation = useEditorStore((s) => s.liveRotation);
  const isStraightenActive = useEditorStore((s) => s.isStraightenActive);
  const cropGuideMode = useEditorStore((s) => s.cropGuideMode);
  const uprightMode = useEditorStore((s) => s.uprightMode);
  const uprightGuides = useEditorStore((s) => s.uprightGuides);
  const isGuidedUprightActive = useEditorStore((s) => s.isGuidedUprightActive);
  const isCropPreviewUpdating = useEditorStore((s) => s.isCropPreviewUpdating);
  const uncroppedAdjustedPreviewUrl = useEditorStore((s) => s.uncroppedAdjustedPreviewUrl);
  const cropHistoryRestoreRevision = useEditorStore((s) => s.cropHistoryRestoreRevision);
  const setEditor = useEditorStore((s) => s.setEditor);
  const beginCropEdit = useEditorStore((s) => s.beginCropEdit);
  const finishCropEdit = useEditorStore((s) => s.finishCropEdit);
  const setRightPanel = useUIStore((s) => s.setRightPanel);
  const setCustomEscapeHandler = useUIStore((s) => s.setCustomEscapeHandler);
  const cropResultPreviewPath = useUIStore((s) => s.cropResultPreviewPath);
  const setUI = useUIStore((s) => s.setUI);
  const otherPhotosSelected = useLibraryStore((s) => s.multiSelectedPaths.some((path) => path !== selectedImage?.path));
  const { showContextMenu } = useContextMenu();
  const { isSyncing, syncCrop } = useCropSync();
  const { setAdjustments } = useEditorActions();
  const [customW, setCustomW] = useState('');
  const [customH, setCustomH] = useState('');
  const [isRotationActive, setIsRotationActive] = useState(false);
  const [preferPortrait, setPreferPortrait] = useState(false);
  const [isEditingCustom, setIsEditingCustom] = useState(false);
  const [displayPresetId, setDisplayPresetId] = useState('free');
  const [isGeometryExpanded, setIsGeometryExpanded] = useState(false);
  const [isAutoStraightening, setIsAutoStraightening] = useState(false);
  const [isAnalyzingUpright, setIsAnalyzingUpright] = useState(false);

  const localRotationRef = useRef<number | null>(null);
  const customWidthRef = useRef<HTMLInputElement>(null);
  const focusCustomWidthOnMount = useRef(false);
  const lastConstrainedRatioRef = useRef<number | null>(null);
  const preferredPresetIdRef = useRef<string | null>(null);
  const selectedImagePathRef = useRef<string | null>(null);
  const autoStraightenRequestRef = useRef(0);
  const uprightRequestRef = useRef(0);
  const lastSolvedGuideCountRef = useRef(0);
  const previousHistoryRestoreRevision = useRef(cropHistoryRestoreRevision);
  const isRestoringCropHistory = cropHistoryRestoreRevision !== previousHistoryRestoreRevision.current;
  const isCropResultPreview = cropResultPreviewPath !== null && cropResultPreviewPath === selectedImage?.path;
  const PRESETS = useMemo<Array<CropPreset>>(
    () => [
      {
        id: 'original',
        name: t('editor.crop.presets.original.name'),
        value: ORIGINAL_RATIO,
        tooltip: t('editor.crop.presets.original.desc'),
      },
      {
        id: 'free',
        name: t('editor.crop.presets.free.name'),
        value: null,
        tooltip: t('editor.crop.presets.free.desc'),
      },
      { id: 'square', name: t('editor.crop.presets.sq.name'), value: 1, tooltip: t('editor.crop.presets.sq.desc') },
      { id: '5x4', name: t('editor.crop.presets.r54.name'), value: 5 / 4, tooltip: t('editor.crop.presets.r54.desc') },
      { id: '4x3', name: t('editor.crop.presets.r43.name'), value: 4 / 3, tooltip: t('editor.crop.presets.r43.desc') },
      { id: '3x2', name: t('editor.crop.presets.r32.name'), value: 3 / 2, tooltip: t('editor.crop.presets.r32.desc') },
      { id: '5x7', name: '5:7', value: 7 / 5, tooltip: '5:7' },
      {
        id: '16x9',
        name: t('editor.crop.presets.r169.name'),
        value: 16 / 9,
        tooltip: t('editor.crop.presets.r169.desc'),
      },
      {
        id: '21x9',
        name: t('editor.crop.presets.r219.name'),
        value: 21 / 9,
        tooltip: t('editor.crop.presets.r219.desc'),
      },
      {
        id: '65x24',
        name: t('editor.crop.presets.r6524.name'),
        value: 65 / 24,
        tooltip: t('editor.crop.presets.r6524.desc'),
      },
    ],
    [t],
  );
  const ratioOptions = useMemo(
    () => [
      ...PRESETS.map((preset) => ({ label: preset.name, value: preset.id, description: preset.tooltip })),
      {
        description: t('editor.crop.presets.custom.tooltip'),
        label: t('editor.crop.presets.custom.name'),
        value: 'custom',
      },
    ],
    [PRESETS, t],
  );

  const updateLocalRotation = useCallback(
    (val: number | null) => {
      localRotationRef.current = val;
      setEditor({ liveRotation: val });
    },
    [setEditor],
  );

  const setCropGuide = useCallback((mode: CropGuideMode) => setEditor({ cropGuideMode: mode }), [setEditor]);
  const showCropGuideMenu = useCropGuideMenu(cropGuideMode, setCropGuide);

  const rotateCropGuide = useCallback(
    (updater: React.SetStateAction<number>) => {
      setEditor((state) => ({
        cropGuideRotation: typeof updater === 'function' ? updater(state.cropGuideRotation) : updater,
      }));
    },
    [setEditor],
  );

  const lastSyncedRatio = useRef<number | null>(null);
  const discardCustomRatioOnBlur = useRef(false);

  const {
    aspectRatio,
    constrainCrop = false,
    rotation = 0,
    flipHorizontal = false,
    flipVertical = false,
    orientationSteps = 0,
  } = adjustments;

  useLayoutEffect(() => {
    if (selectedImage?.isReady) beginCropEdit();
  }, [beginCropEdit, selectedImage?.isReady, selectedImage?.path]);

  useEffect(() => {
    if (isStraightenActive) {
      updateLocalRotation(null);
    }
  }, [isStraightenActive, updateLocalRotation]);

  useLayoutEffect(() => {
    if (isCropResultPreview && (isStraightenActive || isGuidedUprightActive)) {
      setUI({ cropResultPreviewPath: null });
    }
  }, [isCropResultPreview, isGuidedUprightActive, isStraightenActive, setUI]);

  useEffect(() => {
    return () => {
      uprightRequestRef.current += 1;
      autoStraightenRequestRef.current += 1;
      setEditor({ isRotationActive: false, isSliderDragging: false, liveRotation: null });
    };
  }, [setEditor]);

  const getEffectiveOriginalRatio = useCallback(() => {
    if (!selectedImage?.width || !selectedImage?.height) {
      return null;
    }
    const isSwapped = orientationSteps === 1 || orientationSteps === 3;
    const W = isSwapped ? selectedImage.height : selectedImage.width;
    const H = isSwapped ? selectedImage.width : selectedImage.height;
    return W > 0 && H > 0 ? W / H : null;
  }, [selectedImage, orientationSteps]);

  const activePreset = useMemo(() => {
    if (aspectRatio === null) {
      return PRESETS.find((p: CropPreset) => p.value === null);
    }

    const originalRatio = getEffectiveOriginalRatio();
    if (
      originalRatio &&
      (Math.abs(aspectRatio - originalRatio) < RATIO_TOLERANCE ||
        Math.abs(aspectRatio - 1 / originalRatio) < RATIO_TOLERANCE)
    ) {
      return PRESETS.find((p: CropPreset) => p.value === ORIGINAL_RATIO);
    }

    const numericPresetMatch = PRESETS.find(
      (p: CropPreset) =>
        p.value &&
        p.value !== ORIGINAL_RATIO &&
        (Math.abs(aspectRatio - p.value) < RATIO_TOLERANCE || Math.abs(aspectRatio - 1 / p.value) < RATIO_TOLERANCE),
    );

    if (numericPresetMatch) {
      return numericPresetMatch;
    }

    return null;
  }, [aspectRatio, getEffectiveOriginalRatio, PRESETS]);

  useLayoutEffect(() => {
    if (!isRestoringCropHistory) return;
    previousHistoryRestoreRevision.current = cropHistoryRestoreRevision;
    uprightRequestRef.current += 1;
    autoStraightenRequestRef.current += 1;
    preferredPresetIdRef.current = null;
    lastConstrainedRatioRef.current = aspectRatio;
    lastSyncedRatio.current = null;
    discardCustomRatioOnBlur.current = false;
    if (localRotationRef.current !== null) updateLocalRotation(null);
    setIsRotationActive(false);
    setIsAutoStraightening(false);
    setIsAnalyzingUpright(false);
    setIsEditingCustom(false);
    setPreferPortrait(aspectRatio !== null && aspectRatio < 1);
    setDisplayPresetId(activePreset?.id ?? 'custom');
  }, [activePreset, aspectRatio, cropHistoryRestoreRevision, isRestoringCropHistory, updateLocalRotation]);

  useEffect(() => {
    const imagePath = selectedImage?.path ?? null;
    const imageChanged = selectedImagePathRef.current !== imagePath;
    selectedImagePathRef.current = imagePath;

    if (aspectRatio === null) {
      if (imageChanged) {
        setDisplayPresetId('free');
        lastConstrainedRatioRef.current = null;
      }
      preferredPresetIdRef.current = null;
      return;
    }

    lastConstrainedRatioRef.current = aspectRatio;

    const presetMatchesRatio = (presetId: string) => {
      if (presetId === 'custom') return true;
      const preset = PRESETS.find((candidate) => candidate.id === presetId);
      if (!preset || preset.value === null) return false;
      if (preset.value === ORIGINAL_RATIO) {
        const originalRatio = getEffectiveOriginalRatio();
        return (
          originalRatio !== null &&
          (Math.abs(aspectRatio - originalRatio) < RATIO_TOLERANCE ||
            Math.abs(aspectRatio - 1 / originalRatio) < RATIO_TOLERANCE)
        );
      }
      return (
        Math.abs(aspectRatio - preset.value) < RATIO_TOLERANCE ||
        Math.abs(aspectRatio - 1 / preset.value) < RATIO_TOLERANCE
      );
    };

    const preferredPresetId = preferredPresetIdRef.current;
    if (preferredPresetId && presetMatchesRatio(preferredPresetId)) {
      setDisplayPresetId(preferredPresetId);
      preferredPresetIdRef.current = null;
      return;
    }
    preferredPresetIdRef.current = null;

    if (imageChanged || !presetMatchesRatio(displayPresetId)) {
      setDisplayPresetId(activePreset?.id ?? 'custom');
    }
  }, [activePreset, aspectRatio, displayPresetId, getEffectiveOriginalRatio, PRESETS, selectedImage?.path]);

  const effectiveAspectForUi = aspectRatio ?? lastConstrainedRatioRef.current;
  const orientation = effectiveAspectForUi && effectiveAspectForUi < 1 ? Orientation.Vertical : Orientation.Horizontal;
  const isAspectConstrained = aspectRatio !== null;
  const isCustomActive = displayPresetId === 'custom';
  useLayoutEffect(() => {
    if (!isCustomActive || !focusCustomWidthOnMount.current) return;
    focusCustomWidthOnMount.current = false;
    customWidthRef.current?.focus();
  }, [isCustomActive]);

  const orientedImageAspect = useMemo(() => {
    if (!selectedImage?.width || !selectedImage?.height) return 1;
    return orientationSteps % 2 === 1
      ? selectedImage.height / selectedImage.width
      : selectedImage.width / selectedImage.height;
  }, [orientationSteps, selectedImage]);

  useEffect(() => {
    if (aspectRatio && aspectRatio !== 1) {
      setPreferPortrait(aspectRatio < 1);
    }
  }, [aspectRatio]);

  useEffect(() => {
    const customRatio = aspectRatio ?? lastConstrainedRatioRef.current;
    if (isCustomActive && customRatio && !isEditingCustom) {
      if (lastSyncedRatio.current === null || Math.abs(lastSyncedRatio.current - customRatio) > RATIO_TOLERANCE) {
        const h = 100;
        const w = customRatio * h;
        setCustomW(w.toFixed(1).replace(/\.0$/, ''));
        setCustomH(h.toString());
        lastSyncedRatio.current = customRatio;
      }
    } else if (!isCustomActive) {
      lastSyncedRatio.current = null;
    }
  }, [isCustomActive, aspectRatio, isEditingCustom]);

  const applyAspectRatio = useCallback(
    (newAspectRatio: number | null) => {
      if (newAspectRatio === null) {
        setAdjustments((prev: Adjustments) => ({ ...prev, aspectRatio: null }));
        return;
      }
      let newCrop: Crop | null = null;
      if (selectedImage?.width && selectedImage?.height) {
        newCrop =
          calculateAreaPreservingCrop(
            selectedImage.width,
            selectedImage.height,
            orientationSteps,
            newAspectRatio,
            rotation,
            adjustments.crop,
            constrainCrop,
            adjustments,
          ) ??
          calculateCenteredCrop(
            selectedImage.width,
            selectedImage.height,
            orientationSteps,
            newAspectRatio,
            rotation,
            constrainCrop,
            adjustments,
          );
      }
      setAdjustments((prev: Adjustments) => ({ ...prev, aspectRatio: newAspectRatio, crop: newCrop }));
    },
    [selectedImage, orientationSteps, rotation, adjustments.crop, constrainCrop, setAdjustments],
  );

  useEffect(() => {
    if (!isRestoringCropHistory && displayPresetId === 'original') {
      const originalRatio = getEffectiveOriginalRatio();
      const nextRatio = originalRatio === null ? null : orientRatio(originalRatio, preferPortrait);
      if (nextRatio !== null && aspectRatio && Math.abs(aspectRatio - nextRatio) > RATIO_TOLERANCE) {
        preferredPresetIdRef.current = 'original';
        applyAspectRatio(nextRatio);
      }
    }
  }, [
    orientationSteps,
    displayPresetId,
    aspectRatio,
    getEffectiveOriginalRatio,
    applyAspectRatio,
    preferPortrait,
    isRestoringCropHistory,
  ]);

  const handleCustomInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const { name, value } = e.target;
    if (name === 'customW') {
      setCustomW(value);
    } else if (name === 'customH') {
      setCustomH(value);
    }
  };

  const handleCustomInputFocus = () => {
    setIsEditingCustom(true);
  };

  const handleApplyCustomRatio = () => {
    setIsEditingCustom(false);
    const discard = discardCustomRatioOnBlur.current;
    discardCustomRatioOnBlur.current = false;
    const numW = Number(customW);
    const numH = Number(customH);
    const newAspectRatio = numW / numH;

    if (discard || numW <= 0 || numH <= 0 || !Number.isFinite(newAspectRatio)) {
      const savedRatio = aspectRatio ?? lastConstrainedRatioRef.current ?? BASE_RATIO;
      setCustomW((savedRatio * 100).toFixed(1).replace(/\.0$/, ''));
      setCustomH('100');
      return;
    }

    lastSyncedRatio.current = newAspectRatio;
    setDisplayPresetId('custom');
    if (!aspectRatio || Math.abs(aspectRatio - newAspectRatio) > RATIO_TOLERANCE) {
      preferredPresetIdRef.current = 'custom';
      applyAspectRatio(newAspectRatio);
    } else {
      preferredPresetIdRef.current = null;
    }
  };

  const handleCustomInputKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
    if (event.key !== 'Enter' && event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    discardCustomRatioOnBlur.current = event.key === 'Escape';
    event.currentTarget.blur();
    focusCropCanvas();
  };

  const getCurrentCropRatio = useCallback(() => {
    const currentCrop = adjustments.crop;
    if (currentCrop?.width && currentCrop?.height) {
      const cropRatio = currentCrop.width / currentCrop.height;
      if (currentCrop.unit === '%') {
        const imageRatio = getEffectiveOriginalRatio();
        return imageRatio ? cropRatio * imageRatio : null;
      }
      return cropRatio;
    }
    return getEffectiveOriginalRatio();
  }, [adjustments.crop, getEffectiveOriginalRatio]);

  const handlePresetChange = (presetId: string) => {
    setDisplayPresetId(presetId);
    preferredPresetIdRef.current = presetId;

    if (presetId === 'custom') {
      const customWidth = parseFloat(customW);
      const customHeight = parseFloat(customH);
      const enteredRatio = customWidth > 0 && customHeight > 0 ? customWidth / customHeight : null;
      const fallbackRatio = getCurrentCropRatio() ?? lastConstrainedRatioRef.current ?? BASE_RATIO;
      const customRatio = enteredRatio ?? fallbackRatio;
      setPreferPortrait(customRatio < 1);
      applyAspectRatio(customRatio);
      if (customWidthRef.current) customWidthRef.current.focus();
      else focusCustomWidthOnMount.current = true;
      return;
    }

    const preset = PRESETS.find((candidate) => candidate.id === presetId);
    if (!preset) return;

    if (preset.value === ORIGINAL_RATIO) {
      const originalRatio = getEffectiveOriginalRatio();
      if (originalRatio) {
        setPreferPortrait(originalRatio < 1);
        applyAspectRatio(originalRatio);
      }
      focusCropCanvas();
      return;
    }

    const targetRatio = preset.value;
    const newAspectRatio = targetRatio ? orientRatio(targetRatio, preferPortrait) : null;

    applyAspectRatio(newAspectRatio);
    focusCropCanvas();
  };

  const handleOrientationToggle = useCallback(() => {
    if (aspectRatio && aspectRatio !== 1) {
      const newRatio = 1 / aspectRatio;
      setPreferPortrait(newRatio < 1);
      preferredPresetIdRef.current = displayPresetId;
      applyAspectRatio(newRatio);
    }
  }, [aspectRatio, applyAspectRatio, displayPresetId]);

  const handleAspectConstraintToggle = useCallback(() => {
    if (isAspectConstrained) {
      lastConstrainedRatioRef.current = aspectRatio;
      applyAspectRatio(null);
      return;
    }

    let nextPresetId = displayPresetId;
    let nextRatio: number | null = null;
    const preset = PRESETS.find((candidate) => candidate.id === displayPresetId);

    if (preset?.value === ORIGINAL_RATIO) {
      const originalRatio = getEffectiveOriginalRatio();
      nextRatio = originalRatio ? orientRatio(originalRatio, preferPortrait) : null;
    } else if (preset?.value) {
      nextRatio = orientRatio(preset.value, preferPortrait);
    } else {
      nextRatio = getCurrentCropRatio() ?? lastConstrainedRatioRef.current ?? getEffectiveOriginalRatio();
      if (nextPresetId === 'free') {
        nextPresetId = 'custom';
        setDisplayPresetId(nextPresetId);
      }
    }

    if (nextRatio) {
      setPreferPortrait(nextRatio < 1);
      preferredPresetIdRef.current = nextPresetId;
      applyAspectRatio(nextRatio);
    }
  }, [
    PRESETS,
    applyAspectRatio,
    aspectRatio,
    displayPresetId,
    getCurrentCropRatio,
    getEffectiveOriginalRatio,
    isAspectConstrained,
    preferPortrait,
  ]);

  const handleResetCrop = useCallback(() => {
    const originalAspectRatio =
      selectedImage?.width && selectedImage?.height ? selectedImage.width / selectedImage.height : null;
    const resetSnapshot = createCropResetSnapshot(originalAspectRatio);

    autoStraightenRequestRef.current += 1;
    uprightRequestRef.current += 1;
    lastSolvedGuideCountRef.current = 0;
    setPreferPortrait(Boolean(originalAspectRatio && originalAspectRatio < 1));
    setIsEditingCustom(false);
    setIsAutoStraightening(false);
    setIsAnalyzingUpright(false);
    setIsRotationActive(false);
    setCustomW('');
    setCustomH('');
    lastSyncedRatio.current = null;
    updateLocalRotation(null);
    setEditor({
      isGuidedUprightActive: false,
      isRotationActive: false,
      isSliderDragging: false,
      isStraightenActive: false,
      liveRotation: null,
      uprightGuides: [],
      uprightMode: 'off',
    });
    setDisplayPresetId('original');
    preferredPresetIdRef.current = 'original';
    lastConstrainedRatioRef.current = originalAspectRatio;

    setAdjustments((prev: Adjustments) => ({
      ...prev,
      ...resetSnapshot,
      sectionVisibility: { ...prev.sectionVisibility, geometry: true },
    }));
  }, [selectedImage, setAdjustments, setEditor, updateLocalRotation]);

  const isOrientationToggleDisabled = !isAspectConstrained || !aspectRatio || aspectRatio === 1;

  const displayRotation = liveRotation ?? (rotation || 0);

  const handleFineRotationChange = (e: any) => {
    if (isGuidedUprightActive) {
      lastSolvedGuideCountRef.current = 0;
      setEditor({ isGuidedUprightActive: false, uprightGuides: [], uprightMode: 'off' });
    }
    const newFineRotation = parseFloat(e.target.value);
    if (isRotationActive) {
      updateLocalRotation(newFineRotation);
    } else {
      setAdjustments((prev: Adjustments) => ({ ...prev, rotation: newFineRotation }));
    }
  };

  const handleStepRotate = (degrees: number) => {
    const increment = degrees > 0 ? 1 : 3;
    const direction = degrees > 0 ? 1 : -1;
    setEditor({
      isGuidedUprightActive: false,
      isStraightenActive: false,
      uprightGuides: [],
      uprightMode: uprightMode === 'guided' ? 'off' : uprightMode,
    });
    if (lastConstrainedRatioRef.current) {
      lastConstrainedRatioRef.current = 1 / lastConstrainedRatioRef.current;
      setPreferPortrait(lastConstrainedRatioRef.current < 1);
    }
    setAdjustments((prev: Adjustments) => {
      const newAspectRatio = prev.aspectRatio && prev.aspectRatio !== 0 ? 1 / prev.aspectRatio : null;
      const newOrientationSteps = ((prev.orientationSteps || 0) + increment) % 4;
      const newCrop =
        selectedImage?.width && selectedImage?.height
          ? prev.crop
            ? rotateCropQuarterTurn(
                prev.crop,
                selectedImage.width,
                selectedImage.height,
                prev.orientationSteps || 0,
                direction,
              )
            : calculateCenteredCrop(
                selectedImage.width,
                selectedImage.height,
                newOrientationSteps,
                newAspectRatio,
                0,
                prev.constrainCrop ?? false,
                prev,
              )
          : null;
      return {
        ...prev,
        aspectRatio: newAspectRatio,
        orientationSteps: newOrientationSteps,
        rotation: 0,
        crop: newCrop,
      };
    });
  };

  const resetFineRotation = () => {
    updateLocalRotation(null);
    setAdjustments((prev: Partial<Adjustments>) => ({ ...prev, rotation: 0 }));
  };

  const toggleStraighten = useCallback(() => {
    updateLocalRotation(null);
    lastSolvedGuideCountRef.current = 0;
    setEditor((state) => ({
      isGuidedUprightActive: false,
      isStraightenActive: !state.isStraightenActive,
      uprightGuides: [],
      uprightMode: state.uprightMode === 'guided' ? 'off' : state.uprightMode,
    }));
  }, [setEditor, updateLocalRotation]);

  const handleAutoStraighten = useCallback(async () => {
    if (!selectedImage || isAutoStraightening) return;

    const requestId = ++autoStraightenRequestRef.current;
    const imagePath = selectedImage.path;
    setIsAutoStraightening(true);
    lastSolvedGuideCountRef.current = 0;
    setEditor({
      isGuidedUprightActive: false,
      isStraightenActive: false,
      uprightGuides: [],
      uprightMode: uprightMode === 'guided' ? 'off' : uprightMode,
    });
    updateLocalRotation(null);

    try {
      const result = await invoke<StraightenAnalysisResult>(Invokes.AnalyzeCropStraighten, {
        jsAdjustments: adjustments,
      });

      if (requestId !== autoStraightenRequestRef.current || selectedImagePathRef.current !== imagePath) return;

      if (!result.detected) {
        message.info(t('editor.crop.autoStraightenNoLines'));
        return;
      }

      setAdjustments((prev: Adjustments) => ({ ...prev, rotation: result.angle }));
    } catch (error) {
      if (requestId === autoStraightenRequestRef.current) {
        message.error(t('editor.crop.autoStraightenFailed', { error: String(error) }));
      }
    } finally {
      if (requestId === autoStraightenRequestRef.current) {
        setIsAutoStraightening(false);
      }
    }
  }, [adjustments, isAutoStraightening, selectedImage, setAdjustments, setEditor, t, updateLocalRotation, uprightMode]);

  useEffect(
    () => () => {
      autoStraightenRequestRef.current += 1;
      uprightRequestRef.current += 1;
    },
    [],
  );

  const exitGuidedUpright = useCallback(() => {
    lastSolvedGuideCountRef.current = 0;
    setEditor({ isGuidedUprightActive: false, uprightGuides: [], uprightMode: 'off' });
  }, [setEditor]);

  const clearGuidedUpright = useCallback(() => {
    lastSolvedGuideCountRef.current = 0;
    setEditor({ uprightGuides: [] });
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      sectionVisibility: { ...prev.sectionVisibility, geometry: true },
      transformVertical: 0,
      transformHorizontal: 0,
      transformRotate: 0,
    }));
  }, [setAdjustments, setEditor]);

  const handleUprightMode = useCallback(
    async (mode: UprightMode) => {
      if (!selectedImage || isAnalyzingUpright) return;
      updateLocalRotation(null);
      setEditor({ isStraightenActive: false });

      if (mode === 'guided') {
        uprightRequestRef.current += 1;
        lastSolvedGuideCountRef.current = 0;
        setIsGeometryExpanded(true);
        setEditor({
          isGuidedUprightActive: true,
          uprightGuides: [],
          uprightMode: 'guided',
        });
        setAdjustments((prev: Adjustments) => ({
          ...prev,
          sectionVisibility: { ...prev.sectionVisibility, geometry: true },
          transformVertical: 0,
          transformHorizontal: 0,
          transformRotate: 0,
        }));
        return;
      }

      if (mode === 'off') {
        uprightRequestRef.current += 1;
        exitGuidedUpright();
        setEditor({ uprightMode: 'off' });
        setAdjustments((prev: Adjustments) => ({
          ...prev,
          sectionVisibility: { ...prev.sectionVisibility, geometry: true },
          transformVertical: 0,
          transformHorizontal: 0,
          transformRotate: 0,
        }));
        return;
      }

      const requestId = ++uprightRequestRef.current;
      const imagePath = selectedImage.path;
      exitGuidedUpright();
      setIsAnalyzingUpright(true);

      try {
        const result = await invoke<UprightAnalysisResult>(Invokes.AnalyzeCropUpright, {
          mode,
          jsAdjustments: adjustments,
        });
        if (requestId !== uprightRequestRef.current || selectedImagePathRef.current !== imagePath) return;

        if (!result.detected) {
          message.info(t('editor.crop.autoStraightenNoLines'));
          return;
        }

        setAdjustments((prev: Adjustments) => ({
          ...prev,
          sectionVisibility: { ...prev.sectionVisibility, geometry: true },
          transformVertical: result.vertical,
          transformHorizontal: result.horizontal,
          transformRotate: result.rotation,
        }));
        setEditor({ uprightMode: mode });
      } catch (error) {
        if (requestId === uprightRequestRef.current) {
          message.error(t('editor.crop.autoStraightenFailed', { error: String(error) }));
        }
      } finally {
        if (requestId === uprightRequestRef.current) setIsAnalyzingUpright(false);
      }
    },
    [
      adjustments,
      exitGuidedUpright,
      isAnalyzingUpright,
      selectedImage,
      setAdjustments,
      setEditor,
      t,
      updateLocalRotation,
    ],
  );

  useEffect(() => {
    if (!isGuidedUprightActive) {
      lastSolvedGuideCountRef.current = 0;
      return;
    }
    if (uprightGuides.length < 2) {
      lastSolvedGuideCountRef.current = uprightGuides.length;
      return;
    }
    if (uprightGuides.length <= lastSolvedGuideCountRef.current) return;

    const correction = mapOrientedUprightCorrection(
      solveGuidedUpright(uprightGuides, orientedImageAspect),
      orientationSteps,
      flipHorizontal,
      flipVertical,
    );
    lastSolvedGuideCountRef.current = uprightGuides.length;
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      sectionVisibility: { ...prev.sectionVisibility, geometry: true },
      transformRotate: Math.max(-45, Math.min(45, (prev.transformRotate ?? 0) + correction.rotation)),
      transformVertical: Math.max(-100, Math.min(100, (prev.transformVertical ?? 0) + correction.vertical)),
      transformHorizontal: Math.max(-100, Math.min(100, (prev.transformHorizontal ?? 0) + correction.horizontal)),
    }));
    setEditor({ uprightGuides: snapUprightGuides(uprightGuides), uprightMode: 'guided' });
  }, [
    flipHorizontal,
    flipVertical,
    isGuidedUprightActive,
    orientationSteps,
    orientedImageAspect,
    setAdjustments,
    setEditor,
    uprightGuides,
  ]);

  const cropDimensionsLabel = useMemo(() => {
    if (!selectedImage?.width || !selectedImage?.height) return '';
    const size = getCropOutputDimensions(selectedImage.width, selectedImage.height, orientationSteps, adjustments.crop);
    return t('editor.crop.outputDimensions', size);
  }, [adjustments.crop, orientationSteps, selectedImage, t]);

  const hasGeometryAdjustments = useMemo(
    () =>
      (adjustments.transformProjection ?? 0) !== (INITIAL_ADJUSTMENTS.transformProjection ?? 0) ||
      (adjustments.transformVertical ?? 0) !== (INITIAL_ADJUSTMENTS.transformVertical ?? 0) ||
      (adjustments.transformHorizontal ?? 0) !== (INITIAL_ADJUSTMENTS.transformHorizontal ?? 0) ||
      (adjustments.transformRotate ?? 0) !== (INITIAL_ADJUSTMENTS.transformRotate ?? 0) ||
      (adjustments.transformAspect ?? 0) !== (INITIAL_ADJUSTMENTS.transformAspect ?? 0) ||
      (adjustments.transformScale ?? 100) !== (INITIAL_ADJUSTMENTS.transformScale ?? 100) ||
      (adjustments.transformXOffset ?? 0) !== (INITIAL_ADJUSTMENTS.transformXOffset ?? 0) ||
      (adjustments.transformYOffset ?? 0) !== (INITIAL_ADJUSTMENTS.transformYOffset ?? 0),
    [adjustments],
  );

  const resetGeometry = useCallback(() => {
    uprightRequestRef.current += 1;
    lastSolvedGuideCountRef.current = 0;
    setEditor({ isGuidedUprightActive: false, uprightGuides: [], uprightMode: 'off' });
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      sectionVisibility: { ...prev.sectionVisibility, geometry: true },
      transformProjection: INITIAL_ADJUSTMENTS.transformProjection ?? 0,
      transformVertical: INITIAL_ADJUSTMENTS.transformVertical ?? 0,
      transformHorizontal: INITIAL_ADJUSTMENTS.transformHorizontal ?? 0,
      transformRotate: INITIAL_ADJUSTMENTS.transformRotate ?? 0,
      transformAspect: INITIAL_ADJUSTMENTS.transformAspect ?? 0,
      transformScale: INITIAL_ADJUSTMENTS.transformScale ?? 100,
      transformXOffset: INITIAL_ADJUSTMENTS.transformXOffset ?? 0,
      transformYOffset: INITIAL_ADJUSTMENTS.transformYOffset ?? 0,
    }));
  }, [setAdjustments, setEditor]);

  const handleManualGeometryChange = useCallback(() => {
    uprightRequestRef.current += 1;
    lastSolvedGuideCountRef.current = 0;
    setEditor({ isGuidedUprightActive: false, uprightGuides: [], uprightMode: 'off' });
  }, [setEditor]);

  const handleGeometryDragStateChange = useCallback(
    (isDragging: boolean) => setEditor({ isSliderDragging: isDragging }),
    [setEditor],
  );

  const updateConstrainCrop = useCallback(
    (nextConstrainCrop: boolean) => {
      setAdjustments((prev: Adjustments) => {
        if (!selectedImage?.width || !selectedImage?.height) {
          return { ...prev, constrainCrop: nextConstrainCrop };
        }

        const nextCrop = resolveCropForConstraintChange(
          selectedImage.width,
          selectedImage.height,
          prev.orientationSteps ?? 0,
          prev.aspectRatio,
          prev.rotation ?? 0,
          prev.crop,
          nextConstrainCrop,
          prev,
        );
        return { ...prev, constrainCrop: nextConstrainCrop, crop: nextCrop };
      });
    },
    [selectedImage, setAdjustments],
  );

  const nudgeCrop = useCallback(
    (deltaX: number, deltaY: number) => {
      if (!selectedImage?.width || !selectedImage?.height) return;

      setAdjustments((prev: Adjustments) => {
        if (!prev.crop?.width || !prev.crop?.height) return prev;

        const isSwapped = prev.orientationSteps === 1 || prev.orientationSteps === 3;
        const imageWidth = isSwapped ? selectedImage.height : selectedImage.width;
        const imageHeight = isSwapped ? selectedImage.width : selectedImage.height;
        const sourceCrop =
          prev.crop.unit === '%'
            ? {
                unit: 'px' as const,
                x: (prev.crop.x / 100) * imageWidth,
                y: (prev.crop.y / 100) * imageHeight,
                width: (prev.crop.width / 100) * imageWidth,
                height: (prev.crop.height / 100) * imageHeight,
              }
            : { ...prev.crop, unit: 'px' as const };
        const desired = {
          ...sourceCrop,
          unit: 'px' as const,
          x: Math.min(imageWidth - sourceCrop.width, Math.max(0, sourceCrop.x + deltaX)),
          y: Math.min(imageHeight - sourceCrop.height, Math.max(0, sourceCrop.y + deltaY)),
        };

        if (
          isCropWithinBounds(desired, imageWidth, imageHeight, prev.rotation || 0, prev.constrainCrop ?? false, prev)
        ) {
          return { ...prev, crop: desired };
        }

        let low = 0;
        let high = 1;
        let best = sourceCrop;
        for (let index = 0; index < 12; index += 1) {
          const amount = (low + high) / 2;
          const candidate = {
            ...sourceCrop,
            unit: 'px' as const,
            x: sourceCrop.x + (desired.x - sourceCrop.x) * amount,
            y: sourceCrop.y + (desired.y - sourceCrop.y) * amount,
          };
          if (
            isCropWithinBounds(
              candidate,
              imageWidth,
              imageHeight,
              prev.rotation || 0,
              prev.constrainCrop ?? false,
              prev,
            )
          ) {
            best = candidate;
            low = amount;
          } else {
            high = amount;
          }
        }

        const rounded = { ...best, x: Math.round(best.x), y: Math.round(best.y) };
        if (rounded.x === sourceCrop.x && rounded.y === sourceCrop.y) return prev;
        if (!isCropWithinBounds(rounded, imageWidth, imageHeight, prev.rotation || 0, prev.constrainCrop, prev))
          return prev;
        return { ...prev, crop: rounded };
      });
    },
    [selectedImage, setAdjustments],
  );

  const getOrientationTooltip = () => {
    if (isOrientationToggleDisabled) {
      return t('editor.crop.tooltips.switchOrientation');
    }
    return orientation === Orientation.Vertical
      ? t('editor.crop.tooltips.switchToLandscape')
      : t('editor.crop.tooltips.switchToPortrait');
  };

  const handleDragStateChange = useCallback(
    (isDragging: boolean) => {
      setEditor({ isSliderDragging: isDragging });
      if (isDragging) {
        setIsRotationActive(true);
        setEditor({ isRotationActive: true });
      } else {
        setIsRotationActive(false);
        setEditor({ isRotationActive: false });
        if (localRotationRef.current !== null) {
          const finalRot = localRotationRef.current;
          updateLocalRotation(null);
          setAdjustments((prev: Adjustments) => ({ ...prev, rotation: finalRot }));
        }
      }
    },
    [setEditor, updateLocalRotation, setAdjustments],
  );

  const handleFinishCrop = useCallback(() => {
    uprightRequestRef.current += 1;
    autoStraightenRequestRef.current += 1;
    const finalRotation = localRotationRef.current;
    if (finalRotation !== null) setAdjustments({ rotation: finalRotation });
    updateLocalRotation(null);
    setEditor({
      isGuidedUprightActive: false,
      isStraightenActive: false,
      uprightGuides: [],
      uprightMode: uprightMode === 'guided' ? 'off' : uprightMode,
    });
    setRightPanel(Panel.Adjustments);
  }, [setAdjustments, setEditor, setRightPanel, updateLocalRotation, uprightMode]);

  const handleCancelCrop = useCallback(() => {
    uprightRequestRef.current += 1;
    autoStraightenRequestRef.current += 1;
    updateLocalRotation(null);
    finishCropEdit(false);
    setEditor({
      isGuidedUprightActive: false,
      isStraightenActive: false,
      uprightGuides: [],
      uprightMode: 'off',
    });
    setRightPanel(Panel.Adjustments);
  }, [finishCropEdit, setEditor, setRightPanel, updateLocalRotation]);

  const handleCropEscape = useCallback(() => {
    if (isCropResultPreview) {
      setUI({ cropResultPreviewPath: null });
      requestAnimationFrame(focusCropCanvas);
      return;
    }
    if (useEditorStore.getState().isStraightenActive) {
      setEditor({ isStraightenActive: false });
      return;
    }
    if (isGuidedUprightActive) {
      exitGuidedUpright();
      return;
    }
    handleCancelCrop();
  }, [exitGuidedUpright, handleCancelCrop, isCropResultPreview, isGuidedUprightActive, setEditor, setUI]);

  useEffect(() => {
    setCustomEscapeHandler(handleCropEscape);
    return () => setCustomEscapeHandler(null);
  }, [handleCropEscape, setCustomEscapeHandler]);

  useEffect(() => {
    const canHandleCropShortcut = (event: KeyboardEvent) => {
      const { activeView, isEditorExportDialogOpen } = useUIStore.getState();
      return activeView === 'editor' && !isEditorExportDialogOpen && !shouldIgnoreShortcutEvent(event);
    };

    const nudgeWithArrowKey = (event: KeyboardEvent, [dx, dy]: [number, number]) => {
      event.preventDefault();
      const { isStraightenActive, isGuidedUprightActive } = useEditorStore.getState();
      if (isStraightenActive || isGuidedUprightActive) return;
      const distance = event.shiftKey ? 10 : 1;
      nudgeCrop(dx * distance, dy * distance);
    };

    const handleCropSelectionKeyDown = (event: KeyboardEvent) => {
      const target = event.target;
      const direction = CROP_NUDGE_DIRECTIONS.get(event.key);
      if (!direction || event.altKey || event.metaKey || event.ctrlKey) return;
      if (!(target instanceof Element) || !target.matches('.ReactCrop__crop-selection')) return;
      if (!canHandleCropShortcut(event)) return;

      // ReactCrop moves the selection in rendered pixels. Keep the frame in source-image pixels,
      // while preserving ReactCrop's keyboard resizing when a handle has focus.
      event.stopPropagation();
      nudgeWithArrowKey(event, direction);
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (!canHandleCropShortcut(event)) return;

      const target = event.target instanceof Element ? event.target : document.activeElement;
      if (target?.closest('dialog, [role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')) return;
      const direction = CROP_NUDGE_DIRECTIONS.get(event.key);
      if (event.repeat && !direction) return;
      if ((direction || event.key === 'Enter') && target?.closest('[tabindex], button, a[href], summary')) {
        if (!target.matches('[data-crop-canvas]') && !target.closest('.ReactCrop')) return;
      }

      const hasCommandModifier = event.metaKey || event.ctrlKey;

      if (hasCommandModifier && event.altKey && event.code === 'KeyR') {
        event.preventDefault();
        handleResetCrop();
        return;
      }
      if (hasCommandModifier) return;

      if (event.altKey && event.code === 'KeyV') {
        event.preventDefault();
        setCropGuide(getNextCropGuide(cropGuideMode));
        return;
      }
      if (event.shiftKey && !event.altKey && event.code === 'KeyV') {
        if (ROTATABLE_CROP_GUIDES.has(cropGuideMode)) {
          event.preventDefault();
          const orientationCount = getCropGuideOrientationCount(cropGuideMode);
          rotateCropGuide((current) => (current + 1) % orientationCount);
        }
        return;
      }
      if (event.altKey && event.code === 'KeyA') {
        event.preventDefault();
        handleAspectConstraintToggle();
        return;
      }
      if (!event.altKey && !event.shiftKey && event.code === 'KeyX') {
        event.preventDefault();
        handleOrientationToggle();
        return;
      }
      if (!event.altKey && direction) {
        nudgeWithArrowKey(event, direction);
        return;
      }
      if (event.key === 'Enter' && !event.altKey && !event.shiftKey) {
        event.preventDefault();
        handleFinishCrop();
      }
    };

    window.addEventListener('keydown', handleCropSelectionKeyDown, true);
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleCropSelectionKeyDown, true);
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [
    cropGuideMode,
    handleAspectConstraintToggle,
    handleFinishCrop,
    handleOrientationToggle,
    handleResetCrop,
    nudgeCrop,
    rotateCropGuide,
    setCropGuide,
  ]);

  return (
    <div className="crop-panel ui-panel-root">
      <div className="ui-panel-header">
        <Text variant={TextVariants.heading}>{t('editor.crop.title')}</Text>
        <Button
          aria-label={t('editor.crop.resetTooltip')}
          data-tooltip={t('editor.crop.resetTooltip')}
          onClick={handleResetCrop}
          size="sm"
          type="button"
          variant="secondary"
        >
          {t('adjustments.basic.reset')}
        </Button>
      </div>

      <div className="crop-panel-scroll grow overflow-y-auto">
        {selectedImage ? (
          <>
            <section className="crop-tool-section">
              <div className="crop-field">
                <label className="crop-field-label" htmlFor="crop-aspect-preset">
                  {t('editor.crop.aspectRatioHeading')}
                </label>
                <div className="crop-aspect-controls">
                  <Dropdown
                    ariaLabel={t('editor.crop.aspectRatioHeading')}
                    className="min-w-0"
                    focusOptionsOnOpen
                    id="crop-aspect-preset"
                    listClassName="crop-ratio-list"
                    onChange={handlePresetChange}
                    options={ratioOptions}
                    triggerClassName="crop-select"
                    value={displayPresetId}
                  />
                  <button
                    aria-label={getOrientationTooltip()}
                    className="crop-icon-button"
                    data-tooltip={getOrientationTooltip()}
                    disabled={isOrientationToggleDisabled}
                    onClick={handleOrientationToggle}
                    type="button"
                  >
                    {orientation === Orientation.Vertical ? (
                      <RectangleVertical aria-hidden="true" size={15} strokeWidth={1.8} />
                    ) : (
                      <RectangleHorizontal aria-hidden="true" size={15} strokeWidth={1.8} />
                    )}
                  </button>
                  <button
                    aria-label={
                      isAspectConstrained
                        ? t('editor.crop.tooltips.unconstrainAspect')
                        : t('editor.crop.tooltips.constrainAspect')
                    }
                    aria-pressed={isAspectConstrained}
                    className={clsx('crop-icon-button', isAspectConstrained && 'is-active')}
                    data-tooltip={
                      isAspectConstrained
                        ? t('editor.crop.tooltips.unconstrainAspect')
                        : t('editor.crop.tooltips.constrainAspect')
                    }
                    onClick={handleAspectConstraintToggle}
                    type="button"
                  >
                    {isAspectConstrained ? (
                      <Lock aria-hidden="true" size={14} strokeWidth={1.8} />
                    ) : (
                      <LockOpen aria-hidden="true" size={14} strokeWidth={1.8} />
                    )}
                  </button>
                </div>
              </div>

              {isCustomActive && (
                <div
                  className="crop-custom-inputs"
                  onBlur={(event) => {
                    if (!event.currentTarget.contains(event.relatedTarget)) handleApplyCustomRatio();
                  }}
                >
                  <input
                    aria-label={t('editor.crop.custom.wTooltip')}
                    className="crop-number-input"
                    data-tooltip={t('editor.crop.custom.wTooltip')}
                    min="0"
                    name="customW"
                    onChange={handleCustomInputChange}
                    onFocus={handleCustomInputFocus}
                    onKeyDown={handleCustomInputKeyDown}
                    placeholder={t('editor.crop.custom.wPlaceholder')}
                    ref={customWidthRef}
                    type="number"
                    value={customW}
                  />
                  <X aria-hidden="true" className="shrink-0 text-text-secondary" size={12} />
                  <input
                    aria-label={t('editor.crop.custom.hTooltip')}
                    className="crop-number-input"
                    data-tooltip={t('editor.crop.custom.hTooltip')}
                    min="0"
                    name="customH"
                    onChange={handleCustomInputChange}
                    onFocus={handleCustomInputFocus}
                    onKeyDown={handleCustomInputKeyDown}
                    placeholder={t('editor.crop.custom.hPlaceholder')}
                    type="number"
                    value={customH}
                  />
                </div>
              )}
              <div className="crop-view-actions">
                <button
                  aria-haspopup="menu"
                  className="crop-inline-tool"
                  data-crop-guide-trigger
                  onClick={(event) => {
                    const trigger = event.currentTarget;
                    const { left, bottom } = trigger.getBoundingClientRect();
                    showCropGuideMenu(left, bottom + 4, trigger);
                  }}
                  type="button"
                >
                  <Grid2X2 aria-hidden="true" size={13} strokeWidth={1.8} />
                  <span>{t('editor.crop.tooltips.compositionOverlay')}</span>
                </button>
                <button
                  aria-label={t('editor.crop.previewResult')}
                  aria-pressed={isCropResultPreview}
                  className={clsx('crop-inline-tool', isCropResultPreview && 'is-active')}
                  disabled={
                    !isCropResultPreview &&
                    (!selectedImage.isReady ||
                      !uncroppedAdjustedPreviewUrl ||
                      isStraightenActive ||
                      isGuidedUprightActive)
                  }
                  onClick={() => {
                    setUI({ cropResultPreviewPath: isCropResultPreview ? null : selectedImage.path });
                    if (isCropResultPreview) requestAnimationFrame(focusCropCanvas);
                  }}
                  type="button"
                >
                  <Eye aria-hidden="true" size={13} strokeWidth={1.8} />
                  <span>{t(isCropResultPreview ? 'editor.crop.backToCrop' : 'editor.crop.previewResult')}</span>
                </button>
                <button
                  aria-busy={isSyncing}
                  aria-haspopup="menu"
                  className="crop-inline-tool"
                  data-tooltip={otherPhotosSelected ? undefined : t('editor.crop.syncSelectMore')}
                  disabled={!selectedImage.isReady || !otherPhotosSelected || isSyncing}
                  onClick={(event) => {
                    const trigger = event.currentTarget;
                    const { left, bottom } = trigger.getBoundingClientRect();
                    showContextMenu(
                      left,
                      bottom + 4,
                      [
                        { label: t('editor.crop.syncRatioOnly'), onClick: () => void syncCrop('ratio') },
                        { label: t('editor.crop.syncFrame'), onClick: () => void syncCrop('frame') },
                      ],
                      trigger,
                      { ariaLabel: t('editor.crop.syncCrop'), compact: true },
                    );
                  }}
                  type="button"
                >
                  {isSyncing ? (
                    <Loader2 aria-hidden="true" className="animate-spin" size={13} />
                  ) : (
                    <Copy aria-hidden="true" size={13} strokeWidth={1.8} />
                  )}
                  <span>{t('editor.crop.syncCrop')}</span>
                </button>
              </div>
            </section>

            <section className="crop-tool-section">
              <Slider
                defaultValue={0}
                displayDecimals={1}
                label={t('editor.crop.angleLabel')}
                max={45}
                min={-45}
                onChange={handleFineRotationChange}
                onDragStateChange={handleDragStateChange}
                step={0.1}
                suffix="°"
                value={displayRotation}
              />

              <div className="crop-straighten-row">
                <div className="crop-inline-tool-group">
                  <button
                    aria-label={t('editor.crop.autoStraighten')}
                    className="crop-inline-tool"
                    data-tooltip={t('editor.crop.autoStraightenTooltip')}
                    disabled={isAutoStraightening}
                    onClick={handleAutoStraighten}
                    type="button"
                  >
                    {isAutoStraightening ? (
                      <Loader2 aria-hidden="true" className="animate-spin" size={14} strokeWidth={1.8} />
                    ) : (
                      <Sparkles aria-hidden="true" size={14} strokeWidth={1.8} />
                    )}
                    <span>{t('editor.crop.autoStraighten')}</span>
                  </button>
                  <button
                    aria-label={t('editor.crop.tooltips.straighten')}
                    aria-pressed={isStraightenActive}
                    className={clsx('crop-inline-tool', isStraightenActive && 'is-active')}
                    data-tooltip={t('editor.crop.tooltips.straighten')}
                    onClick={toggleStraighten}
                    type="button"
                  >
                    <Ruler aria-hidden="true" size={14} strokeWidth={1.8} />
                    <span>{t('editor.crop.tooltips.straighten')}</span>
                  </button>
                </div>
                <button
                  aria-label={t('editor.crop.tooltips.resetFineRotation')}
                  className="crop-icon-button"
                  data-tooltip={t('editor.crop.tooltips.resetFineRotation')}
                  disabled={displayRotation === 0}
                  onClick={resetFineRotation}
                  type="button"
                >
                  <RotateCcw aria-hidden="true" size={14} strokeWidth={1.8} />
                </button>
              </div>
            </section>

            <section className="crop-tool-section">
              <h3 className="crop-section-heading" id="crop-orientation-heading">
                {t('editor.crop.orientationHeading')}
              </h3>
              <div aria-labelledby="crop-orientation-heading" className="crop-action-strip" role="group">
                <button
                  aria-label={t('editor.crop.tooltips.rotateLeft')}
                  className="crop-action-button"
                  data-tooltip={t('editor.crop.tooltips.rotateLeft')}
                  onClick={() => handleStepRotate(-90)}
                  type="button"
                >
                  <RotateCcw aria-hidden="true" size={17} strokeWidth={1.8} />
                </button>
                <button
                  aria-label={t('editor.crop.tooltips.rotateRight')}
                  className="crop-action-button"
                  data-tooltip={t('editor.crop.tooltips.rotateRight')}
                  onClick={() => handleStepRotate(90)}
                  type="button"
                >
                  <RotateCw aria-hidden="true" size={17} strokeWidth={1.8} />
                </button>
                <button
                  aria-label={t('editor.crop.tooltips.flipHoriz')}
                  aria-pressed={flipHorizontal}
                  className={clsx('crop-action-button', flipHorizontal && 'is-active')}
                  data-tooltip={t('editor.crop.tooltips.flipHoriz')}
                  onClick={() =>
                    setAdjustments((prev: Adjustments) => ({
                      ...prev,
                      flipHorizontal: !prev.flipHorizontal,
                    }))
                  }
                  type="button"
                >
                  <FlipHorizontal aria-hidden="true" size={17} strokeWidth={1.8} />
                </button>
                <button
                  aria-label={t('editor.crop.tooltips.flipVert')}
                  aria-pressed={flipVertical}
                  className={clsx('crop-action-button', flipVertical && 'is-active')}
                  data-tooltip={t('editor.crop.tooltips.flipVert')}
                  onClick={() => setAdjustments((prev: Adjustments) => ({ ...prev, flipVertical: !prev.flipVertical }))}
                  type="button"
                >
                  <FlipVertical aria-hidden="true" size={17} strokeWidth={1.8} />
                </button>
              </div>
            </section>

            <section className="crop-tool-section crop-geometry-section">
              <div className="crop-collapsible-heading">
                <button
                  aria-controls="crop-geometry-content"
                  aria-expanded={isGeometryExpanded}
                  className="crop-collapsible-trigger"
                  onClick={() => setIsGeometryExpanded((expanded) => !expanded)}
                  type="button"
                >
                  <ChevronRight
                    aria-hidden="true"
                    className={clsx('crop-collapsible-chevron', isGeometryExpanded && 'is-expanded')}
                    size={14}
                    strokeWidth={2}
                  />
                  <span>{t('editor.crop.geometryHeading')}</span>
                  {isCropPreviewUpdating && (
                    <Loader2 aria-hidden="true" className="animate-spin" size={12} strokeWidth={1.8} />
                  )}
                </button>
                <button
                  aria-label={t('modals.transform.resetTooltip')}
                  className="crop-icon-button"
                  data-tooltip={t('modals.transform.resetTooltip')}
                  disabled={!hasGeometryAdjustments}
                  onClick={resetGeometry}
                  type="button"
                >
                  <RotateCcw aria-hidden="true" size={14} strokeWidth={1.8} />
                </button>
              </div>
              <div
                aria-hidden={!isGeometryExpanded}
                className={clsx('crop-collapsible-content', isGeometryExpanded && 'is-expanded')}
                id="crop-geometry-content"
                inert={!isGeometryExpanded}
              >
                <div>
                  <div className="crop-upright-block">
                    <div className="crop-upright-heading">
                      <span>{t('editor.crop.uprightHeading')}</span>
                      {isAnalyzingUpright && (
                        <Loader2 aria-hidden="true" className="animate-spin" size={13} strokeWidth={1.8} />
                      )}
                    </div>
                    <div aria-label={t('editor.crop.uprightHeading')} className="crop-upright-modes" role="radiogroup">
                      {(['off', 'auto', 'level', 'vertical', 'full', 'guided'] as const).map((mode) => {
                        const glyphs: Record<UprightMode, string> = {
                          off: '×',
                          auto: 'A',
                          level: '—',
                          vertical: '‖',
                          full: '▣',
                          guided: '⌁',
                        };
                        return (
                          <button
                            aria-checked={uprightMode === mode}
                            className={clsx('crop-upright-mode', uprightMode === mode && 'is-active')}
                            data-tooltip={t(`editor.crop.upright.${mode}Tooltip`)}
                            disabled={isAnalyzingUpright}
                            key={mode}
                            onClick={() => void handleUprightMode(mode)}
                            role="radio"
                            type="button"
                          >
                            <span aria-hidden="true" className="crop-upright-glyph">
                              {glyphs[mode]}
                            </span>
                            <span>{t(`editor.crop.upright.${mode}`)}</span>
                          </button>
                        );
                      })}
                    </div>
                    {isGuidedUprightActive && (
                      <div className="crop-upright-guided-status" role="status">
                        <span>
                          {t('editor.crop.upright.guidedTooltip')} · {uprightGuides.length}/4
                        </span>
                        <button
                          className="ui-inline-action"
                          disabled={uprightGuides.length === 0}
                          onClick={clearGuidedUpright}
                          type="button"
                        >
                          {t('adjustments.basic.reset')}
                        </button>
                      </div>
                    )}
                  </div>
                  <GeometryPanel
                    adjustments={adjustments}
                    compact
                    onDragStateChange={handleGeometryDragStateChange}
                    onTransformChange={handleManualGeometryChange}
                    setAdjustments={setAdjustments}
                  />
                </div>
              </div>
              <div className="crop-constraint-row">
                <label className="crop-checkbox-label" data-tooltip={t('editor.crop.constrainEnabledHint')}>
                  <input
                    aria-describedby="crop-constraint-hint"
                    checked={constrainCrop}
                    onChange={(event) => updateConstrainCrop(event.target.checked)}
                    type="checkbox"
                  />
                  <span>{t('editor.crop.constrainToImage')}</span>
                </label>
                <span className="sr-only" id="crop-constraint-hint">
                  {t('editor.crop.constrainEnabledHint')}
                </span>
                <button
                  className="crop-inline-tool crop-trim-action"
                  data-tooltip={t('editor.crop.trimTransparentTooltip')}
                  disabled={!selectedImage.width || !selectedImage.height}
                  onClick={() => updateConstrainCrop(true)}
                  type="button"
                >
                  {t('editor.crop.trimTransparent')}
                </button>
              </div>
            </section>
          </>
        ) : (
          <div className="flex h-full items-center justify-center px-5">
            <Text
              className="text-center"
              color={TextColors.secondary}
              variant={TextVariants.heading}
              weight={TextWeights.normal}
            >
              {t('editor.ai.noImageSelected')}
            </Text>
          </div>
        )}
      </div>
      {selectedImage && (
        <div className="crop-panel-footer">
          {cropDimensionsLabel && (
            <output aria-live="off" className="crop-dimensions" title={t('editor.crop.outputDimensionsTooltip')}>
              {cropDimensionsLabel}
            </output>
          )}
          <div className="crop-session-actions">
            <button className="crop-session-button" onClick={handleCancelCrop} type="button">
              {t('contextMenus.editor.cancel')}
            </button>
            <button className="crop-session-button is-primary" onClick={handleFinishCrop} type="button">
              {t('editor.externalEdit.done')}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
