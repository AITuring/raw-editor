import { useEffect, useMemo, useRef, useState } from 'react';
import { Check, ChevronDown, Link2, Loader2, Save, TriangleAlert, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import Button from '../../components/ui/Button';
import Switch from '../../components/ui/Switch';
import ZoomableImagePreview from '../../components/preview/ZoomableImagePreview';
import type { ExportCropEdges } from './exportCropEdges';
import {
  EXPORT_DIALOG_FORMATS,
  buildExportMetadataEntries,
  clampExportDimension,
  clampExportPercent,
  createInitialExportDialogSettings,
  dimensionsFromPercent,
  estimateExportFileSize,
  heightFromWidth,
  readExportMetadataFields,
  resizeExportForCrop,
  supports16BitExport,
  widthFromHeight,
} from './exportDialog';
import type { ExportDialogFormat, ExportDialogSettings, ExportDialogSource, ExportMetadataMode } from './exportDialog';

type ExportPhase = 'choosingDestination' | 'encoding';
export type ExportPhaseListener = (phase: ExportPhase) => void;

interface ExportImageDialogProps {
  advancedOutput?: boolean;
  cropEdges?: ExportCropEdges | null;
  initialFormat?: ExportDialogFormat;
  isOpen: boolean;
  metadata?: Record<string, unknown> | null;
  onClose(): void;
  onEstimateSize?(settings: ExportDialogSettings): Promise<number | null>;
  onExport(settings: ExportDialogSettings, onPhaseChange: ExportPhaseListener): Promise<string | null>;
  onExported?(path: string): void;
  source: ExportDialogSource | null;
}

const fieldClassName =
  'h-8 w-full rounded-md border border-border-color bg-bg-primary/55 px-2.5 text-xs text-text-primary outline-none transition-colors placeholder:text-text-secondary/55 focus:border-accent focus:ring-1 focus:ring-accent/30 disabled:opacity-50';

const sectionClassName = 'border-b border-border-color/70 pb-3';

const formatMetadataKey = (key: string): string =>
  key
    .replace(/[_-]+/g, ' ')
    .replace(/([a-z\d])([A-Z])/g, '$1 $2')
    .replace(/([A-Z])([A-Z][a-z])/g, '$1 $2')
    .replace(/([A-Za-z])(\d)/g, '$1 $2')
    .replace(/(\d)([A-Za-z])/g, '$1 $2');

function NumberField({
  label,
  onChange,
  suffix,
  value,
}: {
  label: string;
  onChange(value: number): void;
  suffix: string;
  value: number;
}) {
  const [draftValue, setDraftValue] = useState(String(value));
  const discardOnBlur = useRef(false);

  useEffect(() => {
    setDraftValue(String(value));
  }, [value]);

  const commitValue = () => {
    const discard = discardOnBlur.current;
    discardOnBlur.current = false;
    const parsed = Number(draftValue);
    if (discard || !Number.isFinite(parsed) || parsed <= 0) {
      setDraftValue(String(value));
      return;
    }
    setDraftValue(String(value));
    if (parsed !== value) onChange(parsed);
  };

  return (
    <label className="grid min-w-0 gap-1 text-xs text-text-secondary">
      <span>{label}</span>
      <span className="relative min-w-0">
        <input
          className={`${fieldClassName} pr-7 tabular-nums [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none`}
          data-export-dimension
          inputMode="numeric"
          min={1}
          onBlur={commitValue}
          onChange={(event) => setDraftValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== 'Enter' && event.key !== 'Escape') return;
            event.preventDefault();
            event.stopPropagation();
            discardOnBlur.current = event.key === 'Escape';
            event.currentTarget.blur();
          }}
          type="number"
          value={draftValue}
        />
        <span aria-hidden="true" className="pointer-events-none absolute inset-y-0 right-2 flex items-center text-[10px]">
          {suffix}
        </span>
      </span>
    </label>
  );
}

function MetadataModeButton({ checked, label, onClick }: { checked: boolean; label: string; onClick(): void }) {
  return (
    <button
      aria-checked={checked}
      className={`ui-surface-button flex h-8 items-center justify-between rounded-md px-2.5 text-left text-xs transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent ${
        checked
          ? 'bg-accent/12 text-text-primary'
          : 'bg-bg-primary/35 text-text-secondary hover:bg-card-active hover:text-text-primary'
      }`}
      onClick={onClick}
      role="radio"
      type="button"
    >
      {label}
      {checked && <Check aria-hidden="true" className="text-accent" size={14} />}
    </button>
  );
}

export default function ExportImageDialog({ isOpen, source, ...props }: ExportImageDialogProps) {
  if (!isOpen || !source) return null;

  const sessionKey = JSON.stringify([source.id ?? source.fileName, source.width, source.height, props.initialFormat]);
  return <ExportImageDialogContent key={sessionKey} source={source} {...props} />;
}

function ExportImageDialogContent({
  advancedOutput = false,
  cropEdges,
  initialFormat = 'jpeg',
  metadata,
  onClose,
  onEstimateSize,
  onExport,
  onExported,
  source,
}: Omit<ExportImageDialogProps, 'isOpen' | 'source'> & { source: ExportDialogSource }) {
  const { i18n, t } = useTranslation();
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const [draft, setSettings] = useState(() => createInitialExportDialogSettings(source, initialFormat));
  const settings = useMemo(() => {
    const fields = readExportMetadataFields(metadata);
    for (const field of Object.keys(fields) as Array<keyof typeof fields>) {
      if (draft.metadataEditedFields[field]) fields[field] = draft[field];
    }
    return { ...draft, ...fields };
  }, [draft, metadata]);
  const exportCrop = settings.cropOverride;
  const visibleSourceWidth = settings.sourceWidth;
  const visibleSourceHeight = settings.sourceHeight;
  const isMountedRef = useRef(false);
  const [exportPhase, setExportPhase] = useState<ExportPhase | null>(null);
  const isExporting = exportPhase !== null;
  const [isMetadataExpanded, setIsMetadataExpanded] = useState(false);
  const [refinedSizeEstimate, setRefinedSizeEstimate] = useState<{
    bytes: number;
    signature: string;
  } | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
    };
  }, []);

  const estimateSignature = JSON.stringify(settings);

  useEffect(() => {
    if (!onEstimateSize || isExporting) return;
    let isCancelled = false;
    setRefinedSizeEstimate(null);
    const timer = window.setTimeout(() => {
      void onEstimateSize(settings)
        .then((bytes) => {
          if (!isCancelled && bytes !== null && Number.isFinite(bytes) && bytes > 0) {
            setRefinedSizeEstimate({ bytes, signature: estimateSignature });
          }
        })
        .catch(() => {
          // The immediate pixel-based estimate remains available if native estimation fails.
        });
    }, 350);
    return () => {
      isCancelled = true;
      window.clearTimeout(timer);
    };
  }, [estimateSignature, isExporting, onEstimateSize, settings]);

  useEffect(() => {
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const focusTimer = window.setTimeout(() => closeButtonRef.current?.focus(), 0);
    return () => {
      window.clearTimeout(focusTimer);
      if (previouslyFocused?.isConnected) previouslyFocused.focus();
    };
  }, []);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isExporting) {
        if (event.target instanceof HTMLElement && event.target.matches('[data-export-dimension]')) return;
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key !== 'Tab') return;
      const focusable = Array.from(
        dialogRef.current?.querySelectorAll<HTMLElement>('button, input, select, summary, textarea, [tabindex]') ?? [],
      ).filter((control) => !control.matches(':disabled, [tabindex="-1"]') && control.getClientRects().length > 0);
      if (focusable.length === 0) {
        event.preventDefault();
        dialogRef.current?.focus();
        return;
      }
      const currentIndex = focusable.indexOf(document.activeElement as HTMLElement);
      const nextIndex = event.shiftKey
        ? currentIndex <= 0
          ? focusable.length - 1
          : currentIndex - 1
        : currentIndex === focusable.length - 1
          ? 0
          : currentIndex + 1;
      event.preventDefault();
      focusable[nextIndex].focus();
    };
    window.addEventListener('keydown', handleKeyDown, true);
    return () => window.removeEventListener('keydown', handleKeyDown, true);
  }, [isExporting, onClose]);

  const updateSettings = (patch: Partial<ExportDialogSettings>) =>
    setSettings((current) => ({ ...current, ...patch }));

  const handleFormatChange = (format: ExportDialogFormat) => {
    updateSettings({
      bitDepth: format === 'jpeg' ? 8 : settings.bitDepth,
      format,
    });
  };

  const updateMetadataField = (field: 'artist' | 'contact' | 'copyright' | 'description', value: string) =>
    setSettings((current) => ({
      ...current,
      [field]: value,
      metadataEditedFields: { ...current.metadataEditedFields, [field]: true },
    }));

  const updateWidth = (value: number) => {
    const resizeWidth = clampExportDimension(value);
    const resizeHeight = heightFromWidth(visibleSourceWidth, visibleSourceHeight, resizeWidth);
    updateSettings({
      resizeHeight,
      resizePercent: clampExportPercent((resizeWidth / visibleSourceWidth) * 100),
      resizeWidth,
    });
  };

  const updateHeight = (value: number) => {
    const resizeHeight = clampExportDimension(value);
    const resizeWidth = widthFromHeight(visibleSourceWidth, visibleSourceHeight, resizeHeight);
    updateSettings({
      resizeHeight,
      resizePercent: clampExportPercent((resizeHeight / visibleSourceHeight) * 100),
      resizeWidth,
    });
  };

  const updatePercent = (value: number) => {
    const resizePercent = clampExportPercent(value);
    const dimensions = dimensionsFromPercent(visibleSourceWidth, visibleSourceHeight, resizePercent);
    updateSettings({ resizePercent, resizeWidth: dimensions.width, resizeHeight: dimensions.height });
  };

  const cropOverlay =
    exportCrop && cropEdges ? (
      <div aria-hidden="true" className="absolute inset-0 overflow-hidden">
        <div
          className="absolute border border-white/75 shadow-[0_0_0_200vmax_rgba(0,0,0,0.56)]"
          style={{
            left: `${((exportCrop.x - cropEdges.currentCrop.x) / source.width) * 100}%`,
            top: `${((exportCrop.y - cropEdges.currentCrop.y) / source.height) * 100}%`,
            width: `${(exportCrop.width / source.width) * 100}%`,
            height: `${(exportCrop.height / source.height) * 100}%`,
          }}
        />
      </div>
    ) : undefined;

  const handleExport = async () => {
    if (isExporting) return;
    setExportPhase('encoding');
    setError(null);
    try {
      const path = await onExport(settings, (phase) => {
        if (isMountedRef.current) setExportPhase(phase);
      });
      if (!isMountedRef.current) return;
      if (!path) {
        setExportPhase(null);
        return;
      }
      onExported?.(path);
      onClose();
    } catch (exportError) {
      if (!isMountedRef.current) return;
      setError(exportError instanceof Error ? exportError.message : String(exportError));
      setExportPhase(null);
    }
  };

  const metadataModeOptions: Array<{ id: ExportMetadataMode; label: string }> = [
    { id: 'none', label: t('export.exportDialog.metadataNone') },
    { id: 'copyright', label: t('export.exportDialog.metadataCopyright') },
    { id: 'all', label: t('export.exportDialog.metadataAll') },
  ];
  const copyrightFields: Array<{
    field: 'artist' | 'contact' | 'copyright' | 'description';
    label: string;
    maxLength: number;
  }> = [
    { field: 'artist', label: t('export.exportDialog.artist'), maxLength: 512 },
    { field: 'copyright', label: t('export.exportDialog.copyright'), maxLength: 512 },
    { field: 'contact', label: t('export.exportDialog.contact'), maxLength: 512 },
  ];
  if (settings.metadataMode === 'all') {
    copyrightFields.push({ field: 'description', label: t('export.exportDialog.description'), maxLength: 2_048 });
  }
  const supports16Bit = supports16BitExport(settings.format);
  const isHdrJpeg = settings.format === 'jpeg' && settings.hdrOutput;
  const colorSpace = isHdrJpeg ? 'srgb' : settings.colorSpace;
  const formatLabel = isHdrJpeg
    ? 'JPEG HDR'
    : EXPORT_DIALOG_FORMATS.find((format) => format.id === settings.format)?.label;
  const metadataEntries = buildExportMetadataEntries(metadata, settings);
  const estimatedFileSizes = Object.fromEntries(
    EXPORT_DIALOG_FORMATS.map((format) => [
      format.id,
      estimateExportFileSize(
        format.id,
        settings.resizeWidth,
        settings.resizeHeight,
        settings.jpegQuality,
        settings.bitDepth,
      ),
    ]),
  ) as Record<ExportDialogFormat, number>;
  if (refinedSizeEstimate?.signature === estimateSignature) {
    estimatedFileSizes[settings.format] = refinedSizeEstimate.bytes;
  }
  const formatEstimatedBytes = (bytes: number): string => {
    const unitKeys = [
      'export.bytes.bytes',
      'export.bytes.kb',
      'export.bytes.mb',
      'export.bytes.gb',
      'export.bytes.tb',
    ] as const;
    const unitIndex = bytes > 0 ? Math.min(unitKeys.length - 1, Math.floor(Math.log(bytes) / Math.log(1_024))) : 0;
    const value = bytes / Math.pow(1_024, unitIndex);
    const maximumFractionDigits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
    return `${new Intl.NumberFormat(i18n.resolvedLanguage, { maximumFractionDigits }).format(value)} ${t(
      unitKeys[unitIndex],
    )}`;
  };

  return (
    <div
      aria-busy={isExporting}
      aria-labelledby="export-image-dialog-title"
      aria-modal="true"
      className="app-modal-backdrop z-[80]"
      role="dialog"
    >
      <div
        className="app-modal-surface app-modal-surface--full-bleed flex h-[min(900px,calc(100dvh-3rem))] max-w-[1500px] flex-col"
        ref={dialogRef}
        tabIndex={-1}
      >
        <header className="flex h-12 shrink-0 items-center justify-between border-b border-border-color px-4">
          <div className="min-w-0">
            <h2 className="truncate text-sm font-semibold text-text-primary" id="export-image-dialog-title">
              {t('export.exportDialog.title')}
            </h2>
            <p className="truncate text-[11px] text-text-secondary">{source.fileName}</p>
          </div>
          <button
            aria-label={t('export.exportDialog.close')}
            className="ui-button ui-button--ghost ui-button--icon"
            disabled={isExporting}
            onClick={onClose}
            ref={closeButtonRef}
            type="button"
          >
            <X aria-hidden="true" size={17} />
          </button>
        </header>

        <div className="grid min-h-0 flex-1 grid-cols-1 grid-rows-[clamp(5rem,22dvh,11rem)_minmax(0,1fr)] min-[900px]:grid-cols-[minmax(0,1fr)_22rem] min-[900px]:grid-rows-1">
          <section className="relative min-h-0 overflow-hidden bg-bg-primary/80">
            <ZoomableImagePreview
              alt={source.fileName}
              className="h-full w-full"
              detailSrc={source.detailPreviewSrc}
              imageOverlay={cropOverlay}
              interactionSrc={source.previewSrc}
              labels={{
                fit: t('export.exportDialog.previewFit'),
                toolbar: t('export.exportDialog.previewToolbar'),
                zoomIn: t('export.exportDialog.previewZoomIn'),
                zoomOut: t('export.exportDialog.previewZoomOut'),
              }}
              sourceSize={{
                width: (settings.resizeWidth * source.width) / visibleSourceWidth,
                height: (settings.resizeHeight * source.height) / visibleSourceHeight,
              }}
            />
            <div className="pointer-events-none absolute left-3 top-3 rounded-md border border-white/10 bg-black/68 px-2 py-1 text-[11px] text-white/78 shadow-sm">
              {visibleSourceWidth} × {visibleSourceHeight} → {settings.resizeWidth} × {settings.resizeHeight}
            </div>
          </section>

          <aside className="min-h-0 overflow-y-auto border-t border-border-color bg-surface p-3 custom-scrollbar min-[900px]:border-l min-[900px]:border-t-0">
            <fieldset className="min-w-0 space-y-3 disabled:opacity-70" disabled={isExporting}>
              <section className={sectionClassName}>
                <h3 className="mb-2 text-xs font-semibold text-text-primary">{t('export.sections.fileSettings')}</h3>
                <div
                  aria-label={t('export.sections.fileSettings')}
                  className="grid grid-cols-3 gap-1.5"
                  role="radiogroup"
                >
                  {EXPORT_DIALOG_FORMATS.map((format) => (
                    <button
                      aria-checked={settings.format === format.id}
                      aria-label={`${format.label}, ${t('export.status.estimatedSize', {
                        size: formatEstimatedBytes(estimatedFileSizes[format.id]),
                      })}`}
                      className={`ui-surface-button flex min-h-10 flex-col items-center justify-center rounded-md px-1 py-1.5 text-xs font-medium transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent ${
                        settings.format === format.id
                          ? 'bg-accent/13 text-text-primary'
                          : 'bg-bg-primary/45 text-text-secondary hover:bg-card-active hover:text-text-primary'
                      }`}
                      key={format.id}
                      onClick={() => handleFormatChange(format.id)}
                      role="radio"
                      type="button"
                    >
                      <span>{format.label}</span>
                      <span
                        className={`mt-0.5 text-[10px] font-normal tabular-nums ${
                          settings.format === format.id ? 'text-accent' : 'text-text-secondary/80'
                        }`}
                      >
                        ≈ {formatEstimatedBytes(estimatedFileSizes[format.id])}
                      </span>
                    </button>
                  ))}
                </div>
                {settings.format === 'jpeg' && cropEdges && !exportCrop && (
                  <div className="mt-2 space-y-2 rounded-md border border-border-color bg-bg-primary/50 p-2.5">
                    <p className="semantic-status text-xs leading-snug" data-tone="warning" role="status">
                      <TriangleAlert aria-hidden="true" className="shrink-0" size={14} />
                      <span>{t('export.exportDialog.cropTransparentEdges')}</span>
                    </p>
                    <div className="flex flex-wrap gap-1.5">
                      {cropEdges.trimmedCrop && (
                        <Button
                          size="sm"
                          type="button"
                          variant="secondary"
                          onClick={() =>
                            setSettings((current) =>
                              resizeExportForCrop(current, source, cropEdges.trimmedCrop ?? undefined),
                            )
                          }
                        >
                          {t('export.exportDialog.trimExportEdges')}
                        </Button>
                      )}
                      <Button size="sm" type="button" variant="ghost" onClick={() => handleFormatChange('png')}>
                        {t('export.exportDialog.exportAsPng')}
                      </Button>
                    </div>
                  </div>
                )}
                {exportCrop && (
                  <div className="mt-2 flex flex-wrap items-center justify-between gap-1.5 text-xs text-text-secondary">
                    <span role="status">{t('export.exportDialog.trimmedExportEdges')}</span>
                    <Button
                      size="sm"
                      type="button"
                      variant="ghost"
                      onClick={() => setSettings((current) => resizeExportForCrop(current, source))}
                    >
                      {t('export.exportDialog.restoreExportCrop')}
                    </Button>
                  </div>
                )}
              </section>

              <section className={sectionClassName}>
                <div className="mb-2 flex items-center justify-between gap-2">
                  <h3 className="text-xs font-semibold text-text-primary">{t('export.sections.imageSizing')}</h3>
                  <Link2 aria-hidden="true" className="text-text-secondary" size={14} />
                </div>
                <div className="grid grid-cols-3 gap-2">
                  <NumberField
                    label={t('export.exportDialog.width')}
                    onChange={updateWidth}
                    suffix="px"
                    value={settings.resizeWidth}
                  />
                  <NumberField
                    label={t('export.exportDialog.height')}
                    onChange={updateHeight}
                    suffix="px"
                    value={settings.resizeHeight}
                  />
                  <NumberField
                    label={t('export.exportDialog.scale')}
                    onChange={updatePercent}
                    suffix="%"
                    value={settings.resizePercent}
                  />
                </div>
              </section>

              <section className={sectionClassName}>
                {settings.format === 'jpeg' && (
                  <label className="block text-xs text-text-secondary">
                    <span className="mb-1.5 flex items-center justify-between">
                      {t('export.file.quality')}
                      <strong className="font-medium text-text-primary">{settings.jpegQuality}</strong>
                    </span>
                    <input
                      aria-label={t('export.file.quality')}
                      className="w-full accent-[var(--color-accent)]"
                      max={100}
                      min={1}
                      onChange={(event) => updateSettings({ jpegQuality: Number(event.target.value) })}
                      type="range"
                      value={settings.jpegQuality}
                    />
                  </label>
                )}
                {advancedOutput && settings.format === 'jpeg' && (
                  <Switch
                    checked={settings.hdrOutput}
                    className="mt-2"
                    label={t('export.hdr.gainMapLabel')}
                    onChange={(hdrOutput) => updateSettings({ hdrOutput })}
                  />
                )}
                <div className="mt-3">
                  <div className="mb-1.5 flex items-center justify-between text-xs text-text-secondary">
                    <span>{t('export.exportDialog.bitDepth')}</span>
                    <strong className="font-medium text-text-primary">
                      {t(settings.bitDepth === 16 ? 'export.exportDialog.bitDepth16' : 'export.exportDialog.bitDepth8')}
                    </strong>
                  </div>
                  <div
                    aria-label={t('export.exportDialog.bitDepth')}
                    className="grid grid-cols-2 gap-1.5"
                    role="radiogroup"
                  >
                    {[8, 16].map((depth) => {
                      const isUnsupported = depth === 16 && !supports16Bit;
                      return (
                        <button
                          aria-checked={settings.bitDepth === depth}
                          className={`ui-surface-button min-h-8 rounded-md px-2 text-xs font-medium transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-45 ${
                            settings.bitDepth === depth
                              ? 'bg-accent/13 text-text-primary'
                              : 'bg-bg-primary/45 text-text-secondary hover:bg-card-active hover:text-text-primary'
                          }`}
                          disabled={isExporting || isUnsupported}
                          key={depth}
                          onClick={() => updateSettings({ bitDepth: depth as 8 | 16 })}
                          role="radio"
                          type="button"
                        >
                          {t(depth === 16 ? 'export.exportDialog.bitDepth16' : 'export.exportDialog.bitDepth8')}
                        </button>
                      );
                    })}
                  </div>
                  {!supports16Bit && (
                    <p className="mt-1.5 text-[10px] text-text-secondary">{t('export.exportDialog.bitDepth8Only')}</p>
                  )}
                </div>
              </section>

              <details className="group/export-advanced">
                <summary className="flex min-h-8 cursor-pointer list-none items-center justify-between gap-2 rounded px-1 text-xs font-medium text-text-primary focus-visible:outline focus-visible:outline-accent [&::-webkit-details-marker]:hidden">
                  <span>{t('export.sections.advanced')}</span>
                  <span className="flex min-w-0 items-center gap-1.5 text-[10px] text-text-secondary">
                    <span className="truncate">{metadataModeOptions.find((option) => option.id === settings.metadataMode)?.label}</span>
                    <ChevronDown aria-hidden="true" className="shrink-0 group-open/export-advanced:rotate-180" size={14} />
                  </span>
                </summary>
                <div className="space-y-3 pt-2">
                  <section className={sectionClassName}>
                    <h3 className="mb-2 text-xs font-semibold text-text-primary">{t('export.sections.metadata')}</h3>
                    <div aria-label={t('export.sections.metadata')} className="grid gap-1.5" role="radiogroup">
                      {metadataModeOptions.map((option) => (
                        <MetadataModeButton
                          checked={settings.metadataMode === option.id}
                          key={option.id}
                          label={option.label}
                          onClick={() => updateSettings({ metadataMode: option.id })}
                        />
                      ))}
                    </div>
                    {settings.metadataMode === 'all' && (
                      <Switch
                        checked={settings.stripGps}
                        className="mt-3"
                        id="export-dialog-strip-gps"
                        label={t('export.metadata.removeGps')}
                        onChange={(stripGps) => updateSettings({ stripGps })}
                      />
                    )}
                    <div className="mt-3 border-t border-border-color/75 pt-1.5">
                      <button
                        aria-controls="export-dialog-metadata-details"
                        aria-expanded={isMetadataExpanded}
                        className="flex min-h-8 w-full items-center justify-between gap-3 rounded-md px-1.5 text-left text-xs text-text-secondary transition-colors hover:bg-card-active hover:text-text-primary focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent"
                        onClick={() => setIsMetadataExpanded((expanded) => !expanded)}
                        type="button"
                      >
                        <span className="font-medium">{t('editor.metadata.extendedExif.title')}</span>
                        <span className="flex shrink-0 items-center gap-1.5 tabular-nums">
                          <span>{metadataEntries.length}</span>
                          <ChevronDown
                            aria-hidden="true"
                            className={`transition-transform duration-150 motion-reduce:transition-none ${
                              isMetadataExpanded ? 'rotate-180' : ''
                            }`}
                            size={14}
                          />
                        </span>
                      </button>
                      {isMetadataExpanded && (
                        <div className="pt-1.5" id="export-dialog-metadata-details">
                          {metadataEntries.length > 0 ? (
                            <dl className="max-h-52 overflow-y-auto rounded-md bg-bg-primary/32 px-2 custom-scrollbar">
                              {metadataEntries.map((entry) => (
                                <div
                                  className="grid grid-cols-[minmax(5.75rem,0.8fr)_minmax(0,1.2fr)] gap-3 border-b border-border-color/55 py-2 last:border-b-0"
                                  key={entry.key}
                                >
                                  <dt className="break-words text-[10px] font-medium leading-4 text-text-secondary">
                                    {formatMetadataKey(entry.key)}
                                  </dt>
                                  <dd className="min-w-0 whitespace-pre-wrap break-words text-[10px] leading-4 text-text-primary [overflow-wrap:anywhere]">
                                    {entry.value}
                                  </dd>
                                </div>
                              ))}
                            </dl>
                          ) : (
                            <p className="rounded-md bg-bg-primary/32 px-2.5 py-2 text-[10px] text-text-secondary">
                              {t('export.exportDialog.metadataNone')}
                            </p>
                          )}
                        </div>
                      )}
                    </div>
                  </section>

                  {settings.metadataMode !== 'none' && (
                    <section className={sectionClassName}>
                      <h3 className="mb-2 text-xs font-semibold text-text-primary">
                        {t('export.exportDialog.copyrightTitle')}
                      </h3>
                      <div className="grid gap-2">
                        {copyrightFields.map(({ field, label, maxLength }) => (
                          <label className="grid gap-1 text-[11px] text-text-secondary" key={field}>
                            <span>{label}</span>
                            {field === 'description' ? (
                              <textarea
                                className={`${fieldClassName} h-16 resize-y py-2`}
                                maxLength={maxLength}
                                onChange={(event) => updateMetadataField(field, event.target.value)}
                                value={settings[field]}
                              />
                            ) : (
                              <input
                                className={fieldClassName}
                                maxLength={maxLength}
                                onChange={(event) => updateMetadataField(field, event.target.value)}
                                type="text"
                                value={settings[field]}
                              />
                            )}
                          </label>
                        ))}
                      </div>
                    </section>
                  )}

                  <section className={sectionClassName}>
                    <h3 className="mb-2 text-xs font-semibold text-text-primary">{t('export.exportDialog.colorSpace')}</h3>
                    {advancedOutput ? (
                      <label className="mb-2 flex items-center justify-between gap-2 text-xs text-text-secondary">
                        {t('export.exportDialog.convertTo')}
                        <select
                          className={fieldClassName}
                          disabled={isHdrJpeg}
                          onChange={(event) =>
                            updateSettings({ colorSpace: event.target.value as ExportDialogSettings['colorSpace'] })
                          }
                          value={colorSpace}
                        >
                          <option value="srgb">{t('export.exportDialog.srgb')}</option>
                          <option value="display-p3">{t('export.exportDialog.displayP3')}</option>
                          <option value="rec2020">{t('export.exportDialog.rec2020')}</option>
                        </select>
                      </label>
                    ) : (
                      <div className="mb-2 flex h-8 items-center justify-between rounded-md border border-border-color bg-bg-primary/35 px-2.5 text-xs">
                        <span className="text-text-secondary">{t('export.exportDialog.convertTo')}</span>
                        <strong className="font-medium text-text-primary">{t('export.exportDialog.srgb')}</strong>
                      </div>
                    )}
                    <Switch
                      checked={settings.embedColorProfile || colorSpace !== 'srgb'}
                      disabled={colorSpace !== 'srgb'}
                      id="export-dialog-embed-profile"
                      label={t('export.exportDialog.embedProfile')}
                      onChange={(embedColorProfile) => updateSettings({ embedColorProfile })}
                    />
                  </section>
                  {advancedOutput && (
                    <>
                      <section className={sectionClassName}>
                        <label className="block text-xs text-text-secondary">
                          <span className="mb-2 block font-semibold text-text-primary">
                            {t('export.sections.outputSharpening')}
                          </span>
                          <select
                            className={fieldClassName}
                            onChange={(event) =>
                              updateSettings({
                                outputSharpening: event.target.value as ExportDialogSettings['outputSharpening'],
                              })
                            }
                            value={settings.outputSharpening}
                          >
                            <option value="none">{t('export.sharpening.none')}</option>
                            <option value="screen">{t('export.sharpening.screen')}</option>
                            <option value="matte">{t('export.sharpening.matte')}</option>
                            <option value="glossy">{t('export.sharpening.glossy')}</option>
                          </select>
                        </label>
                        {settings.outputSharpening !== 'none' && (
                          <select
                            aria-label={t('export.sections.outputSharpening')}
                            className={`${fieldClassName} mt-2`}
                            onChange={(event) =>
                              updateSettings({
                                outputSharpeningAmount: event.target
                                  .value as ExportDialogSettings['outputSharpeningAmount'],
                              })
                            }
                            value={settings.outputSharpeningAmount}
                          >
                            <option value="low">{t('export.sharpening.amountLow')}</option>
                            <option value="standard">{t('export.sharpening.amountStandard')}</option>
                            <option value="high">{t('export.sharpening.amountHigh')}</option>
                          </select>
                        )}
                      </section>
                    </>
                  )}
                  <div className="flex items-center justify-between gap-3 px-1 text-[11px] text-text-secondary">
                    <span>{t('export.exportDialog.resample')}</span>
                    <span className="text-text-primary">{t('export.exportDialog.resampleLanczos')}</span>
                  </div>
                </div>
              </details>
            </fieldset>
          </aside>
        </div>

        <footer className="flex min-h-14 shrink-0 items-center justify-between gap-3 border-t border-border-color px-4 py-2">
          <div className="min-w-0">
            {error ? (
              <p className="max-h-20 overflow-y-auto break-words text-xs text-status-error [overflow-wrap:anywhere]" role="alert">
                {error}
              </p>
            ) : (
              <p className="flex flex-wrap gap-x-2 text-[11px] text-text-secondary tabular-nums" aria-live="polite">
                <span className="font-medium text-text-primary">{formatLabel}</span>
                <span>{settings.resizeWidth} × {settings.resizeHeight}</span>
                <span>≈ {formatEstimatedBytes(estimatedFileSizes[settings.format])}</span>
              </p>
            )}
          </div>
          <div className="flex shrink-0 gap-2">
            <Button
              className="bg-surface text-text-primary hover:bg-card-active"
              disabled={isExporting}
              onClick={onClose}
            >
              {t('export.exportDialog.cancel')}
            </Button>
            <Button disabled={isExporting} onClick={handleExport}>
              {isExporting ? (
                <Loader2 aria-hidden="true" className="animate-spin" size={15} />
              ) : (
                <Save aria-hidden="true" size={15} />
              )}
              {exportPhase === 'choosingDestination'
                ? t('export.status.choosingDestination')
                : isExporting
                  ? t('export.status.exporting')
                  : t('export.exportDialog.export')}
            </Button>
          </div>
        </footer>
      </div>
    </div>
  );
}
