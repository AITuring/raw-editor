import { useState, useEffect, useRef, useMemo, useCallback } from 'react';
import { save, open } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { FileInput, CheckCircle, XCircle, Loader, Ban, ChevronDown, ChevronRight, Settings } from 'lucide-react';
import { motion, AnimatePresence } from 'framer-motion';
import { useTranslation } from 'react-i18next';
import debounce from 'lodash.debounce';
import Switch from '../../ui/Switch';
import Button from '../../ui/Button';
import Dropdown from '../../ui/Dropdown';
import Slider from '../../ui/Slider';
import ImagePicker from '../../ui/ImagePicker';
import TaskProgress from '../../ui/TaskProgress';
import {
  ExportPreset,
  ExportSettings,
  FileFormat,
  FILE_FORMATS,
  FILENAME_VARIABLES,
  Status,
  ExportState,
  FileFormats,
  WatermarkAnchor,
} from '../../ui/ExportImportProperties';
import { Invokes, SelectedImage, AppSettings, Panel } from '../../ui/AppProperties';
import ExportPresetsList from '../../ui/ExportPresetsList';
import { useExportSettings } from '../../../hooks/useExportSettings';
import { useOsPlatform } from '../../../hooks/useOsPlatform';
import Text from '../../ui/Text';
import { TextColors, TextVariants, TextWeights } from '../../../types/typography';
import { useEditorStore } from '../../../store/useEditorStore';
import { useProcessStore } from '../../../store/useProcessStore';
import { useUIStore } from '../../../store/useUIStore';
import {
  DEFAULT_WATERMARK_PATH,
  getWatermarkPreviewUrl,
  isDefaultWatermarkPath,
  normalizeWatermarkPath,
} from '../../../features/export/watermark';
import { Section } from './ExportPanel/Section';
import { WatermarkPreview } from './ExportPanel/WatermarkPreview';

interface ExportPanelProps {
  exportState: ExportState;
  multiSelectedPaths: Array<string>;
  selectedImage: SelectedImage | null;
  setExportState(state: any): void;
  appSettings: AppSettings | null;
  onSettingsChange: (settings: AppSettings) => void;
  rootPaths: string[];
  isVisible?: boolean;
  onClose?: () => void;
}

const formatBytes = (bytes: number, t: any, decimals = 2) => {
  if (!+bytes) return `0 ${t('export.bytes.bytes')}`;
  const k = 1024;
  const dm = decimals < 0 ? 0 : decimals;
  const sizes = [
    t('export.bytes.bytes'),
    t('export.bytes.kb'),
    t('export.bytes.mb'),
    t('export.bytes.gb'),
    t('export.bytes.tb'),
  ];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(dm))} ${sizes[i]}`;
};

export default function ExportPanel({
  exportState,
  multiSelectedPaths,
  selectedImage,
  setExportState,
  appSettings,
  onSettingsChange,
  rootPaths,
  isVisible = true,
  onClose,
}: ExportPanelProps) {
  const { t } = useTranslation();

  const resizeModeOptions = useMemo(
    () => [
      { label: t('export.resize.modes.longEdge'), value: 'longEdge' },
      { label: t('export.resize.modes.shortEdge'), value: 'shortEdge' },
      { label: t('export.resize.modes.width'), value: 'width' },
      { label: t('export.resize.modes.height'), value: 'height' },
    ],
    [t],
  );

  const {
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
    preserveFolders,
    setPreserveFolders,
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
  } = useExportSettings();
  const useHdrJpeg = fileFormat === FileFormats.Jpeg && hdrOutput;

  const adjustmentsRef = useRef(useEditorStore.getState().adjustments);

  const [isAdvancedExpanded, setIsAdvancedExpanded] = useState(false);
  const initDone = useRef(false);

  useEffect(() => {
    if (initDone.current || appSettings === null || !isVisible) return;
    initDone.current = true;
    const lastUsed = appSettings.exportPresets?.find((p) => p.id === '__last_used__');
    if (lastUsed) {
      handleApplyPreset(lastUsed);
    }
  }, [appSettings, handleApplyPreset, isVisible]);

  const saveLastUsedPreset = useCallback(
    (exportPath: string) => {
      if (!appSettings) return;
      const lastUsedPreset: ExportPreset = {
        ...currentSettingsObject,
        id: '__last_used__',
        name: '__last_used__',
        lastExportPath: exportPath,
      };
      const updatedPresets = [
        ...(appSettings.exportPresets ?? []).filter((p) => p.id !== '__last_used__'),
        lastUsedPreset,
      ];
      onSettingsChange({ ...appSettings, exportPresets: updatedPresets });
    },
    [appSettings, currentSettingsObject, onSettingsChange],
  );

  const [estimatedSize, setEstimatedSize] = useState<number | null>(null);
  const [isEstimating, setIsEstimating] = useState<boolean>(false);
  const [isWatermarkImporting, setIsWatermarkImporting] = useState(false);
  const [imageAspectRatio, setImageAspectRatio] = useState(16 / 9);
  const filenameInputRef = useRef<HTMLInputElement>(null);
  const osPlatform = useOsPlatform();
  const isAndroid = osPlatform === 'android';
  const activePanels = useUIStore((state) => state.activePanels);
  const libraryContextPanel = useUIStore((state) => state.libraryContextPanel);
  const isPanelReallyActive =
    Object.values(activePanels).includes(Panel.Export) || libraryContextPanel === Panel.Export;

  const { status, progress, errorMessage } = exportState;
  const isExporting = [Status.Exporting, Status.Cancelling].includes(status);
  const isCancelling = status === Status.Cancelling;
  const isLibraryContext = !!onClose;

  const pathsToExport = useMemo(() => {
    return isLibraryContext
      ? multiSelectedPaths
      : multiSelectedPaths.length > 0
        ? multiSelectedPaths
        : selectedImage
          ? [selectedImage.path]
          : [];
  }, [isLibraryContext, multiSelectedPaths, selectedImage?.path]);

  const numImages = pathsToExport.length;
  const firstPathThumbnail = useProcessStore((state) =>
    pathsToExport[0] ? state.thumbnails[pathsToExport[0]] : undefined,
  );
  const watermarkBaseImageSrc = selectedImage?.thumbnailUrl || firstPathThumbnail || null;

  useEffect(() => {
    const fetchDims = async () => {
      if (!enableWatermark || numImages === 0 || !isVisible || !isPanelReallyActive) return;
      if (!isLibraryContext && selectedImage && selectedImage.width && selectedImage.height) {
        setImageAspectRatio(selectedImage.width / selectedImage.height);
        return;
      }
      try {
        const dims: any = await invoke('get_image_dimensions', { path: pathsToExport[0] });
        if (dims.width > 0 && dims.height > 0) setImageAspectRatio(dims.width / dims.height);
      } catch {
        setImageAspectRatio(3 / 2);
      }
    };
    fetchDims();
  }, [pathsToExport, isLibraryContext, selectedImage, enableWatermark, numImages, isVisible, isPanelReallyActive]);

  const normalizedWatermarkPath = normalizeWatermarkPath(watermarkPath);
  const isUsingDefaultWatermark = isDefaultWatermarkPath(watermarkPath);
  const watermarkPreviewUrl = useMemo(() => getWatermarkPreviewUrl(watermarkPath), [watermarkPath]);
  const watermarkImageName = isUsingDefaultWatermark
    ? t('export.watermark.defaultWatermark')
    : normalizedWatermarkPath
        .split(/[\\/]/)
        .pop()
        ?.replace(/-[a-f0-9]{64}\.png$/i, '') || t('export.watermark.customWatermark');

  const currentWatermarkSettings = useMemo(
    () =>
      enableWatermark
        ? {
            path: normalizedWatermarkPath,
            anchor: watermarkAnchor,
            scale: watermarkScale,
            spacing: watermarkSpacing,
            opacity: watermarkOpacity,
          }
        : null,
    [enableWatermark, normalizedWatermarkPath, watermarkAnchor, watermarkScale, watermarkSpacing, watermarkOpacity],
  );

  const handleWatermarkImageSelect = useCallback(
    async (path: string) => {
      setIsWatermarkImporting(true);
      try {
        const importedPath = await invoke<string>(Invokes.ImportWatermarkImage, { path });
        setWatermarkPath(importedPath);
      } finally {
        setIsWatermarkImporting(false);
      }
    },
    [setWatermarkPath],
  );

  const anchorOptions = useMemo(
    () => [
      { label: t('export.watermark.anchors.topLeft'), value: WatermarkAnchor.TopLeft },
      { label: t('export.watermark.anchors.topCenter'), value: WatermarkAnchor.TopCenter },
      { label: t('export.watermark.anchors.topRight'), value: WatermarkAnchor.TopRight },
      { label: t('export.watermark.anchors.centerLeft'), value: WatermarkAnchor.CenterLeft },
      { label: t('export.watermark.anchors.center'), value: WatermarkAnchor.Center },
      { label: t('export.watermark.anchors.centerRight'), value: WatermarkAnchor.CenterRight },
      { label: t('export.watermark.anchors.bottomLeft'), value: WatermarkAnchor.BottomLeft },
      { label: t('export.watermark.anchors.bottomCenter'), value: WatermarkAnchor.BottomCenter },
      { label: t('export.watermark.anchors.bottomRight'), value: WatermarkAnchor.BottomRight },
    ],
    [t],
  );

  const debouncedEstimateSize = useMemo(
    () =>
      debounce(async (paths, currentAdj, currentPath, exportSettings, format) => {
        if (paths.length === 0 || !isVisible) {
          setEstimatedSize(null);
          return;
        }
        setIsEstimating(true);
        try {
          const size: number = await invoke(Invokes.EstimateExportSizes, {
            paths,
            exportSettings,
            outputFormat: format,
            currentEditPath: currentPath || null,
            currentEditAdjustments: currentAdj || null,
          });
          setEstimatedSize(size);
        } catch (_err) {
          setEstimatedSize(null);
        } finally {
          setIsEstimating(false);
        }
      }, 500),
    [isVisible],
  );

  useEffect(() => {
    if (!isPanelReallyActive) return;

    const exportSettings: ExportSettings = {
      bitDepth,
      colorSpace: useHdrJpeg ? 'srgb' : colorSpace,
      filenameTemplate,
      jpegQuality,
      keepMetadata,
      preserveTimestamps,
      preserveFolders,
      dpi,
      outputSharpening: outputSharpening === 'none' ? undefined : outputSharpening,
      outputSharpeningAmount: outputSharpening === 'none' ? undefined : outputSharpeningAmount,
      hdrOutput: useHdrJpeg,
      resize: enableResize ? { mode: resizeMode, value: resizeValue, dontEnlarge } : null,
      stripGps,
      exportMasks: !isLibraryContext ? exportMasks : undefined,
      watermark: currentWatermarkSettings,
    };
    const format = FILE_FORMATS.find((f: FileFormat) => f.id === fileFormat)?.extensions[0] || 'jpeg';
    const runEstimate = () =>
      debouncedEstimateSize(pathsToExport, adjustmentsRef.current, selectedImage?.path, exportSettings, format);

    runEstimate();

    let prevAdjustments = useEditorStore.getState().adjustments;
    const unsubscribe = useEditorStore.subscribe((state) => {
      if (state.adjustments !== prevAdjustments) {
        prevAdjustments = state.adjustments;
        adjustmentsRef.current = state.adjustments;
        runEstimate();
      }
    });

    return () => {
      unsubscribe();
      debouncedEstimateSize.cancel();
    };
  }, [
    isPanelReallyActive,
    pathsToExport,
    selectedImage?.path,
    fileFormat,
    bitDepth,
    colorSpace,
    useHdrJpeg,
    jpegQuality,
    enableResize,
    resizeMode,
    resizeValue,
    dontEnlarge,
    keepMetadata,
    preserveTimestamps,
    stripGps,
    filenameTemplate,
    currentWatermarkSettings,
    debouncedEstimateSize,
    exportMasks,
    preserveFolders,
    isLibraryContext,
  ]);

  const handleVariableClick = (variable: string) => {
    if (!filenameInputRef.current) return;
    const input: HTMLInputElement = filenameInputRef.current;
    const start = Number(input.selectionStart);
    const end = Number(input.selectionEnd);
    const currentValue = input.value;
    const newValue = currentValue.substring(0, start) + variable + currentValue.substring(end);
    setFilenameTemplate(newValue);
    setTimeout(() => {
      input.focus();
      input.setSelectionRange(start + variable.length, start + variable.length);
    }, 0);
  };

  const handleExport = async () => {
    if (numImages === 0 || isExporting || isWatermarkImporting) return;

    let finalFilenameTemplate = filenameTemplate;
    if (
      numImages > 1 &&
      !filenameTemplate.includes('{sequence}') &&
      !filenameTemplate.includes('{original_filename}')
    ) {
      finalFilenameTemplate = `${filenameTemplate}_{sequence}`;
      setFilenameTemplate(finalFilenameTemplate);
    }

    const exportSettings: ExportSettings = {
      bitDepth,
      colorSpace: useHdrJpeg ? 'srgb' : colorSpace,
      filenameTemplate: finalFilenameTemplate,
      jpegQuality,
      keepMetadata,
      preserveTimestamps,
      preserveFolders,
      dpi,
      outputSharpening: outputSharpening === 'none' ? undefined : outputSharpening,
      outputSharpeningAmount: outputSharpening === 'none' ? undefined : outputSharpeningAmount,
      hdrOutput: useHdrJpeg,
      resize: enableResize ? { mode: resizeMode, value: resizeValue, dontEnlarge } : null,
      stripGps,
      exportMasks: !isLibraryContext ? exportMasks : undefined,
      watermark: currentWatermarkSettings,
    };

    const lastExportPath = appSettings?.exportPresets?.find((p) => p.id === '__last_used__')?.lastExportPath;

    try {
      const selectedFormat: any = FILE_FORMATS.find((f) => f.id === fileFormat);

      let outputFolderOrFile = '';
      const shouldChooseOutputFile = numImages === 1 && !preserveFolders;
      if (shouldChooseOutputFile) {
        const originalFilename = pathsToExport[0].split(/[\\/]/).pop() || '';
        const stem = originalFilename.substring(0, originalFilename.lastIndexOf('.')) || originalFilename;
        const suggestedName = finalFilenameTemplate.replace('{original_filename}', stem);
        const outputFileName = `${suggestedName}.${selectedFormat.extensions[0]}`;

        outputFolderOrFile = isAndroid
          ? outputFileName
          : ((await save({
              title: t('export.dialog.saveEditedImageTitle'),
              defaultPath: lastExportPath ? `${lastExportPath}/${outputFileName}` : outputFileName,
              filters: [
                { name: selectedFormat.name, extensions: selectedFormat.extensions },
                ...FILE_FORMATS.filter((f: FileFormat) => f.id !== fileFormat).map((f: FileFormat) => ({
                  name: f.name,
                  extensions: f.extensions,
                })),
              ],
            })) as string);
      } else {
        outputFolderOrFile = isAndroid
          ? ''
          : ((await open({
              title: t('export.dialog.selectFolderTitle', { count: numImages }),
              directory: true,
              defaultPath: lastExportPath ?? undefined,
            })) as string);
      }

      if (isAndroid || outputFolderOrFile) {
        if (!isAndroid) {
          const dir = shouldChooseOutputFile
            ? outputFolderOrFile.substring(
                0,
                Math.max(outputFolderOrFile.lastIndexOf('/'), outputFolderOrFile.lastIndexOf('\\')),
              )
            : outputFolderOrFile;
          if (dir) saveLastUsedPreset(dir);
        }

        setExportState({ status: Status.Exporting, progress: { current: 0, total: numImages }, errorMessage: '' });
        await invoke(Invokes.ExportImages, {
          paths: pathsToExport,
          outputFolderOrFile: outputFolderOrFile,
          isExplicitFilePath: shouldChooseOutputFile,
          baseOriginFolders: rootPaths,
          exportSettings,
          outputFormat: selectedFormat.extensions[0],
          currentEditPath: selectedImage?.path || null,
          currentEditAdjustments: adjustmentsRef.current || null,
        });
      }
    } catch (error) {
      setExportState({
        errorMessage: typeof error === 'string' ? error : t('export.status.failed'),
        progress,
        status: Status.Error,
      });
    }
  };

  const handleCancel = async () => {
    setExportState((current: ExportState) =>
      current.status === Status.Exporting ? { status: Status.Cancelling } : {},
    );
    try {
      await invoke(Invokes.CancelExport);
    } catch (error) {
      console.error('Failed to cancel:', error);
      setExportState((current: ExportState) =>
        current.status === Status.Cancelling ? { status: Status.Exporting } : {},
      );
    }
  };

  const canExport = numImages > 0;
  const canStartExport = canExport && !isWatermarkImporting;
  const isLut = fileFormat === FileFormats.Cube;
  const itemLabel = isLut ? t('export.labels.lut') : t('export.labels.image');
  const itemLabelPlural = isLut ? t('export.labels.lut_plural') : t('export.labels.image_plural');

  return (
    <div className={onClose ? 'ui-panel-root rounded-lg bg-bg-secondary' : 'ui-panel-root'}>
      <div className="ui-panel-header">
        <Text variant={TextVariants.heading}>{t('export.title')}</Text>
      </div>
      <div className="ui-panel-body space-y-8">
        {canExport ? (
          <>
            <div className={isExporting ? 'opacity-50 pointer-events-none' : ''}>
              <ExportPresetsList
                appSettings={appSettings}
                onSettingsChange={onSettingsChange}
                currentSettings={currentSettingsObject}
                onApplyPreset={handleApplyPreset}
              />
            </div>

            <Section title={t('export.sections.fileSettings')}>
              <div className="grid grid-cols-3 gap-2">
                {FILE_FORMATS.map((format: FileFormat) => (
                  <button
                    className={`px-2 py-1.5 rounded-md transition-colors ${fileFormat === format.id ? 'bg-accent' : 'bg-surface hover:bg-card-active'} disabled:opacity-50`}
                    disabled={isExporting}
                    key={format.id}
                    onClick={() => setFileFormat(format.id)}
                  >
                    <Text color={fileFormat === format.id ? TextColors.button : TextColors.secondary}>
                      {format.name}
                    </Text>
                  </button>
                ))}
              </div>
              {[FileFormats.Jpeg, FileFormats.Webp, FileFormats.Jxl].includes(fileFormat as FileFormats) && (
                <div className={isExporting ? 'opacity-50 pointer-events-none' : ''}>
                  <Slider
                    defaultValue={90}
                    label={
                      fileFormat === FileFormats.Jxl && jpegQuality === 100
                        ? t('export.file.qualityLossless')
                        : t('export.file.quality')
                    }
                    max={100}
                    min={1}
                    onChange={(e) => setJpegQuality(Number(e.target.value))}
                    step={1}
                    value={jpegQuality}
                    fillOrigin="min"
                  />
                </div>
              )}
              {fileFormat !== FileFormats.Cube && (
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <Text color={TextColors.secondary}>{t('export.exportDialog.bitDepth')}</Text>
                    <Text color={TextColors.primary}>
                      {t(bitDepth === 16 ? 'export.exportDialog.bitDepth16' : 'export.exportDialog.bitDepth8')}
                    </Text>
                  </div>
                  <div
                    aria-label={t('export.exportDialog.bitDepth')}
                    className="grid grid-cols-2 gap-2"
                    role="radiogroup"
                  >
                    {[8, 16].map((depth) => {
                      const isUnsupported =
                        depth === 16 && ![FileFormats.Png, FileFormats.Tiff].includes(fileFormat as FileFormats);
                      return (
                        <button
                          aria-checked={bitDepth === depth}
                          className={`rounded-md px-2 py-1.5 text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                            bitDepth === depth
                              ? 'bg-accent text-text-primary'
                              : 'bg-surface text-text-secondary hover:bg-card-active'
                          }`}
                          disabled={isExporting || isUnsupported}
                          key={depth}
                          onClick={() => setBitDepth(depth as 8 | 16)}
                          role="radio"
                          type="button"
                        >
                          {t(depth === 16 ? 'export.exportDialog.bitDepth16' : 'export.exportDialog.bitDepth8')}
                        </button>
                      );
                    })}
                  </div>
                  {![FileFormats.Png, FileFormats.Tiff].includes(fileFormat as FileFormats) && (
                    <p className="text-[10px] text-text-secondary">{t('export.exportDialog.bitDepth8Only')}</p>
                  )}
                </div>
              )}

              <div className="space-y-1.5 pt-2">
                <div className="text-xs text-text-secondary">{t('export.exportDialog.colorSpace')}</div>
                <div
                  aria-label={t('export.exportDialog.colorSpace')}
                  className="grid grid-cols-3 gap-1.5"
                  role="radiogroup"
                >
                  {(
                    [
                      { id: 'srgb', label: 'sRGB' },
                      { id: 'display-p3', label: 'Display P3' },
                      { id: 'rec2020', label: 'Rec.2020' },
                    ] as const
                  ).map((space) => (
                    <button
                      aria-checked={(useHdrJpeg ? 'srgb' : colorSpace) === space.id}
                      className={`rounded-md px-2 py-1.5 text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                        (useHdrJpeg ? 'srgb' : colorSpace) === space.id
                          ? 'bg-accent text-text-primary'
                          : 'bg-surface text-text-secondary hover:bg-card-active'
                      }`}
                      disabled={isExporting || useHdrJpeg}
                      key={space.id}
                      onClick={() => setColorSpace(space.id)}
                      role="radio"
                      type="button"
                    >
                      {space.label}
                    </button>
                  ))}
                </div>
              </div>
            </Section>

            {numImages > 1 && (
              <Section title={t('export.sections.fileNaming')}>
                <input
                  className="w-full rounded-md border border-border-color bg-surface p-2 text-sm text-text-primary focus:border-accent focus:ring-accent"
                  disabled={isExporting}
                  onChange={(e) => setFilenameTemplate(e.target.value)}
                  ref={filenameInputRef}
                  type="text"
                  value={filenameTemplate}
                />
                <div className="flex flex-wrap gap-2 mt-2">
                  {FILENAME_VARIABLES.map((variable: string) => (
                    <button
                      className="px-2 py-1 bg-surface text-text-secondary text-xs rounded-md hover:bg-card-active transition-colors disabled:opacity-50"
                      disabled={isExporting}
                      key={variable}
                      onClick={() => handleVariableClick(variable)}
                    >
                      {variable}
                    </button>
                  ))}
                </div>
              </Section>
            )}

            {fileFormat !== FileFormats.Cube && (
              <>
                <Section title={t('export.sections.imageSizing')}>
                  <Switch
                    label={t('export.resize.resizeToFit')}
                    checked={enableResize}
                    onChange={setEnableResize}
                    disabled={isExporting}
                    trackClassName="bg-surface"
                  />
                  {enableResize && (
                    <div className="space-y-4 border-l-2 border-border-color pl-2">
                      <div className="flex items-center gap-2">
                        <Dropdown
                          options={resizeModeOptions}
                          value={resizeMode}
                          onChange={setResizeMode}
                          disabled={isExporting}
                          className="w-full"
                        />
                        <input
                          className="w-24 rounded-md border border-border-color bg-surface p-2 text-center text-text-secondary focus:border-accent focus:text-text-primary focus:ring-accent"
                          disabled={isExporting}
                          min="1"
                          onChange={(e) => setResizeValue(parseInt(e?.target?.value))}
                          type="number"
                          value={resizeValue}
                        />
                        <Text variant={TextVariants.label}>{t('export.resize.pixels')}</Text>
                      </div>
                      <Switch
                        checked={dontEnlarge}
                        disabled={isExporting}
                        label={t('export.resize.dontEnlarge')}
                        onChange={setDontEnlarge}
                        trackClassName="bg-surface"
                      />
                    </div>
                  )}
                  <div className="flex items-center justify-between gap-2 pt-2">
                    <Text variant={TextVariants.label}>{t('export.resize.resolutionDpi')}</Text>
                    <input
                      className="w-24 rounded-md border border-border-color bg-surface p-1.5 text-center text-xs text-text-primary focus:border-accent focus:ring-accent"
                      disabled={isExporting}
                      max={1200}
                      min={36}
                      onChange={(e) => setDpi(Math.max(36, Math.min(1200, parseInt(e.target.value, 10) || 300)))}
                      type="number"
                      value={dpi}
                    />
                  </div>
                </Section>

                <Section title={t('export.sections.outputSharpening')}>
                  <Dropdown
                    className="w-full"
                    disabled={isExporting}
                    onChange={(val) => setOutputSharpening(val as 'none' | 'screen' | 'matte' | 'glossy')}
                    options={[
                      { label: t('export.sharpening.none'), value: 'none' },
                      { label: t('export.sharpening.screen'), value: 'screen' },
                      { label: t('export.sharpening.matte'), value: 'matte' },
                      { label: t('export.sharpening.glossy'), value: 'glossy' },
                    ]}
                    value={outputSharpening}
                  />
                  {outputSharpening !== 'none' && (
                    <Dropdown
                      className="w-full"
                      disabled={isExporting}
                      onChange={(val) => setOutputSharpeningAmount(val as 'low' | 'standard' | 'high')}
                      options={[
                        { label: t('export.sharpening.amountLow'), value: 'low' },
                        { label: t('export.sharpening.amountStandard'), value: 'standard' },
                        { label: t('export.sharpening.amountHigh'), value: 'high' },
                      ]}
                      value={outputSharpeningAmount}
                    />
                  )}
                </Section>

                {fileFormat === FileFormats.Jpeg && (
                  <Section title={t('export.hdr.title')}>
                    <Switch
                      checked={hdrOutput}
                      disabled={isExporting}
                      label={t('export.hdr.gainMapLabel')}
                      onChange={setHdrOutput}
                      trackClassName="bg-surface"
                    />
                  </Section>
                )}

                {fileFormat == FileFormats.Jpeg && (
                  <Section title={t('export.sections.metadata')}>
                    <Switch
                      checked={keepMetadata}
                      disabled={isExporting}
                      label={t('export.metadata.saveWithMetadata')}
                      onChange={setKeepMetadata}
                      trackClassName="bg-surface"
                    />
                    {keepMetadata && (
                      <div className="border-l-2 border-border-color pl-2">
                        <Switch
                          label={t('export.metadata.removeGps')}
                          checked={stripGps}
                          onChange={setStripGps}
                          disabled={isExporting}
                          trackClassName="bg-surface"
                        />
                      </div>
                    )}
                  </Section>
                )}

                <Section title={t('export.sections.watermark')}>
                  <Switch
                    label={t('export.watermark.addWatermark')}
                    checked={enableWatermark}
                    onChange={setEnableWatermark}
                    disabled={isExporting}
                    trackClassName="bg-surface"
                  />
                  {enableWatermark && (
                    <div className="space-y-4 border-l-2 border-border-color pl-2">
                      <div className={isExporting ? 'opacity-50 pointer-events-none' : ''}>
                        <ImagePicker
                          disabled={isExporting}
                          label={t('export.watermark.watermarkImage')}
                          imageName={watermarkImageName}
                          imageSrc={watermarkPreviewUrl}
                          isDefault={isUsingDefaultWatermark}
                          onImageSelect={handleWatermarkImageSelect}
                          onUseDefault={() => setWatermarkPath(DEFAULT_WATERMARK_PATH)}
                        />
                      </div>
                      <Dropdown
                        options={anchorOptions}
                        value={watermarkAnchor}
                        onChange={(val) => setWatermarkAnchor(val as WatermarkAnchor)}
                        disabled={isExporting}
                        className="w-full"
                      />
                      <div>
                        <Slider
                          label={t('export.watermark.scale')}
                          min={1}
                          max={50}
                          step={1}
                          value={watermarkScale}
                          onChange={(e) => setWatermarkScale(Number(e.target.value))}
                          disabled={isExporting}
                          defaultValue={10}
                        />
                        <Slider
                          label={t('export.watermark.spacing')}
                          min={0}
                          max={25}
                          step={1}
                          value={watermarkSpacing}
                          onChange={(e) => setWatermarkSpacing(Number(e.target.value))}
                          disabled={isExporting}
                          defaultValue={5}
                        />
                        <Slider
                          label={t('export.watermark.opacity')}
                          min={0}
                          max={100}
                          step={1}
                          value={watermarkOpacity}
                          onChange={(e) => setWatermarkOpacity(Number(e.target.value))}
                          disabled={isExporting}
                          defaultValue={80}
                        />
                      </div>
                      <WatermarkPreview
                        baseImageSrc={watermarkBaseImageSrc}
                        imageAspectRatio={imageAspectRatio}
                        watermarkImageSrc={watermarkPreviewUrl}
                        anchor={watermarkAnchor as WatermarkAnchor}
                        scale={watermarkScale}
                        spacing={watermarkSpacing}
                        opacity={watermarkOpacity}
                      />
                    </div>
                  )}
                </Section>
              </>
            )}

            <div>
              <Text variant={TextVariants.heading} className="mb-2">
                {t('export.sections.advanced')}
              </Text>
              <div className="overflow-hidden rounded-lg border border-border-color bg-surface">
                <button
                  onClick={() => setIsAdvancedExpanded(!isAdvancedExpanded)}
                  disabled={isExporting}
                  className="w-full flex items-center justify-between p-3.5 hover:bg-card-active transition-colors"
                >
                  <Text
                    as="span"
                    variant={TextVariants.label}
                    color={TextColors.primary}
                    className="flex items-center gap-2"
                  >
                    <Settings size={16} /> {t('export.advanced.title')}
                  </Text>
                  <Text color={TextColors.secondary}>
                    {isAdvancedExpanded ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                  </Text>
                </button>
                <AnimatePresence initial={false}>
                  {isAdvancedExpanded && (
                    <motion.div
                      initial={{ height: 0, opacity: 0 }}
                      animate={{ height: 'auto', opacity: 1 }}
                      exit={{ height: 0, opacity: 0 }}
                      transition={{ duration: 0.25, ease: [0.4, 0, 0.2, 1] }}
                      className="overflow-hidden"
                    >
                      <div className="flex flex-col gap-4 border-t border-border-color px-4 pb-4 pt-2">
                        <Switch
                          label={t('export.advanced.preserveFolders')}
                          checked={preserveFolders}
                          onChange={setPreserveFolders}
                          disabled={isExporting}
                          trackClassName="bg-surface"
                        />
                        {fileFormat !== FileFormats.Cube && (
                          <>
                            <Switch
                              checked={preserveTimestamps}
                              disabled={isExporting}
                              label={t('export.advanced.preserveTimestamps')}
                              onChange={setPreserveTimestamps}
                              trackClassName="bg-surface"
                            />
                            {!isLibraryContext && (
                              <Switch
                                label={t('export.advanced.exportMasks')}
                                checked={exportMasks}
                                onChange={setExportMasks}
                                disabled={isExporting}
                                trackClassName="bg-surface"
                              />
                            )}
                          </>
                        )}
                      </div>
                    </motion.div>
                  )}
                </AnimatePresence>
              </div>
            </div>
          </>
        ) : (
          <div className="flex items-center justify-center h-full">
            <Text
              variant={TextVariants.heading}
              color={TextColors.secondary}
              weight={TextWeights.normal}
              className="text-center"
            >
              {isLibraryContext ? t('export.status.noImagesSelected') : t('export.status.noImageSelected')}
            </Text>
          </div>
        )}
      </div>

      <div className="ui-panel-footer space-y-2">
        {isExporting && (
          <TaskProgress
            ariaLabel={isCancelling ? t('export.status.cancelling') : t('export.status.exporting')}
            compact
            current={progress.current}
            indeterminate={isCancelling || progress.total <= 0 || (progress.total === 1 && progress.current === 0)}
            label={
              isCancelling
                ? t('export.status.cancelling')
                : progress.total > 1
                  ? t('export.status.exportingProgress', { current: progress.current, total: progress.total })
                  : t('export.status.exporting')
            }
            total={progress.total}
          />
        )}
        <Text as="div" variant={TextVariants.small} color={TextColors.primary} className="text-center">
          {isEstimating ? (
            <span className="italic">{t('export.status.estimatingSize')}</span>
          ) : estimatedSize !== null ? (
            <span>
              {numImages > 1
                ? t('export.status.estimatedTotalSize', { size: formatBytes(estimatedSize, t) }) ||
                  t('export.status.estimatedSize', { size: formatBytes(estimatedSize, t) })
                : t('export.status.estimatedSize', { size: formatBytes(estimatedSize, t) })}
              {numImages > 1 && ` (~${formatBytes(estimatedSize / numImages, t)})`}
            </span>
          ) : null}
        </Text>
        <Button
          className={`group rounded-md h-11 w-full flex items-center text-md font-bold! justify-center ${
            status === Status.Exporting
              ? 'bg-status-info/14 text-status-info hover:bg-status-error/16 hover:text-status-error'
              : status === Status.Cancelling
                ? 'bg-status-warning/14 text-status-warning'
                : status === Status.Success
                  ? 'bg-status-success/14 text-status-success'
                  : status === Status.Error
                    ? 'bg-status-error/14 text-status-error'
                    : status === Status.Cancelled
                      ? 'bg-status-warning/14 text-status-warning'
                      : ''
          }`}
          disabled={isCancelling || (status !== Status.Exporting && !canStartExport)}
          onClick={status === Status.Exporting ? handleCancel : handleExport}
          size="lg"
        >
          {status === Status.Exporting ? (
            <>
              <span className="flex items-center group-hover:hidden">
                <Loader size={18} className="animate-spin mr-2" />
                {progress.total > 1
                  ? t('export.status.exportingProgress', { current: progress.current, total: progress.total })
                  : t('export.status.exporting')}
              </span>
              <span className="hidden items-center group-hover:flex">
                <Ban size={18} className="mr-2" />
                {t('export.status.cancelExport')}
              </span>
            </>
          ) : status === Status.Cancelling ? (
            <>
              <Loader size={18} className="animate-spin mr-2" /> {t('export.status.cancelling')}
            </>
          ) : status === Status.Success ? (
            <>
              <CheckCircle size={18} className="mr-2" /> {t('export.status.success')}
            </>
          ) : status === Status.Error ? (
            <>
              <XCircle size={18} className="mr-2" /> {errorMessage || t('export.status.failed')}
            </>
          ) : status === Status.Cancelled ? (
            <>
              <Ban size={18} className="mr-2" /> {t('export.status.cancelled')}
            </>
          ) : (
            <>
              <FileInput size={18} className="mr-2" />{' '}
              {numImages > 1
                ? t('export.status.exportMultiple', { count: numImages, label: itemLabelPlural })
                : t('export.status.exportSingle', { label: itemLabel })}
            </>
          )}
        </Button>
      </div>
    </div>
  );
}
