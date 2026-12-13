import { useState, useMemo, useCallback } from 'react';
import {
  ExportBitDepth,
  ExportColorSpace,
  ExportPreset,
  FileFormats,
  WatermarkAnchor,
} from '../components/ui/ExportImportProperties';
import { DEFAULT_WATERMARK_PATH, normalizeWatermarkPath } from '../features/export/watermark';

const WATERMARK_ANCHORS = new Set<string>(Object.values(WatermarkAnchor));

export function useExportSettings() {
  const [fileFormat, setFileFormatState] = useState('jpeg');
  const [bitDepth, setBitDepth] = useState<ExportBitDepth>(8);
  const [colorSpace, setColorSpace] = useState<ExportColorSpace>('srgb');
  const [jpegQuality, setJpegQuality] = useState(90);
  const [enableResize, setEnableResize] = useState(false);
  const [resizeMode, setResizeMode] = useState('longEdge');
  const [resizeValue, setResizeValue] = useState(2048);
  const [dontEnlarge, setDontEnlarge] = useState(true);
  const [keepMetadata, setKeepMetadata] = useState(true);
  const [preserveTimestamps, setPreserveTimestamps] = useState(false);
  const [stripGps, setStripGps] = useState(true);
  const [exportMasks, setExportMasks] = useState(false);
  const [preserveFolders, setPreserveFolders] = useState(false);
  const [filenameTemplate, setFilenameTemplate] = useState('{original_filename}_edited');
  const [enableWatermark, setEnableWatermark] = useState(false);
  const [watermarkPath, setWatermarkPath] = useState(DEFAULT_WATERMARK_PATH);
  const [watermarkAnchor, setWatermarkAnchor] = useState<WatermarkAnchor>(WatermarkAnchor.Center);
  const [watermarkScale, setWatermarkScale] = useState(10);
  const [watermarkSpacing, setWatermarkSpacing] = useState(5);
  const [watermarkOpacity, setWatermarkOpacity] = useState(80);
  const [dpi, setDpi] = useState(300);
  const [outputSharpening, setOutputSharpening] = useState<'none' | 'screen' | 'matte' | 'glossy'>('none');
  const [outputSharpeningAmount, setOutputSharpeningAmount] = useState<'low' | 'standard' | 'high'>('standard');
  const [hdrOutput, setHdrOutput] = useState(false);

  const setFileFormat = useCallback((format: string) => {
    setFileFormatState(format);
    setBitDepth(format === FileFormats.Png || format === FileFormats.Tiff || format === FileFormats.Dng ? 16 : 8);
  }, []);

  const handleApplyPreset = useCallback((preset: ExportPreset) => {
    const usesLegacyEmptyWatermark = !preset.watermarkPath;
    setFileFormatState(preset.fileFormat);
    setColorSpace(preset.colorSpace ?? 'srgb');
    setBitDepth(
      (preset.bitDepth ??
        (preset.fileFormat === FileFormats.Png || preset.fileFormat === FileFormats.Tiff ? 16 : 8)) === 16 &&
        (preset.fileFormat === FileFormats.Png || preset.fileFormat === FileFormats.Tiff)
        ? 16
        : 8,
    );
    setJpegQuality(preset.jpegQuality);
    setEnableResize(preset.enableResize);
    setResizeMode(preset.resizeMode);
    setResizeValue(preset.resizeValue);
    setDontEnlarge(preset.dontEnlarge);
    setKeepMetadata(preset.keepMetadata);
    setPreserveTimestamps(preset.preserveTimestamps ?? false);
    setStripGps(preset.stripGps);
    setExportMasks(preset.exportMasks ?? false);
    setPreserveFolders(preset.preserveFolders ?? false);
    setFilenameTemplate(preset.filenameTemplate);
    setEnableWatermark(preset.enableWatermark);
    setWatermarkPath(normalizeWatermarkPath(preset.watermarkPath));
    setWatermarkAnchor(
      !usesLegacyEmptyWatermark && WATERMARK_ANCHORS.has(preset.watermarkAnchor)
        ? (preset.watermarkAnchor as WatermarkAnchor)
        : WatermarkAnchor.Center,
    );
    setWatermarkScale(preset.watermarkScale ?? 10);
    setWatermarkSpacing(preset.watermarkSpacing ?? 5);
    setWatermarkOpacity(usesLegacyEmptyWatermark ? 80 : (preset.watermarkOpacity ?? 80));
    setDpi(preset.dpi ?? 300);
    setOutputSharpening(preset.outputSharpening ?? 'none');
    setOutputSharpeningAmount(preset.outputSharpeningAmount ?? 'standard');
    setHdrOutput(preset.hdrOutput ?? false);
  }, []);

  const currentSettingsObject = useMemo(
    () => ({
      fileFormat,
      bitDepth,
      colorSpace,
      jpegQuality,
      enableResize,
      resizeMode,
      resizeValue,
      dontEnlarge,
      keepMetadata,
      preserveTimestamps,
      stripGps,
      exportMasks,
      preserveFolders,
      filenameTemplate,
      enableWatermark,
      watermarkPath,
      watermarkAnchor,
      watermarkScale,
      watermarkSpacing,
      watermarkOpacity,
      dpi,
      outputSharpening,
      outputSharpeningAmount,
      hdrOutput,
    }),
    [
      fileFormat,
      bitDepth,
      colorSpace,
      jpegQuality,
      enableResize,
      resizeMode,
      resizeValue,
      dontEnlarge,
      keepMetadata,
      preserveTimestamps,
      stripGps,
      exportMasks,
      preserveFolders,
      filenameTemplate,
      enableWatermark,
      watermarkPath,
      watermarkAnchor,
      watermarkScale,
      watermarkSpacing,
      watermarkOpacity,
      dpi,
      outputSharpening,
      outputSharpeningAmount,
      hdrOutput,
    ],
  );

  return {
    fileFormat,
    setFileFormat,
    bitDepth,
    setBitDepth,
    colorSpace,
    setColorSpace,
    jpegQuality,
    setJpegQuality,
    enableResize,
    setEnableResize,
    resizeMode,
    setResizeMode,
    resizeValue,
    setResizeValue,
    dontEnlarge,
    setDontEnlarge,
    keepMetadata,
    setKeepMetadata,
    preserveTimestamps,
    setPreserveTimestamps,
    stripGps,
    setStripGps,
    exportMasks,
    setExportMasks,
    preserveFolders,
    setPreserveFolders,
    filenameTemplate,
    setFilenameTemplate,
    enableWatermark,
    setEnableWatermark,
    watermarkPath,
    setWatermarkPath,
    watermarkAnchor,
    setWatermarkAnchor,
    watermarkScale,
    setWatermarkScale,
    watermarkSpacing,
    setWatermarkSpacing,
    watermarkOpacity,
    setWatermarkOpacity,
    dpi,
    setDpi,
    outputSharpening,
    setOutputSharpening,
    outputSharpeningAmount,
    setOutputSharpeningAmount,
    hdrOutput,
    setHdrOutput,
    handleApplyPreset,
    currentSettingsObject,
  };
}
