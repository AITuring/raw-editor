import { Crop } from 'react-image-crop';
import { SubMask } from '../../components/panel/right/Masks';
import type { WhiteBalanceMode } from '../whiteBalance';
import { PasteMode } from './enums';

export const RAW_PROCESS_VERSIONS = [
  27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1,
] as const;

export interface CopyPasteSettings {
  mode: PasteMode;
  includedAdjustments: Array<string>;
  knownAdjustments: Array<string>;
  autoSync: boolean;
}

export interface ColorCalibration {
  shadowsTint: number;
  redHue: number;
  redSaturation: number;
  greenHue: number;
  greenSaturation: number;
  blueHue: number;
  blueSaturation: number;
}

export interface ParametricCurveSettings {
  darks: number;
  shadows: number;
  highlights: number;
  lights: number;
  whiteLevel: number;
  blackLevel: number;
  split1: number;
  split2: number;
  split3: number;
}

export interface ParametricCurve {
  [index: string]: ParametricCurveSettings;
  blue: ParametricCurveSettings;
  green: ParametricCurveSettings;
  luma: ParametricCurveSettings;
  red: ParametricCurveSettings;
}

export interface PointColorSwatchItem {
  id: string;
  hex: string;
  srcHue: number;
  srcSat: number;
  srcLum: number;
  range: number;
  hueShift: number;
  satShift: number;
  lumShift: number;
  enabled: boolean;
}

export interface Adjustments {
  [index: string]: any;
  aiPatches: Array<AiPatch>;
  aspectRatio: number | null;
  blacks: number;
  brightness: number;
  centré: number;
  clarity: number;
  chromaticAberrationBlueYellow: number;
  defringePurple: number;
  defringeGreen: number;
  chromaticAberrationRedCyan: number;
  colorCalibration: ColorCalibration;
  colorGrading: ColorGradingProps;
  colorNoiseReduction: number;
  contrast: number;
  constrainCrop: boolean;
  curves: Curves;
  pointCurves?: Curves;
  parametricCurve?: ParametricCurve;
  curveMode?: 'point' | 'parametric';
  crop: Crop | null;
  dehaze: number;
  exposure: number;
  flipHorizontal: boolean;
  flipVertical: boolean;
  flareAmount: number;
  glowAmount: number;
  grainAmount: number;
  grainRoughness: number;
  grainSize: number;
  halationAmount: number;
  highlights: number;
  hsl: Hsl;
  hue: number;
  lensBlurAmount: number;
  lensBlurDiffusion: number;
  lensBlurCatEye?: number;
  lensBlurBoost?: number;
  lensBlurShape: 'circle' | 'pentagon' | 'hexagon' | 'octagon' | 'ring';
  lensBlurDepthMap: string | null;
  lensBlurEnabled: boolean;
  lensBlurMaxDepth: number;
  lensBlurMaxFade: number;
  lensBlurMinDepth: number;
  lensBlurMinFade: number;
  lensCorrectionMode: 'auto' | 'manual';
  lensDistortionAmount: number;
  lensVignetteAmount: number;
  lensTcaAmount: number;
  lensDistortionEnabled: boolean;
  lensTcaEnabled: boolean;
  lensVignetteEnabled: boolean;
  lensDistortionParams: {
    k1: number;
    k2: number;
    k3: number;
    model: number;
    tca_vr: number;
    tca_vb: number;
    vig_k1: number;
    vig_k2: number;
    vig_k3: number;
  } | null;
  lensMaker: string | null;
  lensModel: string | null;
  lumaNoiseReduction: number;
  lutData?: string | null;
  lutIntensity?: number;
  lutName?: string | null;
  lutPath?: string | null;
  lutLayers?: Array<{
    id: string;
    path: string;
    name: string;
    intensity: number;
    enabled: boolean;
  }>;
  lutSize?: number;
  masks: Array<MaskContainer>;
  orientationSteps: number;
  rotation: number;
  saturation: number;
  sectionVisibility: SectionVisibility;
  shadows: number;
  sharpness: number;
  sharpnessThreshold: number;
  showClipping: boolean;
  clippingWarnings?: { shadows: boolean; highlights: boolean };
  showSharpnessMask?: boolean;
  pointColor?: PointColorSwatchItem[];
  pointColorPreviewIndex?: number;
  structure: number;
  temperature: number;
  tint: number;
  whiteBalanceMode: WhiteBalanceMode;
  toneMapper: 'agx' | 'basic';
  blackAndWhite?: boolean;
  processVersion?: (typeof RAW_PROCESS_VERSIONS)[number];
  hdrMode?: boolean;
  hdrSdrPreview?: boolean;
  hdrVisualizeRanges?: boolean;
  hdrSdrRenditionGain?: number;
  sharpeningRadius?: number;
  sharpeningDetail?: number;
  lumaNoiseReductionDetail?: number;
  lumaNoiseReductionContrast?: number;
  colorNoiseReductionDetail?: number;
  colorNoiseReductionSmoothness?: number;
  rawDetails?: boolean;
  cameraProfile?: 'standard' | 'neutral' | 'vivid' | 'landscape' | 'portrait' | 'monochrome';
  cameraProfileAmount?: number;
  dcpProfilePath?: string | null;
  dcpStyle?: 'calibration' | 'look' | 'full';
  defringePurpleHueLo?: number;
  defringePurpleHueHi?: number;
  defringeGreenHueLo?: number;
  defringeGreenHueHi?: number;
  vignetteStyle?: 'highlight_priority' | 'color_priority' | 'paint_overlay';
  vignetteHighlights?: number;
  glowStyle?: 'classic' | 'orton' | 'dreamy' | 'mist' | 'soft_focus';
  transformDistortion: number;
  transformProjection: number;
  transformVertical: number;
  transformHorizontal: number;
  transformRotate: number;
  transformAspect: number;
  transformScale: number;
  transformXOffset: number;
  transformYOffset: number;
  vibrance: number;
  vignetteAmount: number;
  vignetteFeather: number;
  vignetteMidpoint: number;
  vignetteRoundness: number;
  whites: number;
}

export interface AiPatch {
  id: string;
  isLoading: boolean;
  invert: boolean;
  name: string;
  patchData: any | null;
  prompt: string;
  subMasks: Array<SubMask>;
  visible: boolean;
}

export interface ColorGradingProps {
  [index: string]: number | HueSatLum;
  balance: number;
  blending: number;
  global: HueSatLum;
  highlights: HueSatLum;
  midtones: HueSatLum;
  shadows: HueSatLum;
}

export interface Coord {
  x: number;
  y: number;
}

export interface Curves {
  [index: string]: Array<Coord>;
  blue: Array<Coord>;
  green: Array<Coord>;
  luma: Array<Coord>;
  red: Array<Coord>;
}

export interface HueSatLum {
  hue: number;
  saturation: number;
  luminance: number;
}

interface Hsl {
  [index: string]: HueSatLum;
  aquas: HueSatLum;
  blues: HueSatLum;
  greens: HueSatLum;
  magentas: HueSatLum;
  oranges: HueSatLum;
  purples: HueSatLum;
  reds: HueSatLum;
  yellows: HueSatLum;
}

export interface MaskAdjustments {
  [index: string]: any;
  blacks: number;
  brightness: number;
  clarity: number;
  colorGrading: ColorGradingProps;
  colorNoiseReduction: number;
  contrast: number;
  curves: Curves;
  pointCurves?: Curves;
  parametricCurve?: ParametricCurve;
  curveMode?: 'point' | 'parametric';
  dehaze: number;
  exposure: number;
  flareAmount: number;
  glowAmount: number;
  halationAmount: number;
  highlights: number;
  hsl: Hsl;
  hue: number;
  id?: string;
  lumaNoiseReduction: number;
  saturation: number;
  sectionVisibility: SectionVisibility;
  shadows: number;
  sharpness: number;
  sharpnessThreshold: number;
  structure: number;
  temperature: number;
  tint: number;
  vibrance: number;
  whites: number;
}

export interface MaskContainer {
  adjustments: MaskAdjustments;
  id?: any;
  invert: boolean;
  name: string;
  opacity: number;
  subMasks: Array<SubMask>;
  visible: boolean;
}

export interface Sections {
  [index: string]: Array<string>;
  basic: Array<string>;
  curves: Array<string>;
  color: Array<string>;
  details: Array<string>;
  effects: Array<string>;
}

export interface SectionVisibility {
  [index: string]: boolean;
  basic: boolean;
  calibration: boolean;
  colorGrading: boolean;
  colorMixer: boolean;
  curves: boolean;
  color: boolean;
  details: boolean;
  effects: boolean;
  geometry: boolean;
  lensBlur: boolean;
  optics: boolean;
}
