import type { RawDefaults, SelectedImage } from '../components/ui/AppProperties';
import { v4 as uuidv4 } from 'uuid';
import { SubMask, SubMaskMode } from '../components/panel/right/Masks';
import {
  RAW_PROCESS_VERSIONS,
  type ParametricCurve,
  type Adjustments,
  type Coord,
  type Curves,
  type MaskContainer,
  type SectionVisibility,
} from './adjustments/types';
import {
  DEFAULT_PARAMETRIC_CURVE_SETTINGS,
  getDefaultParametricCurve,
  getDefaultCurves,
  INITIAL_MASK_ADJUSTMENTS,
  INITIAL_MASK_CONTAINER,
  INITIAL_ADJUSTMENTS,
} from './adjustments/defaults';

export {
  ActiveChannel,
  DisplayMode,
  PasteMode,
  BasicAdjustment,
  ColorAdjustment,
  ColorGrading,
  DetailsAdjustment,
  Effect,
  CreativeAdjustment,
  TransformAdjustment,
  LensAdjustment,
} from './adjustments/enums';
export type {
  CopyPasteSettings,
  ColorCalibration,
  ParametricCurveSettings,
  ParametricCurve,
  Adjustments,
  AiPatch,
  Coord,
  Curves,
  HueSatLum,
  MaskAdjustments,
  MaskContainer,
  Sections,
  SectionVisibility,
} from './adjustments/types';
export { COLOR_LABELS } from './adjustments/colorLabels';
export type { Color } from './adjustments/colorLabels';
export {
  DEFAULT_PARAMETRIC_CURVE_SETTINGS,
  getDefaultParametricCurve,
  getDefaultCurves,
  DEFAULT_PARAMETRIC_CURVE,
  INITIAL_MASK_ADJUSTMENTS,
  INITIAL_MASK_CONTAINER,
  INITIAL_ADJUSTMENTS,
} from './adjustments/defaults';
export {
  ADJUSTMENT_GROUPS,
  COPYABLE_ADJUSTMENT_KEYS,
  ADJUSTMENT_SECTIONS,
  CAMERA_RAW_ADJUSTMENT_SECTIONS,
} from './adjustments/sections';
export type { AdjustmentGroup } from './adjustments/sections';

const deepCloneCurves = (curves: any): Curves => ({
  blue: curves?.blue?.map((p: Coord) => ({ ...p })) || [
    { x: 0, y: 0 },
    { x: 255, y: 255 },
  ],
  green: curves?.green?.map((p: Coord) => ({ ...p })) || [
    { x: 0, y: 0 },
    { x: 255, y: 255 },
  ],
  luma: curves?.luma?.map((p: Coord) => ({ ...p })) || [
    { x: 0, y: 0 },
    { x: 255, y: 255 },
  ],
  red: curves?.red?.map((p: Coord) => ({ ...p })) || [
    { x: 0, y: 0 },
    { x: 255, y: 255 },
  ],
});

const deepCloneParametric = (pCurve: any): ParametricCurve => ({
  luma: { ...DEFAULT_PARAMETRIC_CURVE_SETTINGS, ...(pCurve?.luma || {}) },
  red: { ...DEFAULT_PARAMETRIC_CURVE_SETTINGS, ...(pCurve?.red || {}) },
  green: { ...DEFAULT_PARAMETRIC_CURVE_SETTINGS, ...(pCurve?.green || {}) },
  blue: { ...DEFAULT_PARAMETRIC_CURVE_SETTINGS, ...(pCurve?.blue || {}) },
});

export const normalizeLoadedAdjustments = (loadedAdjustments: Adjustments): any => {
  if (!loadedAdjustments) {
    return INITIAL_ADJUSTMENTS;
  }

  const normalizeSubMasks = (subMasks: any[]) => {
    return (subMasks || []).map((subMask: Partial<SubMask>) => ({
      visible: true,
      mode: SubMaskMode.Additive,
      invert: false,
      opacity: 100,
      ...subMask,
    }));
  };

  const normalizedMasks = (loadedAdjustments.masks || []).map((maskContainer: MaskContainer) => {
    const containerAdjustments = maskContainer.adjustments || {};
    const normalizedSubMasks = normalizeSubMasks(maskContainer.subMasks);

    return {
      ...INITIAL_MASK_CONTAINER,
      id: maskContainer.id || uuidv4(),
      ...maskContainer,
      adjustments: {
        ...INITIAL_MASK_ADJUSTMENTS,
        ...containerAdjustments,
        flareAmount: containerAdjustments.flareAmount ?? INITIAL_MASK_ADJUSTMENTS.flareAmount,
        glowAmount: containerAdjustments.glowAmount ?? INITIAL_MASK_ADJUSTMENTS.glowAmount,
        halationAmount: containerAdjustments.halationAmount ?? INITIAL_MASK_ADJUSTMENTS.halationAmount,
        hue: containerAdjustments.hue ?? INITIAL_MASK_ADJUSTMENTS.hue,
        colorGrading: { ...INITIAL_MASK_ADJUSTMENTS.colorGrading, ...(containerAdjustments.colorGrading || {}) },
        hsl: { ...INITIAL_MASK_ADJUSTMENTS.hsl, ...(containerAdjustments.hsl || {}) },
        curves: containerAdjustments.curves ? deepCloneCurves(containerAdjustments.curves) : getDefaultCurves(),
        pointCurves: containerAdjustments.pointCurves
          ? deepCloneCurves(containerAdjustments.pointCurves)
          : getDefaultCurves(),
        parametricCurve: containerAdjustments.parametricCurve
          ? deepCloneParametric(containerAdjustments.parametricCurve)
          : getDefaultParametricCurve(),
        curveMode: containerAdjustments.curveMode || INITIAL_MASK_ADJUSTMENTS.curveMode,
        sectionVisibility: {
          ...INITIAL_MASK_ADJUSTMENTS.sectionVisibility,
          ...(containerAdjustments.sectionVisibility || {}),
        },
        sharpnessThreshold: containerAdjustments.sharpnessThreshold ?? INITIAL_MASK_ADJUSTMENTS.sharpnessThreshold,
      },
      subMasks: normalizedSubMasks,
    };
  });

  const normalizedAiPatches = (loadedAdjustments.aiPatches || []).map((patch: any) => ({
    visible: true,
    ...patch,
    subMasks: normalizeSubMasks(patch.subMasks),
  }));

  const normalizedWhiteBalanceMode =
    loadedAdjustments.whiteBalanceMode ||
    ((loadedAdjustments.temperature ?? 0) !== 0 || (loadedAdjustments.tint ?? 0) !== 0 ? 'custom' : 'asShot');
  // Global Develop sections no longer expose per-section visibility toggles.
  // Migrate legacy sidecars to an always-active global pipeline so a hidden
  // stale flag cannot make an otherwise editable control appear unresponsive.
  // Mask containers keep their own visibility normalization above.
  const normalizedSectionVisibility: SectionVisibility = { ...INITIAL_ADJUSTMENTS.sectionVisibility };

  return {
    ...INITIAL_ADJUSTMENTS,
    ...loadedAdjustments,
    // Mirror Rust process_version. Older edits can predate the version field.
    processVersion: Object.keys(loadedAdjustments).every((key) =>
      ['showClipping', 'clippingWarnings', 'rating'].includes(key),
    )
      ? INITIAL_ADJUSTMENTS.processVersion
      : (RAW_PROCESS_VERSIONS.find((v) => v === loadedAdjustments.processVersion) ?? 2),
    dcpStyle:
      loadedAdjustments.dcpStyle === 'look'
        ? 'look'
        : loadedAdjustments.dcpStyle === 'full' || (loadedAdjustments.dcpStyle as unknown) === true
          ? 'full'
          : 'calibration',
    dcpProfilePath:
      loadedAdjustments.dcpProfilePath === '' ||
      (typeof loadedAdjustments.dcpProfilePath === 'string' && /\.dcp$/i.test(loadedAdjustments.dcpProfilePath))
        ? loadedAdjustments.dcpProfilePath
        : null,
    whiteBalanceMode: normalizedWhiteBalanceMode,
    flareAmount: loadedAdjustments.flareAmount ?? INITIAL_ADJUSTMENTS.flareAmount,
    glowAmount: loadedAdjustments.glowAmount ?? INITIAL_ADJUSTMENTS.glowAmount,
    halationAmount: loadedAdjustments.halationAmount ?? INITIAL_ADJUSTMENTS.halationAmount,
    lensBlurAmount: loadedAdjustments.lensBlurAmount ?? INITIAL_ADJUSTMENTS.lensBlurAmount,
    lensBlurDiffusion: loadedAdjustments.lensBlurDiffusion ?? INITIAL_ADJUSTMENTS.lensBlurDiffusion,
    lensBlurShape: loadedAdjustments.lensBlurShape ?? INITIAL_ADJUSTMENTS.lensBlurShape,
    lensBlurDepthMap: loadedAdjustments.lensBlurDepthMap ?? INITIAL_ADJUSTMENTS.lensBlurDepthMap,
    lensBlurEnabled: loadedAdjustments.lensBlurEnabled ?? INITIAL_ADJUSTMENTS.lensBlurEnabled,
    lensBlurMaxDepth: loadedAdjustments.lensBlurMaxDepth ?? INITIAL_ADJUSTMENTS.lensBlurMaxDepth,
    lensBlurMaxFade: loadedAdjustments.lensBlurMaxFade ?? INITIAL_ADJUSTMENTS.lensBlurMaxFade,
    lensBlurMinDepth: loadedAdjustments.lensBlurMinDepth ?? INITIAL_ADJUSTMENTS.lensBlurMinDepth,
    lensBlurMinFade: loadedAdjustments.lensBlurMinFade ?? INITIAL_ADJUSTMENTS.lensBlurMinFade,
    lensCorrectionMode:
      loadedAdjustments.lensCorrectionMode ||
      (loadedAdjustments.lensMaker && loadedAdjustments.lensModel ? 'manual' : 'auto'),
    lensMaker: loadedAdjustments.lensMaker ?? INITIAL_ADJUSTMENTS.lensMaker,
    lensModel: loadedAdjustments.lensModel ?? INITIAL_ADJUSTMENTS.lensModel,
    lensDistortionAmount: loadedAdjustments.lensDistortionAmount ?? INITIAL_ADJUSTMENTS.lensDistortionAmount,
    lensVignetteAmount: loadedAdjustments.lensVignetteAmount ?? INITIAL_ADJUSTMENTS.lensVignetteAmount,
    lensTcaAmount: loadedAdjustments.lensTcaAmount ?? INITIAL_ADJUSTMENTS.lensTcaAmount,
    lensDistortionEnabled: loadedAdjustments.lensDistortionEnabled ?? INITIAL_ADJUSTMENTS.lensDistortionEnabled,
    lensTcaEnabled: loadedAdjustments.lensTcaEnabled ?? INITIAL_ADJUSTMENTS.lensTcaEnabled,
    lensVignetteEnabled: loadedAdjustments.lensVignetteEnabled ?? INITIAL_ADJUSTMENTS.lensVignetteEnabled,
    lensDistortionParams: loadedAdjustments.lensDistortionParams ?? INITIAL_ADJUSTMENTS.lensDistortionParams,
    transformDistortion: loadedAdjustments.transformDistortion ?? INITIAL_ADJUSTMENTS.transformDistortion,
    transformProjection: loadedAdjustments.transformProjection ?? INITIAL_ADJUSTMENTS.transformProjection,
    transformVertical: loadedAdjustments.transformVertical ?? INITIAL_ADJUSTMENTS.transformVertical,
    transformHorizontal: loadedAdjustments.transformHorizontal ?? INITIAL_ADJUSTMENTS.transformHorizontal,
    transformRotate: loadedAdjustments.transformRotate ?? INITIAL_ADJUSTMENTS.transformRotate,
    transformAspect: loadedAdjustments.transformAspect ?? INITIAL_ADJUSTMENTS.transformAspect,
    transformScale: loadedAdjustments.transformScale ?? INITIAL_ADJUSTMENTS.transformScale,
    transformXOffset: loadedAdjustments.transformXOffset ?? INITIAL_ADJUSTMENTS.transformXOffset,
    transformYOffset: loadedAdjustments.transformYOffset ?? INITIAL_ADJUSTMENTS.transformYOffset,
    constrainCrop: loadedAdjustments.constrainCrop ?? INITIAL_ADJUSTMENTS.constrainCrop,
    colorCalibration: { ...INITIAL_ADJUSTMENTS.colorCalibration, ...(loadedAdjustments.colorCalibration || {}) },
    colorGrading: { ...INITIAL_ADJUSTMENTS.colorGrading, ...(loadedAdjustments.colorGrading || {}) },
    hsl: { ...INITIAL_ADJUSTMENTS.hsl, ...(loadedAdjustments.hsl || {}) },
    curves: loadedAdjustments.curves ? deepCloneCurves(loadedAdjustments.curves) : getDefaultCurves(),
    pointCurves: loadedAdjustments.pointCurves ? deepCloneCurves(loadedAdjustments.pointCurves) : getDefaultCurves(),
    parametricCurve: loadedAdjustments.parametricCurve
      ? deepCloneParametric(loadedAdjustments.parametricCurve)
      : getDefaultParametricCurve(),
    curveMode: loadedAdjustments.curveMode || INITIAL_ADJUSTMENTS.curveMode,
    masks: normalizedMasks,
    aiPatches: normalizedAiPatches,
    sectionVisibility: {
      ...normalizedSectionVisibility,
    },
    sharpnessThreshold: loadedAdjustments.sharpnessThreshold ?? INITIAL_ADJUSTMENTS.sharpnessThreshold,
  };
};

// Mirror the native sensor version. V1–V4 share one decoder. V21 changes
// edit units after decode and can therefore reuse V19 sensor data.
export function matchesRawRecipe(
  image: Pick<SelectedImage, 'loadedDcpProfilePath' | 'loadedDcpStyle' | 'loadedSensorProcessing'>,
  adjustments: Pick<Adjustments, 'dcpProfilePath' | 'dcpStyle' | 'processVersion'>,
) {
  const version = adjustments.processVersion ?? 2;
  return (
    (image.loadedDcpProfilePath ?? null) === (adjustments.dcpProfilePath ?? null) &&
    (version < 15 || image.loadedDcpStyle === (adjustments.dcpStyle ?? 'calibration')) &&
    (image.loadedSensorProcessing ?? 0) === (version === 21 ? 19 : version >= 5 ? version : 0)
  );
}

// The backend stores f32 values, while slider values use JavaScript numbers.
export function matchesRawDefaults(
  loaded: RawDefaults | null | undefined,
  saved: RawDefaults | null,
  choice: string | null | undefined,
) {
  if (!saved) return true;
  if (!loaded) return false;
  return (
    (choice != null || (loaded.dcpProfilePath ?? null) === (saved.dcpProfilePath ?? null)) &&
    (loaded.linearRawMode ?? 'auto') === (saved.linearRawMode ?? 'auto') &&
    Math.fround(loaded.rawHighlightCompression ?? 2.5) === Math.fround(saved.rawHighlightCompression ?? 2.5) &&
    Math.fround(loaded.rawPreprocessingColorNr ?? 0.5) === Math.fround(saved.rawPreprocessingColorNr ?? 0.5) &&
    Math.fround(loaded.rawPreprocessingSharpening ?? 0.35) === Math.fround(saved.rawPreprocessingSharpening ?? 0.35)
  );
}
