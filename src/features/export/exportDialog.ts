import type { Crop } from 'react-image-crop';
import { cropToPixels, getOrientedDimensions } from '../../utils/cropUtils';
import type {
  ExportBitDepth,
  ExportColorSpace,
  ExportMetadataOverrides,
  ExportSettings,
} from '../../components/ui/ExportImportProperties';

export type ExportDialogFormat = 'jpeg' | 'png' | 'tiff';
export type ExportMetadataMode = 'none' | 'copyright' | 'all';

export interface ExportDialogSource {
  detailPreviewSrc?: string | null;
  fileName: string;
  height: number;
  id?: string;
  previewSrc: string;
  width: number;
}

export interface ExportDialogSettings {
  artist: string;
  bitDepth: ExportBitDepth;
  contact: string;
  colorSpace: ExportColorSpace;
  copyright: string;
  description: string;
  embedColorProfile: boolean;
  format: ExportDialogFormat;
  hdrOutput: boolean;
  outputSharpening: NonNullable<ExportSettings['outputSharpening']>;
  outputSharpeningAmount: NonNullable<ExportSettings['outputSharpeningAmount']>;
  jpegQuality: number;
  metadataEditedFields: Record<'artist' | 'contact' | 'copyright' | 'description', boolean>;
  metadataMode: ExportMetadataMode;
  resizeHeight: number;
  resizePercent: number;
  resizeWidth: number;
  sourceHeight: number;
  sourceWidth: number;
  stripGps: boolean;
}

export interface ExportDialogResult extends ExportDialogSettings {
  backendSettings: ExportSettings;
}

export interface ExportMetadataEntry {
  key: string;
  value: string;
}

export const EXPORT_DIALOG_FORMATS: ReadonlyArray<{
  extensions: string[];
  id: ExportDialogFormat;
  label: string;
}> = [
  { id: 'jpeg', label: 'JPG', extensions: ['jpg', 'jpeg'] },
  { id: 'png', label: 'PNG', extensions: ['png'] },
  { id: 'tiff', label: 'TIFF', extensions: ['tif', 'tiff'] },
];

export function getEditorExportDimensions(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  crop?: Crop | null,
): { width: number; height: number } {
  const oriented = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);
  const full = {
    width: Math.max(1, Math.round(oriented.width) || 1),
    height: Math.max(1, Math.round(oriented.height) || 1),
  };
  if (!crop || ![crop.x, crop.y, crop.width, crop.height].every(Number.isFinite)) return full;

  // The native encoder rounds the crop before clipping it to the rotated image.
  const { x, y, width, height } = cropToPixels(crop, full.width, full.height);
  const left = Math.max(0, Math.round(x));
  const top = Math.max(0, Math.round(y));
  const croppedWidth = Math.min(Math.round(width), full.width - left);
  const croppedHeight = Math.min(Math.round(height), full.height - top);
  return croppedWidth > 0 && croppedHeight > 0 ? { width: croppedWidth, height: croppedHeight } : full;
}

export const supports16BitExport = (format: ExportDialogFormat): boolean => format === 'png' || format === 'tiff';

export const clampExportDimension = (value: number): number =>
  Math.max(1, Math.min(65_535, Math.round(Number.isFinite(value) ? value : 1)));

export const clampExportPercent = (value: number): number =>
  Math.max(1, Math.min(1_600, Math.round(Number.isFinite(value) ? value : 100)));

export const dimensionsFromPercent = (
  sourceWidth: number,
  sourceHeight: number,
  percent: number,
): { height: number; width: number } => {
  const scale = clampExportPercent(percent) / 100;
  return {
    width: clampExportDimension(sourceWidth * scale),
    height: clampExportDimension(sourceHeight * scale),
  };
};

export const heightFromWidth = (sourceWidth: number, sourceHeight: number, width: number): number =>
  clampExportDimension((clampExportDimension(width) * sourceHeight) / Math.max(1, sourceWidth));

export const widthFromHeight = (sourceWidth: number, sourceHeight: number, height: number): number =>
  clampExportDimension((clampExportDimension(height) * sourceWidth) / Math.max(1, sourceHeight));

/**
 * Gives the export dialog a fast, deliberately approximate size indication.
 * JPEG and PNG depend heavily on image detail, so the coefficients represent
 * photographic content rather than promising a byte-accurate result. TIFF is
 * emitted as uncompressed RGB and can therefore be estimated closely at the
 * selected bit depth.
 */
export const estimateExportFileSize = (
  format: ExportDialogFormat,
  width: number,
  height: number,
  jpegQuality: number,
  bitDepth: ExportBitDepth = 8,
): number => {
  const pixelCount = clampExportDimension(width) * clampExportDimension(height);
  const containerOverhead = 64 * 1_024;
  const bytesPerSample = bitDepth === 16 ? 2 : 1;

  if (format === 'tiff') return Math.round(pixelCount * 3 * bytesPerSample + containerOverhead);
  if (format === 'png') return Math.round(pixelCount * (bitDepth === 16 ? 2.8 : 1.45) + containerOverhead);

  const normalizedQuality = Math.max(0.01, Math.min(1, jpegQuality / 100));
  const highQualityPenalty = 0.55 * Math.pow(Math.max(0, (normalizedQuality - 0.9) / 0.1), 2);
  const bytesPerPixel = 0.08 + 0.55 * normalizedQuality + 0.4 * Math.pow(normalizedQuality, 3) + highQualityPenalty;
  return Math.round(pixelCount * bytesPerPixel + containerOverhead);
};

const metadataValueToString = (value: unknown): string => {
  if (typeof value === 'string') return value.trim();
  if (typeof value === 'number' || typeof value === 'boolean' || typeof value === 'bigint') {
    return String(value);
  }
  if (value === null || value === undefined) return '';
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
};

const METADATA_FIELD_ALIASES = {
  artist: ['Artist', 'Creator', 'Author'],
  contact: ['Contact', 'OwnerName'],
  copyright: ['Copyright'],
  description: ['ImageDescription', 'Description', 'Caption'],
} as const;

const removeMetadataAliases = (entries: Map<string, string>, aliases: readonly string[]) => {
  const normalizedAliases = new Set(aliases.map((alias) => alias.toLowerCase()));
  for (const key of entries.keys()) {
    if (normalizedAliases.has(key.toLowerCase())) entries.delete(key);
  }
};

/** Returns the metadata represented by the current export choices, not merely the source EXIF. */
export const buildExportMetadataEntries = (
  metadata: Record<string, unknown> | null | undefined,
  settings: ExportDialogSettings,
): ExportMetadataEntry[] => {
  if (settings.metadataMode === 'none') return [];

  if (settings.metadataMode === 'copyright') {
    return [
      { key: 'Artist', value: settings.artist.trim() },
      { key: 'Copyright', value: settings.copyright.trim() },
      { key: 'Contact', value: settings.contact.trim() },
    ].filter((entry) => entry.value.length > 0);
  }

  const entries = new Map<string, string>();
  for (const [key, rawValue] of Object.entries(metadata ?? {})) {
    if (settings.stripGps && key.toLowerCase().startsWith('gps')) continue;
    const value = metadataValueToString(rawValue);
    if (value) entries.set(key, value);
  }

  const editedFields = [
    ['artist', 'Artist'],
    ['copyright', 'Copyright'],
    ['contact', 'Contact'],
    ['description', 'ImageDescription'],
  ] as const;
  for (const [field, canonicalKey] of editedFields) {
    if (!settings.metadataEditedFields[field]) continue;
    removeMetadataAliases(entries, METADATA_FIELD_ALIASES[field]);
    const value = settings[field].trim();
    if (value) entries.set(canonicalKey, value);
  }

  return Array.from(entries, ([key, value]) => ({ key, value })).sort((a, b) =>
    a.key.localeCompare(b.key, undefined, { numeric: true, sensitivity: 'base' }),
  );
};

const normalizeOptionalText = (value: string): string | null => {
  const normalized = value.trim();
  return normalized.length > 0 ? normalized : null;
};

export const buildMetadataOverrides = (settings: ExportDialogSettings): ExportMetadataOverrides | null => {
  if (settings.metadataMode === 'none') return null;

  const exportText = (field: 'artist' | 'contact' | 'copyright' | 'description'): string | null => {
    if (settings.metadataMode === 'all') {
      return settings.metadataEditedFields[field] ? settings[field].trim() : null;
    }
    return normalizeOptionalText(settings[field]);
  };
  const overrides: ExportMetadataOverrides = {
    artist: exportText('artist'),
    contact: exportText('contact'),
    copyright: exportText('copyright'),
    description: settings.metadataMode === 'all' ? exportText('description') : null,
  };
  const hasExplicitAllMetadataEdit =
    settings.metadataMode === 'all' && Object.values(settings.metadataEditedFields).some(Boolean);
  return hasExplicitAllMetadataEdit || Object.values(overrides).some(Boolean) ? overrides : null;
};

export const buildBackendExportSettings = (
  settings: ExportDialogSettings,
  filenameTemplate: string | null,
): ExportSettings => {
  const widthChanged = settings.resizeWidth !== settings.sourceWidth;
  const heightChanged = settings.resizeHeight !== settings.sourceHeight;
  const hdrOutput = settings.format === 'jpeg' && settings.hdrOutput;
  const colorSpace = hdrOutput ? 'srgb' : settings.colorSpace;
  return {
    bitDepth: settings.bitDepth,
    colorSpace,
    hdrOutput,
    outputSharpening: settings.outputSharpening === 'none' ? undefined : settings.outputSharpening,
    outputSharpeningAmount: settings.outputSharpening === 'none' ? undefined : settings.outputSharpeningAmount,
    embedColorProfile: colorSpace !== 'srgb' || settings.embedColorProfile,
    filenameTemplate,
    jpegQuality: settings.jpegQuality,
    keepMetadata: settings.metadataMode === 'all',
    metadataOverrides: buildMetadataOverrides(settings),
    preserveTimestamps: false,
    resize:
      widthChanged || heightChanged
        ? {
            mode: widthChanged ? 'width' : 'height',
            value: clampExportDimension(widthChanged ? settings.resizeWidth : settings.resizeHeight),
            dontEnlarge: false,
          }
        : null,
    stripGps: settings.stripGps,
    watermark: null,
    exportMasks: false,
    preserveFolders: false,
  };
};

const readMetadataText = (metadata: Record<string, unknown> | null | undefined, aliases: readonly string[]): string => {
  if (!metadata) return '';
  const entries = Object.entries(metadata);
  for (const alias of aliases) {
    const match = entries.find(([key]) => key.toLowerCase() === alias.toLowerCase());
    if (match?.[1] !== null && match?.[1] !== undefined) return String(match[1]);
  }
  return '';
};

export const readExportMetadataFields = (metadata?: Record<string, unknown> | null) => ({
  artist: readMetadataText(metadata, METADATA_FIELD_ALIASES.artist),
  contact: readMetadataText(metadata, METADATA_FIELD_ALIASES.contact),
  copyright: readMetadataText(metadata, METADATA_FIELD_ALIASES.copyright),
  description: readMetadataText(metadata, METADATA_FIELD_ALIASES.description),
});

export const createInitialExportDialogSettings = (
  source: Pick<ExportDialogSource, 'height' | 'width'>,
  initialFormat: ExportDialogFormat,
  metadata?: Record<string, unknown> | null,
): ExportDialogSettings => ({
  ...readExportMetadataFields(metadata),
  bitDepth: initialFormat === 'jpeg' ? 8 : 16,
  colorSpace: 'srgb',
  embedColorProfile: true,
  hdrOutput: false,
  outputSharpening: 'none',
  outputSharpeningAmount: 'standard',
  format: initialFormat,
  jpegQuality: 95,
  metadataEditedFields: {
    artist: false,
    contact: false,
    copyright: false,
    description: false,
  },
  metadataMode: 'all',
  resizeHeight: clampExportDimension(source.height),
  resizePercent: 100,
  resizeWidth: clampExportDimension(source.width),
  sourceHeight: clampExportDimension(source.height),
  sourceWidth: clampExportDimension(source.width),
  stripGps: true,
});

export const exportDialogExtension = (format: ExportDialogFormat): string =>
  EXPORT_DIALOG_FORMATS.find((candidate) => candidate.id === format)?.extensions[0] ?? 'jpg';

export const ensureExportPathExtension = (outputPath: string, format: ExportDialogFormat): string => {
  const candidate = EXPORT_DIALOG_FORMATS.find((entry) => entry.id === format);
  const canonicalExtension = candidate?.extensions[0] ?? 'jpg';
  const separatorIndex = Math.max(outputPath.lastIndexOf('/'), outputPath.lastIndexOf('\\'));
  const extensionIndex = outputPath.lastIndexOf('.');
  const currentExtension =
    extensionIndex > separatorIndex + 1 ? outputPath.slice(extensionIndex + 1).toLowerCase() : '';

  if (candidate?.extensions.includes(currentExtension)) return outputPath;
  const stem = extensionIndex > separatorIndex + 1 ? outputPath.slice(0, extensionIndex) : outputPath;
  return `${stem}.${canonicalExtension}`;
};

export const buildSuggestedExportPath = (sourcePath: string, suffix: string, format: ExportDialogFormat): string => {
  const physicalPath = sourcePath.split('?vc=')[0];
  const separatorIndex = Math.max(physicalPath.lastIndexOf('/'), physicalPath.lastIndexOf('\\'));
  const parent = separatorIndex >= 0 ? physicalPath.slice(0, separatorIndex + 1) : '';
  const fileName = separatorIndex >= 0 ? physicalPath.slice(separatorIndex + 1) : physicalPath;
  const extensionIndex = fileName.lastIndexOf('.');
  const stem = extensionIndex > 0 ? fileName.slice(0, extensionIndex) : fileName || 'image';
  return `${parent}${stem}${suffix}.${exportDialogExtension(format)}`;
};
