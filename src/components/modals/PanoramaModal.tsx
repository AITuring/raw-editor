import { useState, useEffect, useCallback, useMemo, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { CheckCircle, XCircle, Loader2, Save, RefreshCw, Layers } from 'lucide-react';
import { motion } from 'framer-motion';
import Button from '../ui/Button';
import Switch from '../ui/Switch';
import Slider from '../ui/Slider';
import TaskProgress from '../ui/TaskProgress';
import Text from '../ui/Text';
import { TextColors, TextVariants } from '../../types/typography';
import { getMessageTaskProgress } from '../../utils/taskProgress';

export interface PanoramaStitchOptions {
  projection: 'spherical' | 'cylindrical' | 'perspective';
  boundaryWarp: number;
  fillEdges: boolean;
  autoCrop: boolean;
}

interface PanoramaModalProps {
  error: string | null;
  finalImageBase64: string | null;
  imageCount?: number;
  isOpen: boolean;
  isProcessing: boolean;
  loadingImageUrl?: string | null;
  onClose(): void;
  onOpenFile(path: string): void;
  onSave(): Promise<string>;
  onStitch(options: PanoramaStitchOptions): void;
  progressMessage: string | null;
}

export default function PanoramaModal({
  error,
  finalImageBase64,
  imageCount,
  isOpen,
  isProcessing,
  loadingImageUrl,
  onClose,
  onOpenFile,
  onSave,
  onStitch,
  progressMessage,
}: PanoramaModalProps) {
  const { t } = useTranslation();
  const [isMounted, setIsMounted] = useState(false);
  const [show, setShow] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [savedPath, setSavedPath] = useState<string | null>(null);
  const [projection, setProjection] = useState<'spherical' | 'cylindrical' | 'perspective'>('spherical');
  const [boundaryWarp, setBoundaryWarp] = useState(0);
  const [fillEdges, setFillEdges] = useState(false);
  const [autoCrop, setAutoCrop] = useState(true);
  const panoramaProgress = useMemo(() => getMessageTaskProgress(progressMessage, 'panorama'), [progressMessage]);

  const mouseDownTarget = useRef<EventTarget | null>(null);

  useEffect(() => {
    if (isOpen) {
      setIsMounted(true);
      const timer = setTimeout(() => setShow(true), 10);
      return () => clearTimeout(timer);
    } else {
      setShow(false);
      const timer = setTimeout(() => {
        setIsMounted(false);
        setSavedPath(null);
        setIsSaving(false);
      }, 300);
      return () => clearTimeout(timer);
    }
  }, [isOpen]);

  const handleClose = useCallback(() => {
    if (isSaving) return;
    onClose();
  }, [onClose, isSaving]);

  const handleBackdropMouseDown = (e: React.MouseEvent) => {
    mouseDownTarget.current = e.target;
  };

  const handleBackdropClick = (e: React.MouseEvent) => {
    if (e.target === e.currentTarget && mouseDownTarget.current === e.currentTarget) {
      handleClose();
    }
    mouseDownTarget.current = null;
  };

  const handleSave = async () => {
    setIsSaving(true);
    try {
      const path = await onSave();
      setSavedPath(path);
    } catch (e) {
      console.error(e);
    } finally {
      setIsSaving(false);
    }
  };

  const handleOpen = () => {
    if (savedPath) {
      onOpenFile(savedPath);
      handleClose();
    }
  };

  const renderContent = () => {
    if (error) {
      return (
        <div className="flex flex-col items-center justify-center py-10 h-[460px]">
          <div className="flex items-center justify-center mb-6">
            <XCircle className="w-12 h-12 text-status-error" />
          </div>
          <Text variant={TextVariants.title} className="mb-2 text-center">
            {t('modals.panorama.failed')}
          </Text>
          <Text className="text-center p-4 rounded-lg bg-bg-primary max-w-md mt-2 leading-relaxed">
            {String(error)}
          </Text>
        </div>
      );
    }

    if (finalImageBase64 && !isProcessing) {
      return (
        <div className="w-full">
          <div className="flex max-h-[500px] w-full items-center justify-center overflow-hidden rounded-lg border border-border-color bg-[#111]">
            <img
              src={finalImageBase64}
              alt="Stitched Panorama"
              className="w-full h-full object-contain max-h-[500px]"
            />
          </div>
          {savedPath && (
            <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.3 }}>
              <Text
                as="div"
                variant={TextVariants.heading}
                color={TextColors.success}
                className="flex items-center justify-center gap-2 mt-4"
              >
                <CheckCircle className="w-5 h-5" />
                <span>{t('modals.panorama.savedSuccess')}</span>
              </Text>
            </motion.div>
          )}
        </div>
      );
    }

    if (isProcessing) {
      return (
        <div className="flex h-[460px] overflow-hidden rounded-lg border border-border-color">
          <div className="w-2/5 relative overflow-hidden shrink-0 bg-[#0a0a0a] flex items-center justify-center">
            {loadingImageUrl ? (
              <img src={loadingImageUrl} alt="Source preview" className="w-full h-full object-cover" />
            ) : (
              <div className="w-full h-full bg-surface/50" />
            )}
          </div>
          <div className="flex-1 flex flex-col items-center justify-center px-12 bg-bg-primary">
            <motion.div
              initial={{ opacity: 0, y: 20 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ delay: 0.1, duration: 0.4 }}
              className="flex flex-col items-center w-full"
            >
              <Text variant={TextVariants.title} className="mb-2 text-center">
                {t('modals.panorama.stitchingProgress')}
              </Text>
              <TaskProgress
                ariaLabel={t('modals.panorama.stitchingProgress')}
                className="mt-5 max-w-sm"
                indeterminate={panoramaProgress.value === null}
                label={progressMessage || t('modals.panorama.initializing')}
                showPercentage={panoramaProgress.exact}
                value={panoramaProgress.value}
              />

              <Text variant={TextVariants.small} className="mt-6 text-center max-w-xs opacity-60">
                {t('modals.panorama.speedNotice')}
              </Text>
            </motion.div>
          </div>
        </div>
      );
    }

    return (
      <div className="flex flex-col items-center justify-center h-[460px]">
        <div className="flex items-center justify-center mb-6">
          <Layers className="w-12 h-12 text-accent" />
        </div>
        <Text variant={TextVariants.title} className="mb-3 text-center">
          {t('modals.panorama.title')}
        </Text>
        <Text className="text-center max-w-md leading-relaxed text-text-secondary mb-5">
          {imageCount ? t('modals.panorama.descCount', { count: imageCount }) : t('modals.panorama.descGeneric')}
        </Text>
        <div className="w-full max-w-sm rounded-lg bg-bg-secondary/70 p-3.5 space-y-3">
          <div className="space-y-1.5">
            <span className="text-xs font-medium text-text-secondary">{t('modals.panorama.projection')}</span>
            <div className="grid grid-cols-3 gap-1">
              {(['spherical', 'cylindrical', 'perspective'] as const).map((proj) => (
                <button
                  aria-pressed={projection === proj}
                  className={`rounded px-2 py-1 text-[11px] transition-colors ${
                    projection === proj
                      ? 'bg-accent text-button-text font-medium'
                      : 'bg-bg-tertiary text-text-secondary hover:text-text-primary'
                  }`}
                  key={proj}
                  onClick={() => setProjection(proj)}
                  type="button"
                >
                  {t(`modals.panorama.projections.${proj}`)}
                </button>
              ))}
            </div>
          </div>
          <Slider
            defaultValue={0}
            fillOrigin="min"
            label={t('modals.panorama.boundaryWarp')}
            max={100}
            min={0}
            onChange={(event) => setBoundaryWarp(Number(event.target.value))}
            step={1}
            value={boundaryWarp}
          />
          <Switch checked={fillEdges} label={t('modals.panorama.fillEdges')} onChange={setFillEdges} />
          <Switch checked={autoCrop} label={t('modals.panorama.autoCrop')} onChange={setAutoCrop} />
        </div>
      </div>
    );
  };

  const renderButtons = () => {
    if (error) {
      return (
        <Button onClick={handleClose} className="w-full">
          {t('modals.panorama.close')}
        </Button>
      );
    }

    if (savedPath) {
      return (
        <>
          <Button onClick={handleClose} variant="secondary">
            {t('modals.panorama.close')}
          </Button>
          <Button onClick={handleOpen}>{t('modals.panorama.openInEditor')}</Button>
        </>
      );
    }

    const disabled = isProcessing || isSaving;

    return (
      <div className={`w-full flex items-center justify-end gap-2 ${disabled ? 'opacity-50 pointer-events-none' : ''}`}>
        <Button onClick={handleClose} variant="secondary">
          {finalImageBase64 ? t('modals.panorama.close') : t('modals.panorama.cancel')}
        </Button>

        <Button onClick={() => onStitch({ projection, boundaryWarp, fillEdges, autoCrop })} disabled={isProcessing} variant={finalImageBase64 ? 'secondary' : 'primary'}>
          {isProcessing ? (
            <Loader2 className="animate-spin mr-2" size={16} />
          ) : finalImageBase64 ? (
            <RefreshCw className="mr-2" size={16} />
          ) : (
            <Layers className="mr-2" size={16} />
          )}
          {finalImageBase64 ? t('modals.panorama.retry') : t('modals.panorama.start')}
        </Button>

        {finalImageBase64 && (
          <Button onClick={handleSave} disabled={isSaving || isProcessing}>
            {isSaving ? <Loader2 className="animate-spin mr-2" size={16} /> : <Save className="mr-2" size={16} />}
            {t('modals.panorama.save')}
          </Button>
        )}
      </div>
    );
  };

  if (!isMounted) return null;

  return (
    <div
      className={`app-modal-backdrop ${show ? 'opacity-100' : 'opacity-0'}`}
      onMouseDown={handleBackdropMouseDown}
      onClick={handleBackdropClick}
    >
      <div
        className={`app-modal-surface app-modal-surface--padded max-w-4xl ${
          show ? 'translate-y-0 scale-100 opacity-100' : '-translate-y-2 scale-[0.98] opacity-0'
        }`}
        onClick={(e) => e.stopPropagation()}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex flex-col">
          {renderContent()}
          {isSaving && (
            <TaskProgress
              ariaLabel={t('modals.panorama.save')}
              className="mt-4"
              compact
              indeterminate
              label={t('modals.panorama.save')}
            />
          )}
          <div className={`app-modal-footer ${savedPath ? 'is-result' : ''}`}>{renderButtons()}</div>
        </div>
      </div>
    </div>
  );
}
