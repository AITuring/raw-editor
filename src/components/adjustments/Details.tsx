import { useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { Info, Sparkles } from 'lucide-react';
import Slider from '../ui/Slider';
import Switch from '../ui/Switch';
import { Adjustments, DetailsAdjustment } from '../../utils/adjustments';
import { AppSettings } from '../ui/AppProperties';
import Text from '../ui/Text';
import { TextVariants } from '../../types/typography';
import { useEditorStore } from '../../store/useEditorStore';
import { useUIStore } from '../../store/useUIStore';
import { AdjustmentSubsection } from '../ui/AdjustmentSubsection';

interface DetailsPanelProps {
  adjustments: Adjustments;
  setAdjustments(adjustments: Partial<Adjustments>): any;
  appSettings: AppSettings | null;
  isForMask?: boolean;
  onDragStateChange?: (isDragging: boolean) => void;
  variant?: 'all' | 'presence' | 'presenceBare' | 'detail' | 'optics';
}

export default function DetailsPanel({
  adjustments,
  setAdjustments,
  appSettings,
  isForMask = false,
  onDragStateChange,
  variant = 'all',
}: DetailsPanelProps) {
  const { t } = useTranslation();
  const selectedImage = useEditorStore((state) => state.selectedImage);
  const setUI = useUIStore((state) => state.setUI);
  const isMaskingDraggingRef = useRef(false);
  const isAltHeldRef = useRef(false);

  useEffect(() => {
    const syncMaskPreview = () => {
      const shouldShow = !isForMask && isMaskingDraggingRef.current && isAltHeldRef.current;
      setAdjustments((prev: Partial<Adjustments>) =>
        Boolean(prev.showSharpnessMask) === shouldShow ? prev : { ...prev, showSharpnessMask: shouldShow },
      );
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Alt') {
        isAltHeldRef.current = true;
        syncMaskPreview();
      }
    };
    const handleKeyUp = (event: KeyboardEvent) => {
      if (event.key === 'Alt') {
        isAltHeldRef.current = false;
        syncMaskPreview();
      }
    };
    const handleBlur = () => {
      isAltHeldRef.current = false;
      isMaskingDraggingRef.current = false;
      syncMaskPreview();
    };
    window.addEventListener('keydown', handleKeyDown);
    window.addEventListener('keyup', handleKeyUp);
    window.addEventListener('blur', handleBlur);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
      window.removeEventListener('keyup', handleKeyUp);
      window.removeEventListener('blur', handleBlur);
      setAdjustments((prev: Partial<Adjustments>) =>
        prev.showSharpnessMask ? { ...prev, showSharpnessMask: false } : prev,
      );
    };
  }, [isForMask, setAdjustments]);

  const handleAdjustmentChange = (key: string, value: string, isFloat = false) => {
    const numericValue = isFloat ? parseFloat(value) : parseInt(value, 10);
    setAdjustments((prev: Partial<Adjustments>) => ({ ...prev, [key]: numericValue }));
  };

  const adjustmentVisibility = appSettings?.adjustmentVisibility || {};
  const showSharpening = variant === 'all' || variant === 'detail';
  const showPresence = variant === 'all' || variant === 'presence' || variant === 'presenceBare';
  const showNoiseReduction = variant === 'all' || variant === 'detail';
  const showChromaticAberration = variant === 'all' || variant === 'optics';

  const openDenoise = () => {
    if (!selectedImage) return;
    setUI({
      denoiseModalState: {
        isOpen: true,
        isProcessing: false,
        previewBase64: null,
        error: null,
        targetPaths: [selectedImage.path],
        progressMessage: null,
        isRaw: selectedImage.isRaw,
      },
    });
  };

  return (
    <div className="camera-raw-section-body">
      {!isForMask && showSharpening && adjustmentVisibility.sharpening !== false && (
        <AdjustmentSubsection title={t('adjustments.details.rawProcessing')}>
          <button className="camera-raw-action-row" disabled={!selectedImage} onClick={openDenoise} type="button">
            <Sparkles aria-hidden="true" size={15} strokeWidth={1.8} />
            <span className="min-w-0 grow">
              <span className="camera-raw-action-title">{t('modals.denoise.titleSingle')}</span>
              <span className="camera-raw-action-description">{t('modals.denoise.description')}</span>
            </span>
          </button>
          <div className="camera-raw-capability-list">
            <Switch
              checked={Boolean(selectedImage?.isRaw && adjustments.rawDetails)}
              disabled={!selectedImage?.isRaw}
              label={t('adjustments.details.rawDetails')}
              onChange={(checked) =>
                setAdjustments((prev: Partial<Adjustments>) => ({ ...prev, rawDetails: checked }))
              }
            />
          </div>
        </AdjustmentSubsection>
      )}

      {showSharpening && adjustmentVisibility.sharpening !== false && (
        <AdjustmentSubsection
          title={t('adjustments.details.sharpening')}
          description={
            !isForMask ? (
              <span className="inline-flex items-start gap-1">
                <Info aria-hidden="true" className="mt-0.5 shrink-0" size={12} />
                {t('adjustments.details.sharpeningPipelineNote')}
              </span>
            ) : undefined
          }
        >
          <Slider
            label={t('adjustments.effects.amount')}
            max={100}
            min={isForMask ? -100 : 0}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.Sharpness, e.target.value)}
            step={1}
            value={adjustments.sharpness}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.details.masking')}
            max={80}
            min={0}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.SharpnessThreshold, e.target.value)}
            step={1}
            value={adjustments.sharpnessThreshold ?? 15}
            onDragStateChange={(isDragging) => {
              isMaskingDraggingRef.current = isDragging;
              const shouldShow = !isForMask && isDragging && isAltHeldRef.current;
              setAdjustments((prev: Partial<Adjustments>) =>
                Boolean(prev.showSharpnessMask) === shouldShow ? prev : { ...prev, showSharpnessMask: shouldShow },
              );
              onDragStateChange?.(isDragging);
            }}
            defaultValue={15}
            fillOrigin="min"
          />
          {!isForMask && (
            <>
              <Slider
                label={t('adjustments.details.radius')}
                max={3.0}
                min={0.5}
                defaultValue={1.0}
                onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.SharpeningRadius, e.target.value, true)}
                step={0.1}
                value={adjustments.sharpeningRadius ?? 1.0}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
              <Slider
                label={t('adjustments.details.detail')}
                max={100}
                min={0}
                defaultValue={25}
                onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.SharpeningDetail, e.target.value)}
                step={1}
                value={adjustments.sharpeningDetail ?? 25}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
            </>
          )}
        </AdjustmentSubsection>
      )}

      {showPresence && adjustmentVisibility.presence !== false && (
        <AdjustmentSubsection className={variant === 'presenceBare' ? 'is-bare' : undefined}>
          {variant !== 'presenceBare' && (
            <Text variant={TextVariants.heading} className="mb-2">
              {t('adjustments.details.presence')}
            </Text>
          )}
          <Slider
            label={t('adjustments.details.clarity')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.Clarity, e.target.value)}
            step={1}
            value={adjustments.clarity}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.details.dehaze')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.Dehaze, e.target.value)}
            step={1}
            value={adjustments.dehaze}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={variant === 'presenceBare' ? t('adjustments.details.texture') : t('adjustments.details.structure')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.Structure, e.target.value)}
            step={1}
            value={adjustments.structure}
            onDragStateChange={onDragStateChange}
          />
          {!isForMask && variant !== 'presenceBare' && (
            <Slider
              label={t('adjustments.details.centre')}
              max={100}
              min={-100}
              onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.Centré, e.target.value)}
              step={1}
              value={adjustments.centré}
              onDragStateChange={onDragStateChange}
            />
          )}
        </AdjustmentSubsection>
      )}

      {showNoiseReduction && adjustmentVisibility.noiseReduction !== false && (
        <AdjustmentSubsection
          title={t('adjustments.details.noiseReduction')}
          description={!isForMask ? t('adjustments.details.previewAt100') : undefined}
        >
          <Slider
            label={t('adjustments.details.luminance')}
            max={100}
            min={isForMask ? -100 : 0}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.LumaNoiseReduction, e.target.value)}
            step={1}
            value={adjustments.lumaNoiseReduction}
            onDragStateChange={onDragStateChange}
          />
          {!isForMask && (
            <>
              <Slider
                label={t('adjustments.details.lumaDetail')}
                max={100}
                min={0}
                defaultValue={50}
                onChange={(e: any) =>
                  handleAdjustmentChange(DetailsAdjustment.LumaNoiseReductionDetail, e.target.value)
                }
                step={1}
                value={adjustments.lumaNoiseReductionDetail ?? 50}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
              <Slider
                label={t('adjustments.details.lumaContrast')}
                max={100}
                min={0}
                defaultValue={0}
                onChange={(e: any) =>
                  handleAdjustmentChange(DetailsAdjustment.LumaNoiseReductionContrast, e.target.value)
                }
                step={1}
                value={adjustments.lumaNoiseReductionContrast ?? 0}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
            </>
          )}
          <Slider
            label={t('adjustments.details.color')}
            max={100}
            min={isForMask ? -100 : 0}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.ColorNoiseReduction, e.target.value)}
            step={1}
            value={adjustments.colorNoiseReduction}
            onDragStateChange={onDragStateChange}
          />
          {!isForMask && (
            <>
              <Slider
                label={t('adjustments.details.colorDetail')}
                max={100}
                min={0}
                defaultValue={50}
                onChange={(e: any) =>
                  handleAdjustmentChange(DetailsAdjustment.ColorNoiseReductionDetail, e.target.value)
                }
                step={1}
                value={adjustments.colorNoiseReductionDetail ?? 50}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
              <Slider
                label={t('adjustments.details.colorSmoothness')}
                max={100}
                min={0}
                defaultValue={50}
                onChange={(e: any) =>
                  handleAdjustmentChange(DetailsAdjustment.ColorNoiseReductionSmoothness, e.target.value)
                }
                step={1}
                value={adjustments.colorNoiseReductionSmoothness ?? 50}
                onDragStateChange={onDragStateChange}
                fillOrigin="min"
              />
            </>
          )}
        </AdjustmentSubsection>
      )}

      {!isForMask && showChromaticAberration && adjustmentVisibility.chromaticAberration !== false && (
        <AdjustmentSubsection title={t('adjustments.details.chromaticAberration')}>
          <Slider
            label={t('adjustments.details.redCyan')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(DetailsAdjustment.ChromaticAberrationRedCyan, e.target.value)}
            step={1}
            value={adjustments.chromaticAberrationRedCyan}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.details.blueYellow')}
            max={100}
            min={-100}
            onChange={(e: any) =>
              handleAdjustmentChange(DetailsAdjustment.ChromaticAberrationBlueYellow, e.target.value)
            }
            step={1}
            value={adjustments.chromaticAberrationBlueYellow}
            onDragStateChange={onDragStateChange}
          />
        </AdjustmentSubsection>
      )}
    </div>
  );
}
