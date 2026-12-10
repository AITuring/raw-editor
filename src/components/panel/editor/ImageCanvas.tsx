import { useState, useEffect, useRef, useCallback, memo, useMemo } from 'react';
import ReactCrop from 'react-image-crop';
import 'react-image-crop/dist/ReactCrop.css';
import clsx from 'clsx';
import { Stage, Layer, Line, Group, Circle, Rect, Text } from 'react-konva';
import { Check } from 'lucide-react';
import { Adjustments, AiPatch, Coord, MaskContainer } from '../../../utils/adjustments';
import {
  MASK_ICON_MAP,
  Mask,
  SubMask,
  ToolType,
  isManualCleanup,
  isSampledCleanup,
  isStrokeCleanup,
} from '../right/Masks';
import { RenderSize } from '../../../hooks/useImageRenderSize';
import { useOsPlatform } from '../../../hooks/useOsPlatform';
import { useTranslation } from 'react-i18next';
import { CROP_GUIDE_MODES, CROP_GUIDE_TRANSLATION_KEYS, type CropGuideMode } from '../../../types/crop';
import { classifyUprightGuide } from '../../../utils/upright';
import CropGuideOverlay from './overlays/CropGuideOverlay';
import { BASIC_MODE } from '../../../basic/runtime';
import type { CursorPreview, DrawnLine, ImageCanvasProps } from './ImageCanvas/types';
import { getEdgeFadeStyle } from './ImageCanvas/edgeFade';
import { useUIStore } from '../../../store/useUIStore';
import { Panel } from '../../ui/AppProperties';
import { useEditorStore } from '../../../store/useEditorStore';
import { prepareSamplerCanvas, sampleColorAtNormalized } from '../../../utils/colorSampler';
import { generateVisualizeSpotsUrl, sampleDepthAtNormalized } from '../../../utils/spotVisualizer';
import { MaskOverlay } from './ImageCanvas/MaskOverlay';

const ImageCanvas = memo(
  ({
    appSettings,
    activeAiPatchContainerId,
    activeAiSubMaskId,
    activeMaskContainerId,
    activeMaskId,
    adjustments,
    brushSettings,
    crop,
    finalPreviewUrl,
    handleCropComplete,
    imageRenderSize,
    interactivePatch,
    isAiEditing,
    isCropping,
    isMaskControlHovered,
    isMasking,
    isGuidedUprightActive,
    isSliderDragging,
    isStraightenActive,
    isRotationActive,
    maskOverlayUrl,
    onGenerateAiMask,
    onLiveMaskPreview,
    onManualCleanup,
    onStrokeCleanup,
    onQuickErase,
    onSelectAiSubMask,
    onSelectMask,
    onSelectAiPatchContainer,
    onSelectMaskContainer,
    onStraighten,
    onUprightGuideAdd,
    selectedImage,
    setCrop,
    setIsMaskHovered,
    setIsMaskTouchInteracting,
    showOriginal,
    transformedOriginalUrl,
    uncroppedAdjustedPreviewUrl,
    updateSubMask,
    isWbPickerActive = false,
    onWbPicked,
    setAdjustments,
    cropGuideMode,
    cropGuideRotation,
    uprightGuides,
    onCropGuideChange,
    cursorStyle,
    isMaxZoom,
    liveRotation,
    renderPreviewExternally = false,
    transformState,
    hasRenderedFirstFrame,
  }: ImageCanvasProps) => {
    const [decodedCropPreview, setDecodedCropPreview] = useState(false);
    const isCropViewVisible = isCropping && decodedCropPreview;
    const cropImageRef = useRef<HTMLImageElement>(null);
    const [displayedMaskUrl, setDisplayedMaskUrl] = useState<string | null>(null);
    const [originalLoaded, setOriginalLoaded] = useState<boolean>(false);
    const [localInitialDrawParams, setLocalInitialDrawParams] = useState<any>(null);
    const [isMaskInteractionActive, setIsMaskInteractionActive] = useState(false);
    const [hoveredMarkerId, setHoveredMarkerId] = useState<string | null>(null);
    const isDrawing = useRef(false);
    const drawingStageRef = useRef<any>(null);
    const dragStartPointer = useRef<Coord | null>(null);
    const lastBrushPoint = useRef<Coord | null>(null);
    const currentLine = useRef<DrawnLine | null>(null);
    const previewBoxRef = useRef<{ start: Coord; end: Coord } | null>(null);
    const [previewBox, setPreviewBox] = useState<{ start: Coord; end: Coord } | null>(null);
    const activeStrokeIndex = useRef<number | null>(null);

    const [cursorPreview, setCursorPreview] = useState<CursorPreview>({ x: 0, y: 0, visible: false });
    const [straightenLine, setStraightenLine] = useState<any>(null);
    const isStraightening = useRef(false);
    const [uprightGuideDraft, setUprightGuideDraft] = useState<{ start: Coord; end: Coord } | null>(null);
    const isDrawingUprightGuide = useRef(false);
    const [cropGuideMenu, setCropGuideMenu] = useState<{ x: number; y: number } | null>(null);
    const cropGuideMenuRef = useRef<HTMLDivElement>(null);

    const [displayState, setDisplayState] = useState({
      base: finalPreviewUrl || selectedImage.thumbnailUrl,
      fade: null as string | null,
    });
    const [isFadingIn, setIsFadingIn] = useState(false);
    const prevImageIdentityRef = useRef(selectedImage.thumbnailUrl);

    const baseTool = brushSettings?.tool ?? ToolType.Brush;
    const [isAltPressed, setIsAltPressed] = useState(false);
    const [isCtrlPressed, setIsCtrlPressed] = useState(false);
    const retainedPatchRef = useRef<typeof interactivePatch>(null);

    const isWgpuActive =
      !BASIC_MODE && appSettings?.useWgpuRenderer !== false && selectedImage?.isReady && hasRenderedFirstFrame;
    const { t } = useTranslation();
    const osPlatform = useOsPlatform();
    const modifierKey = osPlatform === 'macos' ? 'Cmd' : 'Ctrl';
    const cropGuideCycleShortcut = osPlatform === 'macos' ? '⌥V' : 'Alt+V';
    const cropGuideRotateShortcut = osPlatform === 'macos' ? '⇧V' : 'Shift+V';
    const cropGuideOptions = useMemo<Array<{ id: CropGuideMode; label: string }>>(
      () =>
        [...CROP_GUIDE_MODES, 'none'].map((mode) => ({
          id: mode as CropGuideMode,
          label: t(`editor.crop.overlays.${CROP_GUIDE_TRANSLATION_KEYS[mode as CropGuideMode]}.name`),
        })),
      [t],
    );

    useEffect(() => {
      if (!cropGuideMenu) return;

      const handlePointerDown = (event: PointerEvent) => {
        if (!cropGuideMenuRef.current?.contains(event.target as Node)) {
          setCropGuideMenu(null);
        }
      };
      const handleKeyDown = (event: KeyboardEvent) => {
        if (event.key === 'Escape') setCropGuideMenu(null);
      };

      document.addEventListener('pointerdown', handlePointerDown);
      window.addEventListener('keydown', handleKeyDown);
      return () => {
        document.removeEventListener('pointerdown', handlePointerDown);
        window.removeEventListener('keydown', handleKeyDown);
      };
    }, [cropGuideMenu]);

    useEffect(() => {
      if (!isCropping) setCropGuideMenu(null);
    }, [isCropping]);

    const handleCropContextMenu = useCallback(
      (event: React.MouseEvent<HTMLDivElement>) => {
        if (!onCropGuideChange || isStraightenActive || isGuidedUprightActive) return;

        event.preventDefault();
        event.stopPropagation();
        const bounds = event.currentTarget.getBoundingClientRect();
        const menuWidth = 190;
        const menuHeight = 284;
        const requestedX = event.clientX - bounds.left;
        const requestedY = event.clientY - bounds.top;

        setCropGuideMenu({
          x: Math.max(6, Math.min(requestedX, bounds.width - menuWidth - 6)),
          y: Math.max(6, Math.min(requestedY, bounds.height - menuHeight - 6)),
        });
      },
      [isGuidedUprightActive, isStraightenActive, onCropGuideChange],
    );

    const manualCleanupStateRef = useRef({
      inFlight: false,
      pending: false,
      activeId: null as string | null,
      sourceX: 0,
      sourceY: 0,
    });

    const triggerManualCleanup = useCallback(
      async (activeId: string, sourceX: number, sourceY: number) => {
        if (!onManualCleanup) return;

        if (manualCleanupStateRef.current.inFlight) {
          manualCleanupStateRef.current.pending = true;
          manualCleanupStateRef.current.activeId = activeId;
          manualCleanupStateRef.current.sourceX = sourceX;
          manualCleanupStateRef.current.sourceY = sourceY;
          return;
        }

        manualCleanupStateRef.current.inFlight = true;
        manualCleanupStateRef.current.pending = false;

        try {
          await onManualCleanup(activeId, sourceX, sourceY);
        } finally {
          manualCleanupStateRef.current.inFlight = false;
          if (manualCleanupStateRef.current.pending && manualCleanupStateRef.current.activeId) {
            triggerManualCleanup(
              manualCleanupStateRef.current.activeId,
              manualCleanupStateRef.current.sourceX,
              manualCleanupStateRef.current.sourceY,
            );
          }
        }
      },
      [onManualCleanup],
    );

    const paddingX = imageRenderSize.width * 0.5;
    const paddingY = imageRenderSize.height * 0.5;

    const stageLeft = imageRenderSize.offsetX - paddingX;
    const stageTop = imageRenderSize.offsetY - paddingY;
    const stageWidth = imageRenderSize.width > 0 ? imageRenderSize.width + paddingX * 2 : 0;
    const stageHeight = imageRenderSize.height > 0 ? imageRenderSize.height + paddingY * 2 : 0;

    const groupOffsetX = paddingX;
    const groupOffsetY = paddingY;

    const [settledScale, setSettledScale] = useState(transformState.scale);
    useEffect(() => {
      const timer = setTimeout(() => {
        setSettledScale(transformState.scale);
      }, 150);
      return () => clearTimeout(timer);
    }, [transformState.scale]);

    const maxDimension = Math.max(stageWidth, stageHeight, 1);
    const maxSafeScale = Math.max(1, Math.min(settledScale, 4092 / maxDimension));

    const getCanvasPointer = useCallback(
      (stage: any) => {
        const pos = stage.getPointerPosition();
        if (!pos) return null;
        return {
          x: pos.x / maxSafeScale - groupOffsetX,
          y: pos.y / maxSafeScale - groupOffsetY,
        };
      },
      [groupOffsetX, groupOffsetY, maxSafeScale],
    );

    useEffect(() => {
      if (renderPreviewExternally) return;
      if (interactivePatch) {
        retainedPatchRef.current = interactivePatch;
      }
    }, [interactivePatch, renderPreviewExternally]);

    useEffect(() => {
      if (renderPreviewExternally) return;
      const newSrc = finalPreviewUrl || selectedImage.thumbnailUrl;
      const isNewImage = prevImageIdentityRef.current !== selectedImage.thumbnailUrl;

      if (isNewImage) {
        prevImageIdentityRef.current = selectedImage.thumbnailUrl;
        setDisplayState({ base: newSrc, fade: null });
        setIsFadingIn(false);
        return;
      }

      if (isSliderDragging) {
        setDisplayState({ base: newSrc, fade: null });
        setIsFadingIn(false);
      } else {
        if (displayState.base !== newSrc && displayState.base) {
          setDisplayState((prev) => ({ base: prev.base, fade: newSrc }));
          setIsFadingIn(false);

          let frame2: number;

          const frame1 = requestAnimationFrame(() => {
            frame2 = requestAnimationFrame(() => {
              setIsFadingIn(true);
            });
          });

          const timer = setTimeout(() => {
            setDisplayState({ base: newSrc, fade: null });
            setIsFadingIn(false);
          }, 150);

          return () => {
            cancelAnimationFrame(frame1);
            cancelAnimationFrame(frame2);
            clearTimeout(timer);
          };
        } else {
          setDisplayState({ base: newSrc, fade: null });
          setIsFadingIn(false);
        }
      }
    }, [finalPreviewUrl, selectedImage.thumbnailUrl, isSliderDragging, renderPreviewExternally]);

    useEffect(() => {
      const handleKeyDown = (e: KeyboardEvent) => {
        if (e.key === 'Alt') {
          e.preventDefault();
          (window as any).altKeyDown = true;
          setIsAltPressed(true);
        }
        if (e.key === 'Control' || e.key === 'Meta') {
          (window as any).ctrlKeyDown = true;
          setIsCtrlPressed(true);
        }
      };
      const handleKeyUp = (e: KeyboardEvent) => {
        if (e.key === 'Alt') {
          e.preventDefault();
          (window as any).altKeyDown = false;
          setIsAltPressed(false);
        }
        if (e.key === 'Control' || e.key === 'Meta') {
          (window as any).ctrlKeyDown = false;
          setIsCtrlPressed(false);
        }
      };
      const handleBlur = () => {
        (window as any).altKeyDown = false;
        setIsAltPressed(false);
        (window as any).ctrlKeyDown = false;
        setIsCtrlPressed(false);
      };

      window.addEventListener('keydown', handleKeyDown);
      window.addEventListener('keyup', handleKeyUp);
      window.addEventListener('blur', handleBlur);

      return () => {
        window.removeEventListener('keydown', handleKeyDown);
        window.removeEventListener('keyup', handleKeyUp);
        window.removeEventListener('blur', handleBlur);
        (window as any).altKeyDown = false;
        (window as any).ctrlKeyDown = false;
      };
    }, []);

    const activeContainer = useMemo(() => {
      if (isMasking) {
        return adjustments.masks.find((c: MaskContainer) => c.id === activeMaskContainerId);
      }
      if (isAiEditing) {
        return adjustments.aiPatches.find((p: AiPatch) => p.id === activeAiPatchContainerId);
      }
      return null;
    }, [
      adjustments.masks,
      adjustments.aiPatches,
      activeMaskContainerId,
      activeAiPatchContainerId,
      isMasking,
      isAiEditing,
    ]);

    const activeSubMask = useMemo(() => {
      if (!activeContainer) {
        return null;
      }
      if (isMasking) {
        return activeContainer.subMasks.find((m: SubMask) => m.id === activeMaskId);
      }
      if (isAiEditing) {
        return activeContainer.subMasks.find((m: SubMask) => m.id === activeAiSubMaskId);
      }
      return null;
    }, [activeContainer, activeMaskId, activeAiSubMaskId, isMasking, isAiEditing]);

    const effectiveImageDimensions = useMemo(() => {
      const steps = adjustments.orientationSteps || 0;
      const w = selectedImage.width || 0;
      const h = selectedImage.height || 0;
      if (steps === 1 || steps === 3) {
        return { width: h, height: w };
      }
      return { width: w, height: h };
    }, [selectedImage.width, selectedImage.height, adjustments.orientationSteps]);

    const activeCrop = adjustments.crop;
    const isPercentCrop = activeCrop?.unit === '%';
    const cropX = activeCrop
      ? isPercentCrop
        ? (activeCrop.x / 100) * effectiveImageDimensions.width
        : activeCrop.x
      : 0;
    const cropY = activeCrop
      ? isPercentCrop
        ? (activeCrop.y / 100) * effectiveImageDimensions.height
        : activeCrop.y
      : 0;

    const effectiveZoomScale = transformState.scale > 0 ? transformState.scale : 1;
    const brushStageSize = (brushSettings?.size ?? 0) / effectiveZoomScale;
    const brushImageSpaceSize = brushStageSize / (imageRenderSize.scale || 1);

    const isBrushActive =
      (isMasking || isAiEditing) &&
      (activeSubMask?.type === Mask.Brush || activeSubMask?.type === Mask.Flow || isManualCleanup(activeSubMask?.type));
    const isManualCleanupActive = isAiEditing && isManualCleanup(activeSubMask?.type);
    const isSampledCleanupActive = isAiEditing && isSampledCleanup(activeSubMask?.type);
    const isStrokeCleanupActive = isAiEditing && isStrokeCleanup(activeSubMask?.type);
    const isReflectionActive = isAiEditing && activeSubMask?.type === Mask.ReduceReflection;
    const needsCleanupSample = isSampledCleanupActive || isReflectionActive;

    const isCloneOrHealActive = (isMasking || isAiEditing) && isSampledCleanup(activeSubMask?.type);

    const activeLineFlow = activeSubMask?.type === Mask.Flow ? (activeSubMask?.parameters?.flow ?? 10) : undefined;

    const brushCursorPreview = useMemo(() => {
      const radius = Math.max(0.1, brushStageSize / 2);
      const feather = Math.max(0, Math.min(1, (brushSettings?.feather ?? 0) / 100));
      const subMaskOpacity = Math.max(0, Math.min(1, (activeSubMask?.opacity ?? 100) / 100));
      const containerOpacity =
        activeContainer && 'opacity' in activeContainer && typeof activeContainer.opacity === 'number'
          ? Math.max(0, Math.min(1, activeContainer.opacity / 100))
          : 1;
      const flowOpacity =
        activeSubMask?.type === Mask.Flow ? Math.max(0, Math.min(1, (activeSubMask.parameters?.flow ?? 10) / 100)) : 1;
      const alpha = Math.max(0, Math.min(0.5, 0.5 * subMaskOpacity * containerOpacity * flowOpacity));

      const isEraser = isAltPressed ? baseTool !== ToolType.Eraser : baseTool === ToolType.Eraser;

      const strokeColor = isEraser
        ? (a: number) => `rgba(244, 63, 94, ${a.toFixed(3)})`
        : (a: number) => `rgba(14, 165, 233, ${a.toFixed(3)})`;

      if (feather <= 0.001) {
        return {
          fill: strokeColor(alpha),
          radius,
        };
      }

      const innerStop = 1 - feather;
      const colorStops: Array<number | string> = [0, strokeColor(alpha)];

      if (innerStop > 0.001) {
        colorStops.push(innerStop, strokeColor(alpha));
      }

      for (const t of [0.25, 0.5, 0.75, 1]) {
        const smoothstep = t * t * (3 - 2 * t);
        const intensity = 1 - smoothstep;
        colorStops.push(Math.min(1, innerStop + feather * t), strokeColor(alpha * intensity));
      }

      return {
        colorStops,
        radius,
      };
    }, [
      activeContainer,
      activeSubMask?.opacity,
      activeSubMask?.parameters?.flow,
      activeSubMask?.type,
      brushSettings?.feather,
      brushStageSize,
      baseTool,
      isAltPressed,
    ]);

    const isAiSubjectActive =
      (isMasking || isAiEditing) &&
      (activeSubMask?.type === Mask.AiSubject || activeSubMask?.type === Mask.QuickEraser);
    const isParametricActive =
      (isMasking || isAiEditing) && (activeSubMask?.type === Mask.Color || activeSubMask?.type === Mask.Luminance);
    const isInitialDrawing = (isMasking || isAiEditing) && activeSubMask?.parameters?.isInitialDraw === true;

    const isToolActive = isBrushActive || isAiSubjectActive || isInitialDrawing || isParametricActive;

    useEffect(() => {
      if (maskOverlayUrl && (isMasking || isAiEditing)) {
        setDisplayedMaskUrl(maskOverlayUrl);
      } else {
        setDisplayedMaskUrl(null);
      }
    }, [maskOverlayUrl, isMasking, isAiEditing]);

    useEffect(() => {
      if (isToolActive) {
        return;
      }
      isDrawing.current = false;
      drawingStageRef.current = null;
      dragStartPointer.current = null;
      currentLine.current = null;
      lastBrushPoint.current = null;
      setPreviewBox(null);
      previewBoxRef.current = null;
      setLocalInitialDrawParams(null);
    }, [isToolActive]);

    useEffect(() => {
      if (!isMasking && !isAiEditing) {
        setIsMaskInteractionActive(false);
      }
    }, [isMasking, isAiEditing]);

    useEffect(() => {
      const clearTouchInteraction = () => {
        setIsMaskTouchInteracting(false);
      };

      window.addEventListener('touchend', clearTouchInteraction);
      window.addEventListener('touchcancel', clearTouchInteraction);

      return () => {
        window.removeEventListener('touchend', clearTouchInteraction);
        window.removeEventListener('touchcancel', clearTouchInteraction);
      };
    }, [setIsMaskTouchInteracting]);

    const sortedSubMasks = useMemo(() => {
      if (!activeContainer) {
        return [];
      }
      const activeId = isMasking ? activeMaskId : activeAiSubMaskId;
      const selectedMask = activeContainer.subMasks.find((m: SubMask) => m.id === activeId);
      const otherMasks = activeContainer.subMasks.filter((m: SubMask) => m.id !== activeId);
      return selectedMask ? [...otherMasks, selectedMask] : activeContainer.subMasks;
    }, [activeContainer, activeMaskId, activeAiSubMaskId, isMasking, isAiEditing]);

    const cleanupMarkers = useMemo(() => {
      const markers: { id: string; containerId: string; type: Mask; cx: number; cy: number; isAi: boolean }[] = [];
      if (!adjustments.aiPatches && !adjustments.masks) return markers;

      const processContainers = (containers: any[], isAi: boolean) => {
        containers.forEach((container) => {
          container.subMasks.forEach((sm: SubMask) => {
            if (!isManualCleanup(sm.type)) return;
            const lines = sm.parameters?.lines || [];
            if (lines.length === 0) return;

            let minX = Infinity,
              minY = Infinity,
              maxX = -Infinity,
              maxY = -Infinity;
            for (const line of lines) {
              for (const pt of line.points) {
                if (pt.x < minX) minX = pt.x;
                if (pt.x > maxX) maxX = pt.x;
                if (pt.y < minY) minY = pt.y;
                if (pt.y > maxY) maxY = pt.y;
              }
            }
            if (minX === Infinity) return;

            const drawingCenterX = (minX + maxX) / 2;
            const drawingCenterY = (minY + maxY) / 2;

            const sourceX = sm.parameters?.sourceX;
            const sourceY = sm.parameters?.sourceY;

            let cx = drawingCenterX;
            let cy = drawingCenterY;

            if (sourceX !== undefined && sourceY !== undefined) {
              cx = (drawingCenterX + sourceX) / 2;
              cy = (drawingCenterY + sourceY) / 2;
            }

            markers.push({
              id: sm.id,
              containerId: container.id,
              type: sm.type,
              cx,
              cy,
              isAi,
            });
          });
        });
      };

      if (isAiEditing && adjustments.aiPatches) processContainers(adjustments.aiPatches, true);
      if (isMasking && adjustments.masks) processContainers(adjustments.masks, false);

      return markers;
    }, [adjustments, isAiEditing, isMasking]);

    useEffect(() => {
      if (!isCropping) setDecodedCropPreview(false);
    }, [isCropping, selectedImage.path]);

    const handleWbClick = useCallback(
      (e: any) => {
        const sampleUrl = selectedImage?.thumbnailUrl || finalPreviewUrl;
        if (!isWbPickerActive || !sampleUrl || !onWbPicked) return;

        const stage = e.target.getStage();
        const pointerPos = getCanvasPointer(stage);
        if (!pointerPos) return;

        const x = pointerPos.x / imageRenderSize.scale;
        const y = pointerPos.y / imageRenderSize.scale;

        const imgLogicalWidth = imageRenderSize.width / imageRenderSize.scale;
        const imgLogicalHeight = imageRenderSize.height / imageRenderSize.scale;

        if (x < 0 || x > imgLogicalWidth || y < 0 || y > imgLogicalHeight) return;

        const img = new Image();
        img.crossOrigin = 'Anonymous';
        img.src = sampleUrl;

        img.onload = () => {
          const radius = 5;
          const side = radius * 2 + 1;

          const canvas = document.createElement('canvas');
          canvas.width = side;
          canvas.height = side;
          const ctx = canvas.getContext('2d', { willReadFrequently: true });
          if (!ctx) return;

          const scaleX = img.width / imgLogicalWidth;
          const scaleY = img.height / imgLogicalHeight;
          const srcX = Math.floor(x * scaleX);
          const srcY = Math.floor(y * scaleY);

          const startX = Math.max(0, srcX - radius);
          const startY = Math.max(0, srcY - radius);
          const endX = Math.min(img.width, srcX + radius + 1);
          const endY = Math.min(img.height, srcY + radius + 1);
          const sw = endX - startX;
          const sh = endY - startY;

          if (sw <= 0 || sh <= 0) return;

          ctx.drawImage(img, startX, startY, sw, sh, 0, 0, sw, sh);

          const imageData = ctx.getImageData(0, 0, sw, sh);
          const data = imageData.data;

          let rTotal = 0,
            gTotal = 0,
            bTotal = 0;
          let count = 0;

          for (let i = 0; i < data.length; i += 4) {
            rTotal += data[i];
            gTotal += data[i + 1];
            bTotal += data[i + 2];
            count++;
          }

          if (count === 0) return;

          const avgR = rTotal / count;
          const avgG = gTotal / count;
          const avgB = bTotal / count;

          const linR = Math.pow(avgR / 255.0, 2.2);
          const linG = Math.pow(avgG / 255.0, 2.2);
          const linB = Math.pow(avgB / 255.0, 2.2);

          const sumRB = linR + linB;
          const deltaTemp = sumRB > 0.0001 ? ((linB - linR) / sumRB) * 125.0 : 0;

          const linM = sumRB / 2.0;
          const sumGM = linG + linM;
          const deltaTint = sumGM > 0.0001 ? ((linG - linM) / sumGM) * 400.0 : 0;

          setAdjustments((prev: Adjustments) => ({
            ...prev,
            temperature: Math.max(-100, Math.min(100, deltaTemp)),
            tint: Math.max(-100, Math.min(100, deltaTint)),
            whiteBalanceMode: 'custom',
          }));

          onWbPicked();
        };
      },
      [
        isWbPickerActive,
        selectedImage?.thumbnailUrl,
        finalPreviewUrl,
        imageRenderSize,
        onWbPicked,
        setAdjustments,
        getCanvasPointer,
      ],
    );

    const handleStart = useCallback(
      (e: any) => {
        if (e.evt && typeof e.evt.button === 'number' && e.evt.button !== 0) {
          return;
        }

        if (e.evt && e.evt.cancelable) e.evt.preventDefault();

        if (isWbPickerActive) {
          handleWbClick(e);
          return;
        }

        if (isParametricActive && activeSubMask) {
          const pos = getCanvasPointer(e.target.getStage());
          if (!pos) return;

          const { scale } = imageRenderSize;
          const x = pos.x / scale + cropX;
          const y = pos.y / scale + cropY;

          const newParams = { ...activeSubMask.parameters };
          newParams.targetX = x;
          newParams.targetY = y;
          newParams.rotation = adjustments.rotation || 0;
          newParams.flipHorizontal = adjustments.flipHorizontal || false;
          newParams.flipVertical = adjustments.flipVertical || false;
          newParams.orientationSteps = adjustments.orientationSteps || 0;
          delete newParams.isInitialDraw;

          const activeId = isMasking ? activeMaskId : activeAiSubMaskId;
          updateSubMask(activeId, { parameters: newParams });
          return;
        }

        if (isInitialDrawing && activeSubMask) {
          isDrawing.current = true;
          drawingStageRef.current = e.target.getStage();
          const pos = getCanvasPointer(e.target.getStage());
          if (!pos) return;

          const { scale } = imageRenderSize;
          const x = pos.x / scale + cropX;
          const y = pos.y / scale + cropY;

          dragStartPointer.current = { x, y };

          let initialParams = { ...activeSubMask.parameters };

          if (activeSubMask.type === Mask.Radial) {
            initialParams = {
              ...initialParams,
              centerX: x,
              centerY: y,
              radiusX: 0,
              radiusY: 0,
              rotation: 0,
            };
          } else if (activeSubMask.type === Mask.Linear) {
            initialParams = {
              ...initialParams,
              startX: x,
              startY: y,
              endX: x,
              endY: y,
              range: 0,
            };
          }

          setLocalInitialDrawParams(initialParams);
          return;
        }

        if (needsCleanupSample && activeSubMask) {
          const isCtrlPressedLocal = e.evt.ctrlKey || e.evt.metaKey || (window as any).ctrlKeyDown;
          if (isCtrlPressedLocal || activeSubMask.parameters?.sourceX === undefined) {
            const pos = getCanvasPointer(e.target.getStage());
            if (!pos) return;

            const { scale } = imageRenderSize;
            const x = pos.x / scale + cropX;
            const y = pos.y / scale + cropY;

            const activeId = activeAiSubMaskId;
            if (activeId && isReflectionActive) {
              onStrokeCleanup?.(activeId, { reference: { x, y } });
            } else if (activeId) {
              updateSubMask(activeId, {
                parameters: { ...activeSubMask.parameters, sourceX: x, sourceY: y },
              });

              if (onManualCleanup && activeSubMask.parameters?.lines?.length > 0) {
                triggerManualCleanup(activeId, x, y);
              }
            }

            if (e.evt && e.evt.cancelable) e.evt.preventDefault();
            return;
          }
        }

        if (isToolActive) {
          const stage = e.target.getStage();
          const pos = getCanvasPointer(stage);
          if (!pos) {
            isDrawing.current = false;
            currentLine.current = null;
            setPreviewBox(null);
            previewBoxRef.current = null;
            setIsMaskInteractionActive(false);
            return;
          }

          if (isAiSubjectActive) {
            isDrawing.current = true;
            drawingStageRef.current = stage;
            const newBox = { start: pos, end: pos };
            previewBoxRef.current = newBox;
            setPreviewBox(newBox);
            setIsMaskInteractionActive(true);
            return;
          }

          const isAltPressed = e.evt.altKey || (window as any).altKeyDown;
          let effectiveTool;

          if (isAiSubjectActive) {
            effectiveTool = ToolType.AiSeletor;
          } else if (isAltPressed) {
            effectiveTool = baseTool === ToolType.Brush ? ToolType.Eraser : ToolType.Brush;
          } else {
            effectiveTool = baseTool;
          }
          const isShiftClick = isBrushActive && e.evt.shiftKey && lastBrushPoint.current;

          if (isShiftClick) {
            const { scale } = imageRenderSize;
            const startImageSpace = lastBrushPoint.current!;
            const endImageSpace = {
              x: pos.x / scale + cropX,
              y: pos.y / scale + cropY,
            };

            const dx = endImageSpace.x - startImageSpace.x;
            const dy = endImageSpace.y - startImageSpace.y;
            const distance = Math.sqrt(dx * dx + dy * dy);
            const steps = Math.max(Math.ceil(distance), 2);
            const interpolatedPoints: Coord[] = [];
            for (let i = 0; i <= steps; i++) {
              const t = i / steps;
              interpolatedPoints.push({
                x: startImageSpace.x + dx * t,
                y: startImageSpace.y + dy * t,
              });
            }

            const imageSpaceLine: DrawnLine = {
              brushSize: brushImageSpaceSize,
              feather: brushSettings?.feather ? brushSettings?.feather / 100 : 0,
              flow: activeLineFlow,
              points: interpolatedPoints,
              tool: effectiveTool,
            };

            const activeId = isMasking ? activeMaskId : activeAiSubMaskId;
            const existingLines = activeSubMask?.parameters?.lines || [];

            if (isStrokeCleanupActive && activeId) {
              onStrokeCleanup?.(activeId, { line: imageSpaceLine });
            } else {
              updateSubMask(activeId, {
                parameters: {
                  ...activeSubMask?.parameters,
                  lines: [...existingLines, imageSpaceLine],
                },
              });
            }

            lastBrushPoint.current = endImageSpace;
            isDrawing.current = false;
            currentLine.current = null;
            return;
          }

          isDrawing.current = true;
          activeStrokeIndex.current = null;
          drawingStageRef.current = stage;

          if (isManualCleanupActive) {
            setIsMaskInteractionActive(true);
          }

          const newLine: DrawnLine = {
            brushSize: isBrushActive && brushSettings?.size ? brushStageSize : 2,
            points: [pos],
            tool: effectiveTool,
          };
          currentLine.current = newLine;
        } else {
          if (e.target === e.target.getStage()) {
            if (isMasking) {
              onSelectMask(null);
            }
            if (isAiEditing) {
              onSelectAiSubMask(null);
            }
          }
        }
      },
      [
        isWbPickerActive,
        handleWbClick,
        isInitialDrawing,
        isBrushActive,
        isManualCleanupActive,
        needsCleanupSample,
        isReflectionActive,
        isStrokeCleanupActive,
        onStrokeCleanup,
        activeLineFlow,
        isAiSubjectActive,
        isParametricActive,
        brushSettings,
        onSelectMask,
        onSelectAiSubMask,
        isMasking,
        isAiEditing,
        imageRenderSize,
        adjustments,
        activeMaskId,
        activeAiSubMaskId,
        activeSubMask,
        updateSubMask,
        cropX,
        cropY,
        isToolActive,
        brushImageSpaceSize,
        brushStageSize,
        baseTool,
        getCanvasPointer,
      ],
    );

    const handleMove = useCallback(
      (e: any) => {
        if (isWbPickerActive) {
          return;
        }

        let pos;
        if (e && typeof e.target?.getStage === 'function') {
          const stage = e.target.getStage();
          pos = getCanvasPointer(stage);
        } else if (e && (e.clientX != null || (e.touches && e.touches[0]))) {
          const stage = drawingStageRef.current;
          if (stage) {
            stage.setPointersPositions(e);
            pos = getCanvasPointer(stage);
          }
        }

        if (isToolActive) {
          if (pos) {
            setCursorPreview({ x: pos.x, y: pos.y, visible: true });
          } else {
            setCursorPreview((p: CursorPreview) => ({ ...p, visible: false }));
          }
        }

        if (!isDrawing.current || !isToolActive) {
          return;
        }

        if (isAiSubjectActive && previewBoxRef.current && pos) {
          const updatedBox = { ...previewBoxRef.current, end: pos };
          previewBoxRef.current = updatedBox;
          setPreviewBox(updatedBox);
          if (e.evt && e.evt.cancelable) e.evt.preventDefault();
          return;
        }

        if (isInitialDrawing && dragStartPointer.current && activeSubMask && localInitialDrawParams) {
          const stage =
            drawingStageRef.current || (e && typeof e.target?.getStage === 'function' ? e.target.getStage() : null);
          if (!stage) return;
          const pointerPos = getCanvasPointer(stage);
          if (!pointerPos) return;

          const { scale } = imageRenderSize;
          const x = pointerPos.x / scale + cropX;
          const y = pointerPos.y / scale + cropY;

          const distX = x - dragStartPointer.current.x;
          const distY = y - dragStartPointer.current.y;
          const screenThreshold = 15;
          if (Math.sqrt(distX * distX + distY * distY) < screenThreshold / scale) {
            return;
          }

          const updatedParams = { ...localInitialDrawParams };

          if (activeSubMask.type === Mask.Radial) {
            updatedParams.radiusX = Math.max(1, Math.abs(x - dragStartPointer.current.x));
            updatedParams.radiusY = Math.max(1, Math.abs(y - dragStartPointer.current.y));
          } else if (activeSubMask.type === Mask.Linear) {
            const dx = x - dragStartPointer.current.x;
            const dy = y - dragStartPointer.current.y;
            const R = Math.max(1, Math.sqrt(dx * dx + dy * dy));

            const px = -dy / R;
            const py = dx / R;
            const handleDist = Math.min(effectiveImageDimensions.width, effectiveImageDimensions.height) * 0.2;

            updatedParams.startX = dragStartPointer.current.x + px * handleDist;
            updatedParams.startY = dragStartPointer.current.y + py * handleDist;
            updatedParams.endX = dragStartPointer.current.x - px * handleDist;
            updatedParams.endY = dragStartPointer.current.y - py * handleDist;
            updatedParams.range = R;
          }

          setLocalInitialDrawParams(updatedParams);

          if (onLiveMaskPreview && activeContainer && activeSubMask) {
            const previewSubMask = {
              ...activeSubMask,
              parameters: updatedParams,
            };
            const previewContainer = {
              ...activeContainer,
              subMasks: activeContainer.subMasks.map((sm: SubMask) =>
                sm.id === activeSubMask.id ? previewSubMask : sm,
              ),
            };
            onLiveMaskPreview(previewContainer);
          }

          const activeId = isMasking ? activeMaskId : activeAiSubMaskId;
          if (activeId) {
            updateSubMask(activeId, { parameters: updatedParams });
          }

          if (e.evt && e.evt.cancelable) e.evt.preventDefault();
          return;
        }

        if (!pos) {
          return;
        }

        if (currentLine.current) {
          const lastPoint = currentLine.current.points[currentLine.current.points.length - 1];
          if (lastPoint) {
            const dx = pos.x - lastPoint.x;
            const dy = pos.y - lastPoint.y;
            if (dx * dx + dy * dy < 4) {
              if (e.evt && e.evt.cancelable) e.evt.preventDefault();
              return;
            }
          }

          const updatedLine = {
            ...currentLine.current,
            points: [...currentLine.current.points, pos],
          };
          currentLine.current = updatedLine;

          const activeId = isMasking ? activeMaskId : activeAiSubMaskId;

          if (isSampledCleanupActive && activeId) {
            const { scale } = imageRenderSize;

            const imageSpaceLine: DrawnLine = {
              brushSize: brushImageSpaceSize,
              feather: brushSettings?.feather ? brushSettings?.feather / 100 : 0,
              flow: activeLineFlow,
              points: updatedLine.points.map((p: Coord) => ({
                x: p.x / scale + cropX,
                y: p.y / scale + cropY,
              })),
              tool: updatedLine.tool,
            };

            const existingLines = activeSubMask?.parameters?.lines ? [...activeSubMask.parameters.lines] : [];

            if (activeStrokeIndex.current !== null) {
              existingLines[activeStrokeIndex.current] = imageSpaceLine;
            } else {
              activeStrokeIndex.current = existingLines.length;
              existingLines.push(imageSpaceLine);
            }

            updateSubMask(activeId, {
              parameters: {
                ...activeSubMask?.parameters,
                lines: existingLines,
              },
            });
          } else if (!isStrokeCleanupActive && onLiveMaskPreview && activeContainer && activeSubMask && isBrushActive) {
            const { scale } = imageRenderSize;

            const imageSpaceLine: DrawnLine = {
              brushSize: brushImageSpaceSize,
              feather: brushSettings?.feather ? brushSettings?.feather / 100 : 0,
              flow: activeLineFlow,
              points: updatedLine.points.map((p: Coord) => ({
                x: p.x / scale + cropX,
                y: p.y / scale + cropY,
              })),
              tool: updatedLine.tool,
            };

            const existingLines = activeSubMask.parameters?.lines || [];
            const previewSubMask = {
              ...activeSubMask,
              parameters: {
                ...activeSubMask.parameters,
                lines: [...existingLines, imageSpaceLine],
              },
            };

            const previewContainer = {
              ...activeContainer,
              subMasks: activeContainer.subMasks.map((sm: SubMask) =>
                sm.id === activeSubMask.id ? previewSubMask : sm,
              ),
            };

            onLiveMaskPreview(previewContainer);
          }
          if (e.evt && e.evt.cancelable) e.evt.preventDefault();
        }
      },
      [
        isToolActive,
        isWbPickerActive,
        isInitialDrawing,
        activeMaskId,
        activeAiSubMaskId,
        updateSubMask,
        onLiveMaskPreview,
        activeContainer,
        activeSubMask,
        isBrushActive,
        isSampledCleanupActive,
        isStrokeCleanupActive,
        onManualCleanup,
        activeLineFlow,
        isAiSubjectActive,
        imageRenderSize,
        cropX,
        cropY,
        effectiveImageDimensions,
        brushSettings,
        isMasking,
        localInitialDrawParams,
        brushImageSpaceSize,
        baseTool,
        getCanvasPointer,
      ],
    );

    const handleUp = useCallback(() => {
      if (!isDrawing.current) {
        return;
      }

      setIsMaskInteractionActive(false);

      if (isInitialDrawing && activeSubMask) {
        isDrawing.current = false;
        const activeId = isMasking ? activeMaskId : activeAiSubMaskId;

        const newParams = { ...localInitialDrawParams };
        delete newParams.isInitialDraw;

        if (activeSubMask.type === Mask.Radial && newParams.radiusX < 10 && newParams.radiusY < 10) {
          newParams.radiusX = 100;
          newParams.radiusY = 100;
        } else if (activeSubMask.type === Mask.Linear) {
          if (!newParams.range || newParams.range < 10) {
            const handleDist = Math.min(effectiveImageDimensions.width, effectiveImageDimensions.height) * 0.2;
            newParams.startX = dragStartPointer.current!.x + handleDist;
            newParams.startY = dragStartPointer.current!.y;
            newParams.endX = dragStartPointer.current!.x - handleDist;
            newParams.endY = dragStartPointer.current!.y;
            newParams.range = 100;
          }
        }

        updateSubMask(activeId, { parameters: newParams });
        setLocalInitialDrawParams(null);
        dragStartPointer.current = null;
        return;
      }

      if (!currentLine.current && !(isAiSubjectActive && previewBoxRef.current)) {
        return;
      }

      if (isAiSubjectActive && previewBoxRef.current) {
        const wasDrawing = isDrawing.current;
        isDrawing.current = false;
        const box = previewBoxRef.current;
        previewBoxRef.current = null;
        setPreviewBox(null);
        drawingStageRef.current = null;

        if (!wasDrawing || !box) {
          return;
        }

        const { scale } = imageRenderSize;
        const activeId = isMasking ? activeMaskId : activeAiSubMaskId;

        const startPoint = { x: box.start.x / scale + cropX, y: box.start.y / scale + cropY };
        let endPoint = { x: box.end.x / scale + cropX, y: box.end.y / scale + cropY };

        const dx = box.end.x - box.start.x;
        const dy = box.end.y - box.start.y;
        if (Math.sqrt(dx * dx + dy * dy) < 5) {
          endPoint = { x: startPoint.x, y: startPoint.y };
        }

        if (activeSubMask?.type === Mask.QuickEraser && onQuickErase) {
          if (activeId) {
            updateSubMask(activeId, {
              parameters: {
                ...activeSubMask.parameters,
                startX: startPoint.x,
                startY: startPoint.y,
                endX: endPoint.x,
                endY: endPoint.y,
              },
            });
          }
          onQuickErase(activeId, startPoint, endPoint);
        } else if (activeId && activeSubMask?.type === Mask.AiSubject && onGenerateAiMask) {
          onGenerateAiMask(activeId, startPoint, endPoint);
        }
        return;
      }

      const wasDrawing = isDrawing.current;
      isDrawing.current = false;
      const line = currentLine.current;
      currentLine.current = null;
      drawingStageRef.current = null;

      if (!wasDrawing || !line) {
        return;
      }

      const { scale } = imageRenderSize;
      const activeId = isMasking ? activeMaskId : activeAiSubMaskId;

      if (isBrushActive) {
        const imageSpaceLine: DrawnLine = {
          brushSize: brushImageSpaceSize,
          feather: brushSettings?.feather ? brushSettings?.feather / 100 : 0,
          flow: activeLineFlow,
          points: line.points.map((p: Coord) => ({
            x: p.x / scale + cropX,
            y: p.y / scale + cropY,
          })),
          tool: line.tool,
        };

        if (isStrokeCleanupActive && activeId) {
          onStrokeCleanup?.(activeId, { line: imageSpaceLine });
        } else {
          const existingLines = activeSubMask?.parameters?.lines ? [...activeSubMask.parameters.lines] : [];
          if (activeStrokeIndex.current !== null) {
            existingLines[activeStrokeIndex.current] = imageSpaceLine;
          } else {
            existingLines.push(imageSpaceLine);
          }

          updateSubMask(activeId, {
            parameters: { ...activeSubMask?.parameters, lines: existingLines },
          });
        }

        activeStrokeIndex.current = null;

        const lastPoint = line.points[line.points.length - 1];
        if (lastPoint) {
          lastBrushPoint.current = {
            x: lastPoint.x / scale + cropX,
            y: lastPoint.y / scale + cropY,
          };
        }

        if (isSampledCleanupActive && activeId) {
          const sourceX = activeSubMask?.parameters.sourceX;
          const sourceY = activeSubMask?.parameters.sourceY;
          if (sourceX !== undefined && sourceY !== undefined) {
            triggerManualCleanup(activeId, sourceX, sourceY);
          }
        }
      }
    }, [
      isInitialDrawing,
      activeAiSubMaskId,
      activeMaskId,
      activeSubMask,
      cropX,
      cropY,
      brushSettings,
      imageRenderSize.scale,
      isAiEditing,
      isBrushActive,
      isSampledCleanupActive,
      isStrokeCleanupActive,
      triggerManualCleanup,
      activeLineFlow,
      isMasking,
      onGenerateAiMask,
      onStrokeCleanup,
      onQuickErase,
      updateSubMask,
      effectiveImageDimensions,
      localInitialDrawParams,
      brushImageSpaceSize,
      brushStageSize,
      baseTool,
    ]);

    const handleMouseEnter = useCallback(() => {
      if (isToolActive) {
        setCursorPreview((p: CursorPreview) => ({ ...p, visible: true }));
      }
    }, [isToolActive]);

    const handleMouseLeave = useCallback(() => {
      setCursorPreview((p: CursorPreview) => ({ ...p, visible: false }));
    }, []);

    useEffect(() => {
      if (!isToolActive) return;

      function onGlobalMove(e: MouseEvent | TouchEvent) {
        if (!isDrawing.current) return;
        handleMove(e);
      }

      function onGlobalUp() {
        if (!isDrawing.current) return;
        handleUp();
      }

      window.addEventListener('mousemove', onGlobalMove, { passive: false });
      window.addEventListener('mouseup', onGlobalUp);
      window.addEventListener('touchmove', onGlobalMove, { passive: false });
      window.addEventListener('touchcancel', onGlobalUp);
      return () => {
        window.removeEventListener('mousemove', onGlobalMove);
        window.removeEventListener('mouseup', onGlobalUp);
        window.removeEventListener('touchmove', onGlobalMove);
        window.removeEventListener('touchcancel', onGlobalUp);
      };
    }, [isToolActive, handleMove, handleUp]);

    const handleStraightenMouseDown = (e: any) => {
      if (e.evt.button !== 0 && !e.evt.touches) {
        return;
      }

      isStraightening.current = true;
      const pos = e.target.getStage().getPointerPosition();
      setStraightenLine({ start: pos, end: pos });
    };

    const handleStraightenMouseMove = (e: any) => {
      if (!isStraightening.current) {
        return;
      }

      const pos = e.target.getStage().getPointerPosition();
      setStraightenLine((prev: any) => ({ ...prev, end: pos }));
      if (e.evt && e.evt.cancelable) e.evt.preventDefault();
    };

    const handleStraightenMouseUp = () => {
      if (!isStraightening.current) {
        return;
      }
      isStraightening.current = false;
      if (
        !straightenLine ||
        Math.hypot(straightenLine.end.x - straightenLine.start.x, straightenLine.end.y - straightenLine.start.y) < 6
      ) {
        setStraightenLine(null);
        return;
      }

      const { start, end } = straightenLine;
      const { rotation = 0 } = adjustments;
      const theta_rad = (rotation * Math.PI) / 180;
      const cos_t = Math.cos(theta_rad);
      const sin_t = Math.sin(theta_rad);
      const width = uncroppedImageRenderSize?.width ?? 0;
      const height = uncroppedImageRenderSize?.height ?? 0;
      const cx = width / 2;
      const cy = height / 2;

      const unrotate = (p: Coord) => {
        const x = p.x - cx;
        const y = p.y - cy;
        return {
          x: cx + x * cos_t + y * sin_t,
          y: cy - x * sin_t + y * cos_t,
        };
      };

      const start_unrotated = unrotate(start);
      const end_unrotated = unrotate(end);
      const dx = end_unrotated.x - start_unrotated.x;
      const dy = end_unrotated.y - start_unrotated.y;
      const angle = Math.atan2(dy, dx) * (180 / Math.PI);
      let targetAngle;

      if (angle > -45 && angle <= 45) {
        targetAngle = 0;
      } else if (angle > 45 && angle <= 135) {
        targetAngle = 90;
      } else if (angle > 135 || angle <= -135) {
        targetAngle = 180;
      } else {
        targetAngle = -90;
      }

      let correction = targetAngle - angle;
      if (correction > 180) {
        correction -= 360;
      }
      if (correction < -180) {
        correction += 360;
      }

      onStraighten(correction);
      setStraightenLine(null);
    };

    const handleStraightenMouseLeave = () => {
      if (isStraightening.current) {
        isStraightening.current = false;
        setStraightenLine(null);
      }
    };

    const handleUprightGuideMouseDown = (event: any) => {
      if (uprightGuides.length >= 4 || (event.evt.button !== 0 && !event.evt.touches)) return;
      const position = event.target.getStage().getPointerPosition();
      isDrawingUprightGuide.current = true;
      setUprightGuideDraft({ start: position, end: position });
    };

    const handleUprightGuideMouseMove = (event: any) => {
      if (!isDrawingUprightGuide.current) return;
      const position = event.target.getStage().getPointerPosition();
      setUprightGuideDraft((previous) => (previous ? { ...previous, end: position } : previous));
      if (event.evt?.cancelable) event.evt.preventDefault();
    };

    const handleUprightGuideMouseUp = (event: any) => {
      if (!isDrawingUprightGuide.current) return;
      isDrawingUprightGuide.current = false;
      const pointer = event.target.getStage().getPointerPosition();
      const completed = uprightGuideDraft ? { ...uprightGuideDraft, end: pointer ?? uprightGuideDraft.end } : null;
      setUprightGuideDraft(null);
      if (
        !completed ||
        Math.hypot(completed.end.x - completed.start.x, completed.end.y - completed.start.y) < 8 ||
        !uncroppedImageRenderSize?.width ||
        !uncroppedImageRenderSize?.height
      ) {
        return;
      }

      const width = uncroppedImageRenderSize.width;
      const height = uncroppedImageRenderSize.height;
      const fineRotation =
        liveRotation !== null && liveRotation !== undefined ? liveRotation : adjustments.rotation || 0;
      const radians = (-fineRotation * Math.PI) / 180;
      const cosine = Math.cos(radians);
      const sine = Math.sin(radians);
      const unrotate = (point: Coord) => {
        const x = point.x - width / 2;
        const y = point.y - height / 2;
        return {
          x: width / 2 + x * cosine - y * sine,
          y: height / 2 + x * sine + y * cosine,
        };
      };
      const start = unrotate(completed.start);
      const end = unrotate(completed.end);
      const normalizedStart = {
        x: Math.max(0, Math.min(1, start.x / width)),
        y: Math.max(0, Math.min(1, start.y / height)),
      };
      const normalizedEnd = {
        x: Math.max(0, Math.min(1, end.x / width)),
        y: Math.max(0, Math.min(1, end.y / height)),
      };

      onUprightGuideAdd({
        id: `upright-${Date.now()}-${uprightGuides.length}`,
        axis: classifyUprightGuide(normalizedStart, normalizedEnd, width / height),
        start: normalizedStart,
        end: normalizedEnd,
      });
    };

    const handleUprightGuideMouseLeave = () => {
      if (!isDrawingUprightGuide.current) return;
      isDrawingUprightGuide.current = false;
      setUprightGuideDraft(null);
    };

    useEffect(() => {
      if (isGuidedUprightActive) return;
      isDrawingUprightGuide.current = false;
      setUprightGuideDraft(null);
    }, [isGuidedUprightActive]);

    const cropPreviewUrl = uncroppedAdjustedPreviewUrl;
    const originalSrc = transformedOriginalUrl;
    const isShowingOriginal = showOriginal && !!originalSrc;

    useEffect(() => {
      if (renderPreviewExternally) return;
      if (!originalSrc) {
        setOriginalLoaded(false);
        return;
      }

      const img = new Image();
      img.src = originalSrc;

      if (img.complete) {
        setOriginalLoaded(true);
      } else {
        setOriginalLoaded(false);
        img.onload = () => setOriginalLoaded(true);
      }

      return () => {
        img.onload = null;
      };
    }, [originalSrc, renderPreviewExternally]);

    const currentTarget = finalPreviewUrl || selectedImage.thumbnailUrl;
    const baseIsReady = displayState.base === currentTarget && !displayState.fade;

    const visiblePatch = interactivePatch ?? (baseIsReady ? null : retainedPatchRef.current);

    useEffect(() => {
      if (renderPreviewExternally) return;
      if (baseIsReady && !interactivePatch) {
        retainedPatchRef.current = null;
      }
    }, [baseIsReady, interactivePatch, renderPreviewExternally]);

    const uncroppedImageRenderSize = useMemo<Partial<RenderSize> | null>(() => {
      if (!selectedImage?.width || !selectedImage?.height || !imageRenderSize?.width || !imageRenderSize?.height) {
        return null;
      }

      const viewportWidth = imageRenderSize.width + 2 * imageRenderSize.offsetX;
      const viewportHeight = imageRenderSize.height + 2 * imageRenderSize.offsetY;

      let uncroppedEffectiveWidth = selectedImage.width;
      let uncroppedEffectiveHeight = selectedImage.height;
      const orientationSteps = adjustments.orientationSteps || 0;
      if (orientationSteps === 1 || orientationSteps === 3) {
        [uncroppedEffectiveWidth, uncroppedEffectiveHeight] = [uncroppedEffectiveHeight, uncroppedEffectiveWidth];
      }

      if (uncroppedEffectiveWidth <= 0 || uncroppedEffectiveHeight <= 0 || viewportWidth <= 0 || viewportHeight <= 0) {
        return null;
      }

      const scale = Math.min(viewportWidth / uncroppedEffectiveWidth, viewportHeight / uncroppedEffectiveHeight);

      const renderWidth = uncroppedEffectiveWidth * scale;
      const renderHeight = uncroppedEffectiveHeight * scale;

      return { width: renderWidth, height: renderHeight };
    }, [selectedImage?.width, selectedImage?.height, imageRenderSize, adjustments.orientationSteps]);

    const cropImageTransforms = useMemo(() => {
      const rotation = liveRotation !== null && liveRotation !== undefined ? liveRotation : adjustments.rotation || 0;
      return `rotate(${rotation}deg)`;
    }, [adjustments.rotation, liveRotation]);

    const displayedUprightGuides = useMemo(() => {
      if (!uncroppedImageRenderSize?.width || !uncroppedImageRenderSize?.height) return [];
      const width = uncroppedImageRenderSize.width;
      const height = uncroppedImageRenderSize.height;
      const fineRotation =
        liveRotation !== null && liveRotation !== undefined ? liveRotation : adjustments.rotation || 0;
      const radians = (fineRotation * Math.PI) / 180;
      const cosine = Math.cos(radians);
      const sine = Math.sin(radians);
      const project = (point: { x: number; y: number }) => {
        const x = (point.x - 0.5) * width;
        const y = (point.y - 0.5) * height;
        return {
          x: width / 2 + x * cosine - y * sine,
          y: height / 2 + x * sine + y * cosine,
        };
      };
      return uprightGuides.map((guide) => ({ ...guide, start: project(guide.start), end: project(guide.end) }));
    }, [adjustments.rotation, liveRotation, uncroppedImageRenderSize, uprightGuides]);

    const getCropDimensions = () => {
      if (!crop || !uncroppedImageRenderSize?.width || !uncroppedImageRenderSize?.height) {
        return { width: 0, height: 0 };
      }

      const width = crop.unit === '%' ? uncroppedImageRenderSize.width * (crop.width / 100) : crop.width;
      const height = crop.unit === '%' ? uncroppedImageRenderSize.height * (crop.height / 100) : crop.height;

      return { width, height };
    };

    const effectiveCursor = useMemo(() => {
      if (isWbPickerActive) return 'crosshair';
      if (isParametricActive) return 'crosshair';
      if (isInitialDrawing) return 'crosshair';

      if (isBrushActive && !needsCleanupSample) return 'none';

      if (needsCleanupSample) {
        if (activeSubMask?.parameters?.sourceX === undefined || isCtrlPressed) {
          const targetSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.5" style="filter: drop-shadow(0px 1px 2px rgba(0,0,0,0.8));">
        <circle cx="12" cy="12" r="5" />
        <line x1="12" y1="2" x2="12" y2="10" />
        <line x1="12" y1="14" x2="12" y2="22" />
        <line x1="2" y1="12" x2="10" y2="12" />
        <line x1="14" y1="12" x2="22" y2="12" />
      </svg>`;

          return `url('data:image/svg+xml;utf8,${encodeURIComponent(targetSvg)}') 12 12, crosshair`;
        }
        return 'none';
      }

      if (isAiSubjectActive) return 'crosshair';

      return cursorStyle;
    }, [
      isWbPickerActive,
      isInitialDrawing,
      isBrushActive,
      needsCleanupSample,
      activeSubMask,
      isAiSubjectActive,
      isParametricActive,
      cursorStyle,
      isCtrlPressed,
    ]);

    const handlePreviewUpdate = useCallback(
      (id: string, subMaskPreview: Partial<SubMask>) => {
        if (!activeContainer || !onLiveMaskPreview) return;
        const previewContainer = {
          ...activeContainer,
          subMasks: activeContainer.subMasks.map((sm: SubMask) => (sm.id === id ? { ...sm, ...subMaskPreview } : sm)),
        };
        onLiveMaskPreview(previewContainer);
      },
      [activeContainer, onLiveMaskPreview],
    );

    const handleMaskInteractionStart = useCallback(
      (e?: any) => {
        setIsMaskInteractionActive(true);
        const eventType = e?.evt?.type;
        if (eventType === 'touchstart') {
          setIsMaskTouchInteracting(true);
        }
      },
      [setIsMaskTouchInteracting],
    );

    const handleMaskInteractionEnd = useCallback(() => {
      setIsMaskInteractionActive(false);
      setIsMaskTouchInteracting(false);
    }, [setIsMaskTouchInteracting]);

    const currentActiveSubMaskId = activeAiSubMaskId || activeMaskId;
    const maskOpacity =
      isShowingOriginal || isSliderDragging || isMaskInteractionActive
        ? 0
        : isCloneOrHealActive
          ? hoveredMarkerId === currentActiveSubMaskId || isMaskControlHovered
            ? 1
            : 0
          : isMaskControlHovered
            ? 0
            : 1;

    const isColorSamplerActive = useEditorStore((state) => state.isColorSamplerActive);
    const pinnedColorSamplers = useEditorStore((state) => state.pinnedColorSamplers);
    const visualizeSpots = useEditorStore((state) => state.visualizeSpots);
    const visualizeSpotsThreshold = useEditorStore((state) => state.visualizeSpotsThreshold);
    const maskOverlayColor = useEditorStore((state) => state.maskOverlayColor);
    const maskOverlayMode = useEditorStore((state) => state.maskOverlayMode);
    const showDepthMapOverlay = useEditorStore((state) => state.showDepthMapOverlay);
    const isLensBlurFocusPickActive = useEditorStore((state) => state.isLensBlurFocusPickActive);
    const [spotVisualizerUrl, setSpotVisualizerUrl] = useState<string | null>(null);
    const lastSampleTimeRef = useRef(0);

    useEffect(() => {
      if (!isAiEditing || !visualizeSpots || !displayState.base) {
        setSpotVisualizerUrl(null);
        return;
      }
      let cancelled = false;
      void generateVisualizeSpotsUrl(displayState.base, visualizeSpotsThreshold).then((url) => {
        if (!cancelled) {
          setSpotVisualizerUrl(url);
        }
      });
      return () => {
        cancelled = true;
      };
    }, [displayState.base, isAiEditing, visualizeSpots, visualizeSpotsThreshold]);

    useEffect(() => {
      prepareSamplerCanvas(displayState.base);
    }, [displayState.base]);

    const handleCanvasColorSampleMove = useCallback(
      (e: React.MouseEvent<HTMLDivElement>) => {
        const now = performance.now();
        if (now - lastSampleTimeRef.current < 45) return;
        lastSampleTimeRef.current = now;
        if (imageRenderSize.width <= 0 || imageRenderSize.height <= 0) return;
        const rect = e.currentTarget.getBoundingClientRect();
        const localX = e.clientX - rect.left - imageRenderSize.offsetX;
        const localY = e.clientY - rect.top - imageRenderSize.offsetY;
        if (localX < 0 || localY < 0 || localX > imageRenderSize.width || localY > imageRenderSize.height) {
          return;
        }
        const sample = sampleColorAtNormalized(localX / imageRenderSize.width, localY / imageRenderSize.height);
        if (sample) {
          useEditorStore.setState({ cursorColorSample: sample });
        }
      },
      [imageRenderSize.height, imageRenderSize.offsetX, imageRenderSize.offsetY, imageRenderSize.width],
    );

    const handleCanvasColorSampleClick = useCallback(
      (e: React.MouseEvent<HTMLDivElement>) => {
        if (!isColorSamplerActive && !isLensBlurFocusPickActive) return;
        if (imageRenderSize.width <= 0 || imageRenderSize.height <= 0) return;
        const rect = e.currentTarget.getBoundingClientRect();
        const localX = e.clientX - rect.left - imageRenderSize.offsetX;
        const localY = e.clientY - rect.top - imageRenderSize.offsetY;
        if (localX < 0 || localY < 0 || localX > imageRenderSize.width || localY > imageRenderSize.height) {
          return;
        }
        const normX = localX / imageRenderSize.width;
        const normY = localY / imageRenderSize.height;

        if (isLensBlurFocusPickActive && adjustments.lensBlurDepthMap) {
          const depthMap = adjustments.lensBlurDepthMap;
          const { imageLoadRevision } = useEditorStore.getState();
          void sampleDepthAtNormalized(depthMap, normX, normY).then((sampledDepth) => {
            if (sampledDepth === null) return;
            const minDepth = Math.max(0, sampledDepth - 12);
            const maxDepth = Math.min(100, sampledDepth + 12);
            useEditorStore.setState((state) => {
              if (
                !state.isLensBlurFocusPickActive ||
                state.imageLoadRevision !== imageLoadRevision ||
                state.adjustments.lensBlurDepthMap !== depthMap
              ) {
                return state;
              }
              return {
                isLensBlurFocusPickActive: false,
                adjustments: {
                  ...state.adjustments,
                  lensBlurMinDepth: minDepth,
                  lensBlurMaxDepth: maxDepth,
                },
              };
            });
          });
          return;
        }

        if (!isColorSamplerActive) return;
        const sample = sampleColorAtNormalized(normX, normY);
        if (!sample) return;
        useEditorStore.setState((st) => {
          if (st.pinnedColorSamplers.length >= 9) return st;
          const usedIds = new Set(st.pinnedColorSamplers.map((pin) => pin.id));
          let nextId = 1;
          while (usedIds.has(nextId) && nextId <= 9) nextId += 1;
          return {
            pinnedColorSamplers: [...st.pinnedColorSamplers, { id: nextId, normX, normY, ...sample }],
          };
        });
      },
      [
        adjustments.lensBlurDepthMap,
        imageRenderSize.height,
        imageRenderSize.offsetX,
        imageRenderSize.offsetY,
        imageRenderSize.width,
        isColorSamplerActive,
        isLensBlurFocusPickActive,
      ],
    );

    return (
      <div
        className="relative"
        onClick={handleCanvasColorSampleClick}
        onMouseLeave={() => useEditorStore.setState({ cursorColorSample: null })}
        onMouseMove={handleCanvasColorSampleMove}
        style={{
          width: '100%',
          height: '100%',
          cursor: isColorSamplerActive || isLensBlurFocusPickActive ? 'crosshair' : effectiveCursor,
        }}
      >
        <div
          className="absolute inset-0 w-full h-full transition-opacity duration-200 flex items-center justify-center"
          style={{
            opacity: isCropViewVisible ? 0 : 1,
            pointerEvents: isCropViewVisible ? 'none' : 'auto',
          }}
        >
          <div
            className="opacity-100"
            style={{
              height: '100%',
              position: 'relative',
              width: '100%',
            }}
          >
            <div className="absolute inset-0 w-full h-full">
              {!renderPreviewExternally && (
                <div
                  className="pointer-events-none"
                  style={
                    imageRenderSize.width > 0 && imageRenderSize.height > 0
                      ? {
                          height: `${imageRenderSize.height}px`,
                          left: `${imageRenderSize.offsetX}px`,
                          overflow: 'visible',
                          position: 'absolute',
                          top: `${imageRenderSize.offsetY}px`,
                          width: `${imageRenderSize.width}px`,
                        }
                      : {
                          height: '100%',
                          inset: '0px',
                          overflow: 'visible',
                          position: 'absolute',
                          width: '100%',
                        }
                  }
                >
                  {displayState.base && !isWgpuActive && (
                    <img
                      alt=""
                      draggable={false}
                      src={displayState.base}
                      style={{
                        height: '100%',
                        imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                        inset: 0,
                        objectFit: 'fill',
                        position: 'absolute',
                        width: '100%',
                      }}
                    />
                  )}

                  {displayState.fade && !isWgpuActive && (
                    <img
                      alt=""
                      draggable={false}
                      src={displayState.fade}
                      style={{
                        height: '100%',
                        imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                        inset: 0,
                        objectFit: 'fill',
                        opacity: isFadingIn ? 1 : 0,
                        position: 'absolute',
                        transition: 'opacity 150ms ease-in-out',
                        width: '100%',
                      }}
                    />
                  )}

                  {pinnedColorSamplers.map((pin) => (
                    <div
                      key={pin.id}
                      style={{
                        left: `${pin.normX * 100}%`,
                        position: 'absolute',
                        top: `${pin.normY * 100}%`,
                        transform: 'translate(-50%, -50%)',
                        zIndex: 30,
                      }}
                    >
                      <span className="inline-flex h-4 w-4 items-center justify-center rounded-full bg-black/75 text-[9px] font-bold text-white ring-1 ring-white">
                        {pin.id}
                      </span>
                    </div>
                  ))}

                  {visiblePatch && !isWgpuActive && (
                    <img
                      alt=""
                      draggable={false}
                      src={visiblePatch.url}
                      style={{
                        height: `${visiblePatch.normH * 100}%`,
                        imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                        left: `${visiblePatch.normX * 100}%`,
                        objectFit: 'fill',
                        position: 'absolute',
                        top: `${visiblePatch.normY * 100}%`,
                        width: `${visiblePatch.normW * 100}%`,
                      }}
                    />
                  )}
                </div>
              )}

              {!renderPreviewExternally && originalSrc && (
                <img
                  alt="Original"
                  className={
                    imageRenderSize.width > 0 && imageRenderSize.height > 0
                      ? 'pointer-events-none'
                      : 'absolute inset-0 w-full h-full object-contain pointer-events-none'
                  }
                  src={originalSrc}
                  style={
                    imageRenderSize.width > 0 && imageRenderSize.height > 0
                      ? {
                          height: `${imageRenderSize.height}px`,
                          imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                          left: `${imageRenderSize.offsetX}px`,
                          objectFit: 'fill',
                          opacity: isShowingOriginal && originalLoaded ? 1 : 0,
                          position: 'absolute',
                          top: `${imageRenderSize.offsetY}px`,
                          transition: originalLoaded ? 'opacity 150ms ease-in-out' : 'none',
                          width: `${imageRenderSize.width}px`,
                          zIndex: 2,
                        }
                      : {
                          imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                          opacity: isShowingOriginal && originalLoaded ? 1 : 0,
                          transition: originalLoaded ? 'opacity 150ms ease-in-out' : 'none',
                          zIndex: 2,
                        }
                  }
                />
              )}
              {isAiEditing && visualizeSpots && spotVisualizerUrl && (
                <img
                  alt="Visualize Spots"
                  className="absolute object-contain pointer-events-none"
                  src={spotVisualizerUrl}
                  style={{
                    height: `${imageRenderSize.height}px`,
                    left: `${imageRenderSize.offsetX}px`,
                    top: `${imageRenderSize.offsetY}px`,
                    width: `${imageRenderSize.width}px`,
                    imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                    zIndex: 2,
                  }}
                />
              )}
              {showDepthMapOverlay && adjustments.lensBlurEnabled && adjustments.lensBlurDepthMap && (
                <img
                  alt="Depth Map Overlay"
                  className="absolute object-contain pointer-events-none"
                  src={adjustments.lensBlurDepthMap}
                  style={{
                    height: `${imageRenderSize.height}px`,
                    left: `${imageRenderSize.offsetX}px`,
                    opacity: 0.72,
                    top: `${imageRenderSize.offsetY}px`,
                    width: `${imageRenderSize.width}px`,
                    filter: 'sepia(1) hue-rotate(190deg) saturate(2.4) contrast(1.15)',
                    zIndex: 3,
                  }}
                />
              )}
              {displayedMaskUrl && (
                <>
                  {maskOverlayMode !== 'color' && maskOpacity > 0 && (
                    <div
                      className="absolute pointer-events-none"
                      style={{
                        backgroundColor: maskOverlayMode === 'whiteOnBlack' ? '#000000' : '#ffffff',
                        height: `${imageRenderSize.height}px`,
                        left: `${imageRenderSize.offsetX}px`,
                        opacity: maskOpacity,
                        top: `${imageRenderSize.offsetY}px`,
                        width: `${imageRenderSize.width}px`,
                        zIndex: 3,
                      }}
                    />
                  )}
                  <img
                    alt="Mask Overlay"
                    className="absolute object-contain pointer-events-none"
                    src={displayedMaskUrl}
                    style={{
                      height: `${imageRenderSize.height}px`,
                      left: `${imageRenderSize.offsetX}px`,
                      opacity: maskOverlayMode === 'color' ? maskOpacity : maskOpacity > 0 ? 1 : 0,
                      top: `${imageRenderSize.offsetY}px`,
                      transition: 'opacity 300ms ease-in-out',
                      width: `${imageRenderSize.width}px`,
                      imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                      filter:
                        maskOverlayMode === 'whiteOnBlack'
                          ? 'grayscale(1) brightness(3.5) contrast(2.5)'
                          : maskOverlayMode === 'blackOnWhite'
                            ? 'grayscale(1) brightness(0)'
                            : maskOverlayColor === 'green'
                              ? 'hue-rotate(120deg) saturate(1.2)'
                              : maskOverlayColor === 'blue'
                                ? 'hue-rotate(220deg) saturate(1.2)'
                                : maskOverlayColor === 'white'
                                  ? 'grayscale(1) brightness(2.8)'
                                  : undefined,
                      zIndex: 3,
                    }}
                  />
                </>
              )}
            </div>

            <div className="absolute inset-0 pointer-events-none z-50">
              {!isDrawing.current &&
                cleanupMarkers.map((m) => {
                  const Icon = MASK_ICON_MAP[m.type];
                  const left = (m.cx - cropX) * imageRenderSize.scale + imageRenderSize.offsetX;
                  const top = (m.cy - cropY) * imageRenderSize.scale + imageRenderSize.offsetY;

                  return (
                    <div
                      key={`html-marker-${m.id}`}
                      className="absolute pointer-events-auto flex items-center justify-center cursor-pointer"
                      style={{
                        left,
                        top,
                        transform: `translate(-50%, -50%) scale(${1 / maxSafeScale})`,
                        transformOrigin: 'center',
                      }}
                      onMouseEnter={() => {
                        setHoveredMarkerId(m.id);
                        setIsMaskHovered(true);
                      }}
                      onMouseLeave={() => {
                        setHoveredMarkerId(null);
                        setIsMaskHovered(false);
                      }}
                      onPointerDown={(e) => {
                        e.stopPropagation();
                      }}
                      onClick={(e) => {
                        e.stopPropagation();
                        if (m.isAi) {
                          if (onSelectAiPatchContainer) onSelectAiPatchContainer(m.containerId);
                          onSelectAiSubMask(m.id);
                        } else {
                          if (onSelectMaskContainer) onSelectMaskContainer(m.containerId);
                          onSelectMask(m.id);
                        }
                      }}
                    >
                      <div className="p-1.5 rounded-full shadow-md transition-transform hover:scale-110 bg-surface/70 text-text-primary shadow-black/20">
                        <Icon size={16} />
                      </div>
                    </div>
                  );
                })}

              {!isDrawing.current &&
                activeSubMask &&
                (isSampledCleanup(activeSubMask.type) || isReflectionActive) &&
                activeSubMask.parameters?.sourceX !== undefined &&
                activeSubMask.parameters?.sourceY !== undefined && (
                  <div
                    className={clsx(
                      'absolute pointer-events-auto rounded-full',
                      isReflectionActive && 'border border-white/80 shadow-sm shadow-black/70',
                    )}
                    style={{
                      left:
                        (activeSubMask.parameters.sourceX - cropX) * imageRenderSize.scale + imageRenderSize.offsetX,
                      top: (activeSubMask.parameters.sourceY - cropY) * imageRenderSize.scale + imageRenderSize.offsetY,
                      width: 32,
                      height: 32,
                      transform: `translate(-50%, -50%) scale(${1 / maxSafeScale})`,
                      transformOrigin: 'center',
                      cursor: 'crosshair',
                    }}
                    data-tooltip={t('editor.masks.tooltips.selectNewSourcePoint', { modifier: modifierKey })}
                  />
                )}
            </div>
          </div>

          {(isMasking || isAiEditing || isWbPickerActive) && (
            <div
              style={{
                position: 'absolute',
                top: stageTop,
                left: stageLeft,
                transformOrigin: '0 0',
                transform: `scale(${1 / maxSafeScale})`,
                width: stageWidth * maxSafeScale,
                height: stageHeight * maxSafeScale,
                zIndex: 4,
                touchAction: 'none',
                userSelect: 'none',
                opacity: isShowingOriginal ? 0 : 1,
                transition: 'opacity 150ms ease-in-out',
                ...getEdgeFadeStyle(128),
              }}
            >
              <Stage
                width={stageWidth * maxSafeScale}
                height={stageHeight * maxSafeScale}
                onMouseDown={handleStart}
                onTouchStart={handleStart}
                onMouseEnter={handleMouseEnter}
                onMouseLeave={handleMouseLeave}
                onMouseMove={handleMove}
                onTouchMove={handleMove}
                onMouseUp={handleUp}
                onTouchEnd={handleUp}
              >
                <Layer listening={!showOriginal}>
                  <Group scaleX={maxSafeScale} scaleY={maxSafeScale}>
                    <Group x={groupOffsetX} y={groupOffsetY}>
                      {(isMasking || isAiEditing) &&
                        activeContainer &&
                        sortedSubMasks.map((subMask: SubMask) => {
                          const activeId = isMasking ? activeMaskId : activeAiSubMaskId;
                          const renderSubMask =
                            subMask.id === activeId && localInitialDrawParams
                              ? { ...subMask, parameters: localInitialDrawParams }
                              : subMask;

                          const isCleanup = isManualCleanup(renderSubMask.type);
                          const isThisSubMaskActive = renderSubMask.id === activeId;
                          const isActivelyDrawingThis = isThisSubMaskActive && isDrawing.current;
                          const isHoveringThisMarker = hoveredMarkerId === renderSubMask.id;

                          let showBrushStrokes = true;
                          if (isCleanup) {
                            showBrushStrokes =
                              isActivelyDrawingThis ||
                              isHoveringThisMarker ||
                              (isThisSubMaskActive && isMaskControlHovered);
                          }

                          return (
                            <MaskOverlay
                              adjustments={adjustments}
                              imageHeight={effectiveImageDimensions.height}
                              imageWidth={effectiveImageDimensions.width}
                              isSelected={renderSubMask.id === activeId}
                              isToolActive={isToolActive}
                              showBrushStrokes={showBrushStrokes}
                              key={renderSubMask.id}
                              onMaskInteractionEnd={handleMaskInteractionEnd}
                              onMaskInteractionStart={handleMaskInteractionStart}
                              onMaskMouseEnter={() => !isToolActive && setIsMaskHovered(true)}
                              onMaskMouseLeave={() => !isToolActive && setIsMaskHovered(false)}
                              onPreviewUpdate={handlePreviewUpdate}
                              onSelect={() =>
                                isMasking ? onSelectMask(renderSubMask.id) : onSelectAiSubMask(renderSubMask.id)
                              }
                              onUpdate={updateSubMask}
                              scale={imageRenderSize.scale}
                              subMask={renderSubMask}
                              offsetX={groupOffsetX}
                              offsetY={groupOffsetY}
                              stageScale={maxSafeScale}
                            />
                          );
                        })}

                      {isStrokeCleanupActive && isDrawing.current && currentLine.current && (
                        <Line
                          points={currentLine.current.points.flatMap(({ x, y }) => [x, y])}
                          stroke={
                            currentLine.current.tool === ToolType.Eraser
                              ? 'rgba(244, 63, 94, 0.28)'
                              : 'rgba(14, 165, 233, 0.28)'
                          }
                          strokeWidth={brushStageSize}
                          lineCap="round"
                          lineJoin="round"
                          listening={false}
                        />
                      )}
                      {previewBox && (
                        <Rect
                          x={Math.min(previewBox.start.x, previewBox.end.x)}
                          y={Math.min(previewBox.start.y, previewBox.end.y)}
                          width={Math.max(0.1, Math.abs(previewBox.end.x - previewBox.start.x))}
                          height={Math.max(0.1, Math.abs(previewBox.end.y - previewBox.start.y))}
                          stroke="#0ea5e9"
                          strokeWidth={2}
                          dash={[4, 4]}
                          listening={false}
                        />
                      )}
                      {isBrushActive &&
                        cursorPreview.visible &&
                        (!needsCleanupSample ||
                          (activeSubMask?.parameters?.sourceX !== undefined && !isCtrlPressed)) && (
                          <Circle
                            {...(brushCursorPreview.colorStops
                              ? {
                                  fillRadialGradientColorStops: brushCursorPreview.colorStops,
                                  fillRadialGradientEndPoint: { x: 0, y: 0 },
                                  fillRadialGradientEndRadius: brushCursorPreview.radius,
                                  fillRadialGradientStartPoint: { x: 0, y: 0 },
                                  fillRadialGradientStartRadius: 0,
                                }
                              : { fill: brushCursorPreview.fill })}
                            listening={false}
                            perfectDrawEnabled={false}
                            radius={brushCursorPreview.radius}
                            x={cursorPreview.x}
                            y={cursorPreview.y}
                          />
                        )}
                    </Group>
                  </Group>
                </Layer>
              </Stage>
            </div>
          )}
        </div>

        <div
          className="absolute inset-0 w-full h-full flex items-center justify-center transition-opacity duration-200"
          style={{
            opacity: isCropViewVisible ? 1 : 0,
            pointerEvents: isCropViewVisible ? 'auto' : 'none',
          }}
        >
          {cropPreviewUrl && uncroppedImageRenderSize && (
            <div
              className="crop-preview-canvas"
              onContextMenu={handleCropContextMenu}
              onDoubleClick={(event) => {
                if (isStraightenActive || isGuidedUprightActive) return;
                if (!(event.target instanceof Element) || !event.target.closest('.ReactCrop__crop-selection')) return;
                event.stopPropagation();
                useUIStore.getState().setRightPanel(Panel.Adjustments);
              }}
              style={{
                height: uncroppedImageRenderSize.height,
                position: 'relative',
                width: uncroppedImageRenderSize.width,
              }}
            >
              <ReactCrop
                aspect={adjustments.aspectRatio ?? undefined}
                className="camera-raw-crop"
                crop={crop ?? undefined}
                onChange={setCrop}
                onComplete={handleCropComplete}
                ruleOfThirds={false}
                renderSelectionAddon={() => {
                  const { width, height } = getCropDimensions();
                  if (width <= 0 || height <= 0) {
                    return null;
                  }
                  const showDenseGrid = isRotationActive && !isStraightenActive && !isGuidedUprightActive;
                  const visibleGuideMode =
                    isRotationActive || isStraightenActive || isGuidedUprightActive ? 'none' : cropGuideMode || 'none';
                  return (
                    <CropGuideOverlay
                      denseVisible={showDenseGrid}
                      height={height}
                      mode={visibleGuideMode}
                      rotation={cropGuideRotation || 0}
                      width={width}
                    />
                  );
                }}
              >
                <img
                  alt={t('editor.crop.title')}
                  onLoad={() => setDecodedCropPreview(true)}
                  ref={cropImageRef}
                  src={cropPreviewUrl}
                  style={{
                    display: 'block',
                    width: `${uncroppedImageRenderSize.width}px`,
                    height: `${uncroppedImageRenderSize.height}px`,
                    objectFit: 'contain',
                    transform: cropImageTransforms,
                    imageRendering: isMaxZoom ? 'pixelated' : 'auto',
                  }}
                />
              </ReactCrop>

              {cropGuideMenu && (
                <div
                  aria-label={t('editor.crop.tooltips.compositionOverlay')}
                  className="crop-guide-menu"
                  onContextMenu={(event) => event.preventDefault()}
                  onPointerDown={(event) => event.stopPropagation()}
                  ref={cropGuideMenuRef}
                  role="menu"
                  style={{ left: cropGuideMenu.x, top: cropGuideMenu.y }}
                >
                  <div className="crop-guide-menu-title">{t('editor.crop.tooltips.compositionOverlay')}</div>
                  <div className="crop-guide-menu-options">
                    {cropGuideOptions.map((guide) => {
                      const isActive = guide.id === (cropGuideMode || 'none');
                      return (
                        <button
                          aria-checked={isActive}
                          className={clsx('crop-guide-menu-item', guide.id === 'none' && 'is-separated')}
                          key={guide.id}
                          onClick={() => {
                            onCropGuideChange?.(guide.id);
                            setCropGuideMenu(null);
                          }}
                          role="menuitemradio"
                          type="button"
                        >
                          <Check aria-hidden="true" className={clsx(!isActive && 'opacity-0')} size={13} />
                          <span>{guide.label}</span>
                        </button>
                      );
                    })}
                  </div>
                  <div className="crop-guide-menu-shortcuts" aria-hidden="true">
                    <span>{t('editor.crop.tooltips.cycleGuides')}</span>
                    <kbd>{cropGuideCycleShortcut}</kbd>
                    <span>{t('editor.crop.tooltips.rotateGuide')}</span>
                    <kbd>{cropGuideRotateShortcut}</kbd>
                  </div>
                </div>
              )}

              {isStraightenActive && (
                <Stage
                  height={uncroppedImageRenderSize.height}
                  onMouseDown={handleStraightenMouseDown}
                  onTouchStart={handleStraightenMouseDown}
                  onMouseLeave={handleStraightenMouseLeave}
                  onMouseMove={handleStraightenMouseMove}
                  onTouchMove={handleStraightenMouseMove}
                  onMouseUp={handleStraightenMouseUp}
                  onTouchEnd={handleStraightenMouseUp}
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    zIndex: 10,
                    cursor: 'crosshair',
                    touchAction: 'none',
                  }}
                  width={uncroppedImageRenderSize.width}
                >
                  <Layer>
                    {straightenLine && (
                      <Line
                        dash={[4, 4]}
                        listening={false}
                        points={[
                          straightenLine.start.x,
                          straightenLine.start.y,
                          straightenLine.end.x,
                          straightenLine.end.y,
                        ]}
                        stroke="rgb(211, 157, 106)"
                        strokeWidth={2}
                      />
                    )}
                  </Layer>
                </Stage>
              )}

              {isGuidedUprightActive && (
                <Stage
                  height={uncroppedImageRenderSize.height}
                  onMouseDown={handleUprightGuideMouseDown}
                  onTouchStart={handleUprightGuideMouseDown}
                  onMouseLeave={handleUprightGuideMouseLeave}
                  onMouseMove={handleUprightGuideMouseMove}
                  onTouchMove={handleUprightGuideMouseMove}
                  onMouseUp={handleUprightGuideMouseUp}
                  onTouchEnd={handleUprightGuideMouseUp}
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    zIndex: 11,
                    cursor: uprightGuides.length >= 4 ? 'not-allowed' : 'crosshair',
                    touchAction: 'none',
                  }}
                  width={uncroppedImageRenderSize.width}
                >
                  <Layer>
                    {displayedUprightGuides.map((guide, index) => {
                      const color = guide.axis === 'vertical' ? 'rgb(211, 157, 106)' : 'rgb(101, 184, 201)';
                      const points = [guide.start.x, guide.start.y, guide.end.x, guide.end.y];
                      return (
                        <Group key={guide.id} listening={false}>
                          <Line points={points} stroke="rgba(0, 0, 0, 0.72)" strokeWidth={5} />
                          <Line points={points} stroke={color} strokeWidth={2} />
                          <Circle
                            fill={color}
                            radius={4}
                            stroke="rgba(0, 0, 0, 0.72)"
                            strokeWidth={1.5}
                            x={guide.start.x}
                            y={guide.start.y}
                          />
                          <Circle
                            fill={color}
                            radius={4}
                            stroke="rgba(0, 0, 0, 0.72)"
                            strokeWidth={1.5}
                            x={guide.end.x}
                            y={guide.end.y}
                          />
                          <Text
                            fill="white"
                            fontSize={11}
                            fontStyle="bold"
                            shadowColor="black"
                            shadowBlur={2}
                            text={`${guide.axis === 'vertical' ? 'V' : 'H'}${index + 1}`}
                            x={(guide.start.x + guide.end.x) / 2 + 6}
                            y={(guide.start.y + guide.end.y) / 2 + 6}
                          />
                        </Group>
                      );
                    })}
                    {uprightGuideDraft && (
                      <Line
                        dash={[6, 4]}
                        listening={false}
                        points={[
                          uprightGuideDraft.start.x,
                          uprightGuideDraft.start.y,
                          uprightGuideDraft.end.x,
                          uprightGuideDraft.end.y,
                        ]}
                        stroke="rgb(211, 157, 106)"
                        strokeWidth={2}
                      />
                    )}
                  </Layer>
                </Stage>
              )}
            </div>
          )}
        </div>
      </div>
    );
  },
);

export default ImageCanvas;
