import { Progress } from './AppProperties';

export const EXPORT_TIMEOUT = 4000;
export const IMPORT_TIMEOUT = 5000;

export enum FileFormats {
  Jpeg = 'jpeg',
  Png = 'png',
  Tiff = 'tiff',
  Webp = 'webp',
  Jxl = 'jxl',
  Avif = 'avif',
  Dng = 'dng',
  Cube = 'cube',
}

export const FILE_FORMATS: Array<FileFormat> = [
  { id: FileFormats.Jpeg, name: 'JPEG', extensions: ['jpg', 'jpeg'] },
  { id: FileFormats.Png, name: 'PNG', extensions: ['png'] },
  { id: FileFormats.Tiff, name: 'TIFF', extensions: ['tiff'] },
  { id: FileFormats.Webp, name: 'WebP', extensions: ['webp'] },
  { id: FileFormats.Jxl, name: 'JPEG XL', extensions: ['jxl'] },
  { id: FileFormats.Avif, name: 'AVIF', extensions: ['avif'] },
  { id: FileFormats.Dng, name: 'DNG (Linear)', extensions: ['dng'] },
  { id: FileFormats.Cube, name: 'CUBE LUT', extensions: ['cube'] },
];

export const FILENAME_VARIABLES: Array<string> = [
  '{original_filename}',
  '{sequence}',
  '{YYYY}',
  '{MM}',
  '{DD}',
  '{hh}',
  '{mm}',
];

export type ExportBitDepth = 8 | 16;
export type ExportColorSpace = 'srgb' | 'display-p3' | 'rec2020';

export interface ExportSettings {
  bitDepth?: ExportBitDepth;
  colorSpace?: ExportColorSpace;
  embedColorProfile?: boolean;
  filenameTemplate: string | null;
  jpegQuality: number;
  keepMetadata: boolean;
  metadataOverrides?: ExportMetadataOverrides | null;
  preserveTimestamps: boolean;
  resize: {
    mode: string;
    value: number;
    dontEnlarge: boolean;
  } | null;
  stripGps: boolean;
  watermark: WatermarkSettings | null;
  exportMasks?: boolean;
  preserveFolders?: boolean;
  dpi?: number;
  outputSharpening?: 'none' | 'screen' | 'matte' | 'glossy';
  outputSharpeningAmount?: 'low' | 'standard' | 'high';
  hdrOutput?: boolean;
}

export interface ExportMetadataOverrides {
  artist?: string | null;
  contact?: string | null;
  copyright?: string | null;
  description?: string | null;
}

export enum WatermarkAnchor {
  TopLeft = 'topLeft',
  TopCenter = 'topCenter',
  TopRight = 'topRight',
  CenterLeft = 'centerLeft',
  Center = 'center',
  CenterRight = 'centerRight',
  BottomLeft = 'bottomLeft',
  BottomCenter = 'bottomCenter',
  BottomRight = 'bottomRight',
}

export interface WatermarkSettings {
  path: string;
  anchor: WatermarkAnchor;
  scale: number;
  spacing: number;
  opacity: number;
}

export interface ExportState {
  errorMessage: string;
  progress: Progress & {
    elapsedMs?: number;
    success?: boolean;
    profile?: {
      iso: number | null;
      sensorVersion: number | null;
      cacheHit: boolean;
      neuralBackend: 'metal' | 'cpu' | null;
      metalChromaStrips?: number;
      metalLumaStrips?: number;
      metalDetailStrips?: number;
      bayerGpuWaitUs?: number;
      renderGpuWaitUs?: number;
      releasedInputBytes?: number;
      gpuProcessorBuilt?: boolean;
      rgbFallback?: boolean;
      overlapUs?: number;
      stagesUs: Partial<
        Record<
          | 'sourceOpen'
          | 'rawRead'
          | 'bayer'
          | 'bayerDenoise'
          | 'rgbDenoise'
          | 'luma'
          | 'chroma'
          | 'detail'
          | 'color'
          | 'gpuPrepare'
          | 'gpuRender'
          | 'outputWait'
          | 'output'
          | 'other',
          number
        >
      >;
    };
  };
  status: Status;
}

export interface FileFormat {
  extensions: Array<string>;
  id: string;
  name: string;
}

export interface ImportState {
  errorMessage: string;
  path?: string;
  progress?: Progress;
  status: Status;
}

export enum Status {
  Cancelled = 'cancelled',
  Cancelling = 'cancelling',
  Exporting = 'exporting',
  Error = 'error',
  Idle = 'idle',
  Importing = 'importing',
  Success = 'success',
}

export interface ExportPreset {
  id: string;
  name: string;
  fileFormat: string;
  bitDepth?: ExportBitDepth;
  colorSpace?: ExportColorSpace;
  jpegQuality: number;
  enableResize: boolean;
  resizeMode: string;
  resizeValue: number;
  dontEnlarge: boolean;
  keepMetadata: boolean;
  preserveTimestamps: boolean;
  stripGps: boolean;
  exportMasks?: boolean;
  preserveFolders?: boolean;
  filenameTemplate: string;
  enableWatermark: boolean;
  watermarkPath: string | null;
  watermarkAnchor: string;
  watermarkScale: number;
  watermarkSpacing: number;
  watermarkOpacity: number;
  dpi?: number;
  outputSharpening?: 'none' | 'screen' | 'matte' | 'glossy';
  outputSharpeningAmount?: 'low' | 'standard' | 'high';
  hdrOutput?: boolean;
  lastExportPath?: string;
}
