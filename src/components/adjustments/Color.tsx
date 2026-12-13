import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import { convertProcessUnits } from '../../utils/processUnits';
import { invoke } from '@tauri-apps/api/core';
import { Crosshair, Loader2, Pipette, Sliders } from 'lucide-react';
import { motion, AnimatePresence } from 'framer-motion';
import { useTranslation } from 'react-i18next';
import { message } from '../ui/messageApi';
import Dropdown from '../ui/Dropdown';
import Slider from '../ui/Slider';
import Switch from '../ui/Switch';
import ColorWheel from '../ui/ColorWheel';
import PointColorPanel from './PointColorPanel';
import { ColorAdjustment, ColorCalibration, HueSatLum, INITIAL_ADJUSTMENTS } from '../../utils/adjustments';
import { Adjustments, ColorGrading } from '../../utils/adjustments';
import { AppSettings, Invokes, SelectedImage } from '../ui/AppProperties';
import Text from '../ui/Text';
import { TextVariants } from '../../types/typography';
import { AdjustmentSubsection, AdjustmentTabs } from '../ui/AdjustmentSubsection';
import { useEditorStore } from '../../store/useEditorStore';
import {
  WHITE_BALANCE_PRESETS,
  cameraRawTintToRelative,
  inferAsShotKelvin,
  kelvinToRelativeTemperature,
  relativeTemperatureToKelvin,
  relativeTintToCameraRaw,
  type WhiteBalanceMode,
} from '../../utils/whiteBalance';

interface ColorProps {
  baseHue: number;
  name: string;
  label: string;
}

interface ColorPanelProps {
  adjustments: Adjustments;
  setAdjustments(adjustments: Partial<Adjustments> | ((previous: Adjustments) => Adjustments)): any;
  appSettings: AppSettings | null;
  selectedImage?: SelectedImage | null;
  isForMask?: boolean;
  isWbPickerActive?: boolean;
  toggleWbPicker?: () => void;
  onDragStateChange?: (isDragging: boolean) => void;
  variant?: 'all' | 'whiteBalance' | 'presence' | 'presenceBare' | 'mixer' | 'grading' | 'calibration';
}

type WhiteBalanceValues = Pick<Adjustments, 'temperature' | 'tint'>;

function getWhiteBalanceSource(image: SelectedImage | null | undefined, revision: number): string | null {
  return image?.isReady ? JSON.stringify([image.path, revision]) : null;
}

function canEditPhotoWhiteBalance(state: ReturnType<typeof useEditorStore.getState>): boolean {
  return Boolean(
    state.selectedImage?.isReady &&
    state.selectedImage.isNativeReady !== false &&
    !state.imageLoadError &&
    !state.provisionalPreviewSize &&
    (state.finalPreviewUrl || state.hasRenderedFirstFrame),
  );
}

function matchesWhiteBalanceSource(source: string): boolean {
  const editor = useEditorStore.getState();
  return (
    canEditPhotoWhiteBalance(editor) && getWhiteBalanceSource(editor.selectedImage, editor.imageLoadRevision) === source
  );
}

function getWhiteBalancePreset(
  mode: Exclude<WhiteBalanceMode, 'auto' | 'custom'>,
  asShotKelvin: number,
  version: number,
): WhiteBalanceValues {
  if (mode === 'asShot') return { temperature: 0, tint: 0 };
  const preset = WHITE_BALANCE_PRESETS[mode];
  return {
    temperature: kelvinToRelativeTemperature(preset.kelvin, asShotKelvin, version),
    tint: cameraRawTintToRelative(preset.tint),
  };
}

const ColorGradingPanel = ({ adjustments, setAdjustments, onDragStateChange }: ColorPanelProps) => {
  const { t } = useTranslation();
  const [activeTab, setActiveTab] = useState<'3way' | 'global'>('3way');
  const [isExpanded, setIsExpanded] = useState(false);
  const colorGrading = adjustments.colorGrading || INITIAL_ADJUSTMENTS.colorGrading;

  const handleChange = (grading: ColorGrading, newValue: HueSatLum) => {
    setAdjustments((prev: Partial<Adjustments>) => ({
      ...prev,
      colorGrading: {
        ...(prev.colorGrading || INITIAL_ADJUSTMENTS.colorGrading),
        [grading]: newValue,
      },
    }));
  };

  const handleColorGradingSliderChange = (grading: ColorGrading, value: string) => {
    setAdjustments((prev: Partial<Adjustments>) => ({
      ...prev,
      colorGrading: {
        ...(prev.colorGrading || INITIAL_ADJUSTMENTS.colorGrading),
        [grading]: parseFloat(value),
      },
    }));
  };

  const tabs = useMemo(
    () => [
      {
        id: '3way',
        label: t('adjustments.color.grading.threeWay'),
        icon: (
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="currentColor">
            <circle cx="12" cy="6" r="4.5" />
            <circle cx="5" cy="18" r="4.5" />
            <circle cx="19" cy="18" r="4.5" />
          </svg>
        ),
      },
      {
        id: 'global',
        label: t('adjustments.color.grading.global'),
        icon: (
          <div
            aria-hidden="true"
            className="w-3.5 h-3.5 rounded-full"
            style={{ background: 'linear-gradient(to top, #666, #fff)' }}
          />
        ),
      },
    ],
    [],
  );

  return (
    <div>
      <div className="flex items-center justify-start gap-2 mb-4 mt-2">
        {tabs.map((tab) => {
          const isActive = activeTab === tab.id;
          return (
            <button
              aria-label={tab.label}
              aria-pressed={isActive}
              key={tab.id}
              data-tooltip={tab.label}
              onClick={() => setActiveTab(tab.id as '3way' | 'global')}
              className={`w-7 h-7 rounded-full flex items-center justify-center transition-colors
                ${
                  isActive
                    ? 'ring-2 ring-offset-2 ring-offset-surface ring-accent text-text-primary'
                    : 'bg-bg-secondary text-text-secondary hover:text-text-primary hover:bg-bg-secondary/80'
                }`}
              type="button"
            >
              {tab.icon}
            </button>
          );
        })}

        <div className="w-px h-5 bg-text-secondary/20 mx-1" />

        <button
          aria-label={t('adjustments.color.toggleSliders')}
          aria-pressed={isExpanded}
          onClick={() => setIsExpanded(!isExpanded)}
          className={`w-7 h-7 rounded-full flex items-center justify-center transition-colors
            ${
              isExpanded
                ? 'bg-accent text-button-text'
                : 'bg-bg-secondary text-text-secondary hover:text-text-primary hover:bg-bg-secondary/80'
            }`}
          data-tooltip={t('adjustments.color.toggleSliders')}
          type="button"
        >
          <Sliders aria-hidden="true" size={14} />
        </button>
      </div>

      <div className="relative w-full mb-4">
        <AnimatePresence mode="wait">
          {activeTab === '3way' ? (
            <motion.div
              key="3way"
              initial={{ opacity: 0, x: -15 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -15 }}
              transition={{ duration: 0.2 }}
              className="w-full"
            >
              <div className="flex justify-center mb-4">
                <div className="w-[calc(50%-0.5rem)]">
                  <ColorWheel
                    defaultValue={INITIAL_ADJUSTMENTS.colorGrading.midtones}
                    label={t('adjustments.color.grading.midtones')}
                    onChange={(val: HueSatLum) => handleChange(ColorGrading.Midtones, val)}
                    value={colorGrading.midtones}
                    onDragStateChange={onDragStateChange}
                    isExpanded={isExpanded}
                  />
                </div>
              </div>
              <div className="flex justify-between mb-2 gap-4">
                <div className="w-full flex-1 min-w-0">
                  <ColorWheel
                    defaultValue={INITIAL_ADJUSTMENTS.colorGrading.shadows}
                    label={t('adjustments.color.grading.shadows')}
                    onChange={(val: HueSatLum) => handleChange(ColorGrading.Shadows, val)}
                    value={colorGrading.shadows}
                    onDragStateChange={onDragStateChange}
                    isExpanded={isExpanded}
                  />
                </div>
                <div className="w-full flex-1 min-w-0">
                  <ColorWheel
                    defaultValue={INITIAL_ADJUSTMENTS.colorGrading.highlights}
                    label={t('adjustments.color.grading.highlights')}
                    onChange={(val: HueSatLum) => handleChange(ColorGrading.Highlights, val)}
                    value={colorGrading.highlights}
                    onDragStateChange={onDragStateChange}
                    isExpanded={isExpanded}
                  />
                </div>
              </div>
            </motion.div>
          ) : (
            <motion.div
              key="global"
              initial={{ opacity: 0, x: 15 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: 15 }}
              transition={{ duration: 0.2 }}
              className="w-full flex justify-center pb-2"
            >
              <div className="w-full max-w-70">
                <ColorWheel
                  defaultValue={INITIAL_ADJUSTMENTS.colorGrading.global}
                  label={t('adjustments.color.grading.global')}
                  onChange={(val: HueSatLum) => handleChange(ColorGrading.Global, val)}
                  value={colorGrading.global || INITIAL_ADJUSTMENTS.colorGrading.global}
                  onDragStateChange={onDragStateChange}
                  isExpanded={isExpanded}
                />
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>

      <div>
        <Slider
          defaultValue={50}
          label={t('adjustments.color.grading.blending')}
          max={100}
          min={0}
          onChange={(e: any) => handleColorGradingSliderChange(ColorGrading.Blending, e.target.value)}
          step={1}
          value={colorGrading.blending}
          onDragStateChange={onDragStateChange}
        />
        <Slider
          defaultValue={0}
          label={t('adjustments.color.grading.balance')}
          max={100}
          min={-100}
          onChange={(e: any) => handleColorGradingSliderChange(ColorGrading.Balance, e.target.value)}
          step={1}
          value={colorGrading.balance}
          onDragStateChange={onDragStateChange}
        />
      </div>
    </div>
  );
};

const ColorCalibrationPanel = ({ adjustments, setAdjustments, onDragStateChange }: ColorPanelProps) => {
  const { t } = useTranslation();
  const colorCalibration = adjustments.colorCalibration || INITIAL_ADJUSTMENTS.colorCalibration;

  const primaryColors = useMemo(
    () =>
      [
        { name: 'red' as const, label: t('adjustments.color.calibration.colors.red') },
        { name: 'green' as const, label: t('adjustments.color.calibration.colors.green') },
        { name: 'blue' as const, label: t('adjustments.color.calibration.colors.blue') },
      ] as const,
    [t],
  );

  const handleShadowsChange = (value: string) => {
    setAdjustments((prev: Partial<Adjustments>) => ({
      ...prev,
      colorCalibration: {
        ...(prev.colorCalibration || INITIAL_ADJUSTMENTS.colorCalibration),
        shadowsTint: parseFloat(value),
      },
    }));
  };

  const handlePrimaryChange = (primary: 'red' | 'green' | 'blue', key: 'Hue' | 'Saturation', value: string) => {
    const fullKey = `${primary}${key}` as keyof ColorCalibration;
    setAdjustments((prev: Partial<Adjustments>) => ({
      ...prev,
      colorCalibration: {
        ...(prev.colorCalibration || INITIAL_ADJUSTMENTS.colorCalibration),
        [fullKey]: parseFloat(value),
      },
    }));
  };

  return (
    <div className="camera-raw-section-body">
      <AdjustmentSubsection title={t('adjustments.color.calibration.shadows')}>
        <Slider
          label={t('adjustments.color.calibration.tint')}
          min={-100}
          max={100}
          step={1}
          defaultValue={0}
          value={colorCalibration.shadowsTint}
          onChange={(e: any) => handleShadowsChange(e.target.value)}
          onDragStateChange={onDragStateChange}
          trackClassName="tint-gradient-track"
        />
      </AdjustmentSubsection>

      {primaryColors.map(({ name, label }) => (
        <AdjustmentSubsection key={name} title={label}>
          <Slider
            label={t('adjustments.color.calibration.hue')}
            min={-100}
            max={100}
            step={1}
            defaultValue={0}
            value={colorCalibration[`${name}Hue` as keyof ColorCalibration]}
            onChange={(event) => handlePrimaryChange(name, 'Hue', String(event.target.value))}
            onDragStateChange={onDragStateChange}
            trackClassName={`hue-slider-${name}s`}
          />
          <Slider
            label={t('adjustments.color.calibration.saturation')}
            min={-100}
            max={100}
            step={1}
            defaultValue={0}
            value={colorCalibration[`${name}Saturation` as keyof ColorCalibration]}
            onChange={(event) => handlePrimaryChange(name, 'Saturation', String(event.target.value))}
            onDragStateChange={onDragStateChange}
            trackClassName={`sat-slider-${name}s`}
          />
        </AdjustmentSubsection>
      ))}
    </div>
  );
};

export default function ColorPanel({
  adjustments,
  setAdjustments,
  appSettings,
  selectedImage,
  isForMask = false,
  isWbPickerActive = false,
  toggleWbPicker,
  onDragStateChange,
  variant = 'all',
}: ColorPanelProps) {
  const { t } = useTranslation();
  const [mixerChannel, setMixerChannel] = useState<'hue' | 'saturation' | 'luminance' | 'all'>('hue');
  const [whiteBalanceRequestSource, setWhiteBalanceRequestSource] = useState<string | null>(null);
  const whiteBalanceModeId = useId();
  const imageLoadRevision = useEditorStore((state) => state.imageLoadRevision);
  const canEditPhoto = useEditorStore(canEditPhotoWhiteBalance);
  const whiteBalanceSource = getWhiteBalanceSource(selectedImage, imageLoadRevision);
  const whiteBalanceValuePending = !isForMask && !whiteBalanceSource;
  const canEditWhiteBalance = isForMask || (Boolean(whiteBalanceSource) && canEditPhoto);
  const previewSequence = useRef(0);
  const whiteBalancePreview = useRef<Adjustments | null>(null);
  const autoWhiteBalance = useRef<{ source: string; promise: Promise<WhiteBalanceValues> } | null>(null);
  const adjustmentVisibility = appSettings?.adjustmentVisibility || {};
  const HSL_COLORS = useMemo<Array<ColorProps>>(
    () => [
      { name: 'reds', baseHue: 0, label: t('adjustments.color.mixerColors.reds') },
      { name: 'oranges', baseHue: 30, label: t('adjustments.color.mixerColors.oranges') },
      { name: 'yellows', baseHue: 60, label: t('adjustments.color.mixerColors.yellows') },
      { name: 'greens', baseHue: 120, label: t('adjustments.color.mixerColors.greens') },
      { name: 'aquas', baseHue: 180, label: t('adjustments.color.mixerColors.aquas') },
      { name: 'blues', baseHue: 240, label: t('adjustments.color.mixerColors.blues') },
      { name: 'purples', baseHue: 300, label: t('adjustments.color.mixerColors.purples') },
      { name: 'magentas', baseHue: 340, label: t('adjustments.color.mixerColors.magentas') },
    ],
    [t],
  );

  const handleAdjustmentChange = (key: ColorAdjustment, value: string) => {
    if (
      !isForMask &&
      (key === ColorAdjustment.Temperature || key === ColorAdjustment.Tint) &&
      (!whiteBalanceSource || !matchesWhiteBalanceSource(whiteBalanceSource))
    ) {
      return;
    }
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      [key]: parseFloat(value),
      ...(key === ColorAdjustment.Temperature || key === ColorAdjustment.Tint
        ? { whiteBalanceMode: 'custom' as const }
        : {}),
    }));
  };

  const version = useEditorStore((s) => s.adjustments.processVersion ?? 2);
  const asShotKelvin = useMemo(() => inferAsShotKelvin(selectedImage?.exif), [selectedImage?.exif]);
  const temperatureToKelvin = useCallback(
    (temperature: number) => relativeTemperatureToKelvin(temperature, asShotKelvin, version),
    [asShotKelvin, version],
  );
  const kelvinToTemperature = useCallback(
    (kelvin: number) => kelvinToRelativeTemperature(kelvin, asShotKelvin, version),
    [asShotKelvin, version],
  );
  const whiteBalanceMode = (adjustments.whiteBalanceMode ||
    (adjustments.temperature !== 0 || adjustments.tint !== 0 ? 'custom' : 'asShot')) as WhiteBalanceMode;
  const isCalculatingWhiteBalance =
    whiteBalanceRequestSource !== null && whiteBalanceRequestSource === whiteBalanceSource;
  const whiteBalanceOptions = useMemo(
    () => [
      {
        value: 'asShot' as const,
        label: t('adjustments.color.whiteBalanceModes.asShot'),
        description: t('adjustments.color.whiteBalanceAsShotHint'),
      },
      {
        value: 'auto' as const,
        label: t('adjustments.color.whiteBalanceModes.auto'),
        disabled: isForMask || !canEditWhiteBalance,
      },
      { value: 'daylight' as const, label: t('adjustments.color.whiteBalanceModes.daylight') },
      { value: 'cloudy' as const, label: t('adjustments.color.whiteBalanceModes.cloudy') },
      { value: 'shade' as const, label: t('adjustments.color.whiteBalanceModes.shade') },
      { value: 'tungsten' as const, label: t('adjustments.color.whiteBalanceModes.tungsten') },
      { value: 'fluorescent' as const, label: t('adjustments.color.whiteBalanceModes.fluorescent') },
      { value: 'flash' as const, label: t('adjustments.color.whiteBalanceModes.flash') },
      { value: 'custom' as const, label: t('adjustments.color.whiteBalanceModes.custom') },
    ],
    [canEditWhiteBalance, isForMask, t],
  );

  const clearWhiteBalancePreview = useCallback(() => {
    previewSequence.current += 1;
    const preview = whiteBalancePreview.current;
    whiteBalancePreview.current = null;
    const editor = useEditorStore.getState();
    if (preview && editor.previewOverride === preview) {
      editor.setEditor({ previewOverride: null });
    }
  }, []);

  useEffect(() => clearWhiteBalancePreview, [clearWhiteBalancePreview, whiteBalanceSource]);

  const calculateWhiteBalance = useCallback(
    (source: string, path: string) => {
      const cached = autoWhiteBalance.current;
      const key = JSON.stringify([source, version]);
      if (cached?.source === key) return cached.promise;

      const promise = invoke<WhiteBalanceValues>(Invokes.CalculateAutoAdjustments, {
        path,
        whiteBalance: true,
        processVersion: version,
      })
        .then(({ temperature, tint }) => ({
          temperature: Number(temperature) || 0,
          tint: Number(tint) || 0,
        }))
        .catch((error: unknown) => {
          if (autoWhiteBalance.current?.promise === promise) autoWhiteBalance.current = null;
          throw error;
        });
      autoWhiteBalance.current = { source: key, promise };
      return promise;
    },
    [version],
  );

  const handleWhiteBalanceHover = useCallback(
    (mode: WhiteBalanceMode | null) => {
      clearWhiteBalancePreview();
      if (
        isForMask ||
        !whiteBalanceSource ||
        !selectedImage?.path ||
        !mode ||
        mode === 'custom' ||
        !matchesWhiteBalanceSource(whiteBalanceSource)
      ) {
        return;
      }

      const sequence = previewSequence.current;
      const showPreview = (values: WhiteBalanceValues) => {
        if (sequence !== previewSequence.current || !matchesWhiteBalanceSource(whiteBalanceSource)) return;
        const editor = useEditorStore.getState();
        if ((editor.adjustments.processVersion ?? 2) !== version) return;
        const preview = { ...editor.adjustments, ...values, whiteBalanceMode: mode };
        whiteBalancePreview.current = preview;
        editor.setEditor({ previewOverride: preview });
      };

      if (mode === 'auto') {
        void calculateWhiteBalance(whiteBalanceSource, selectedImage.path)
          .then(showPreview)
          .catch(() => {});
      } else {
        showPreview(getWhiteBalancePreset(mode, asShotKelvin, version));
      }
    },
    [
      asShotKelvin,
      version,
      calculateWhiteBalance,
      clearWhiteBalancePreview,
      isForMask,
      selectedImage?.path,
      whiteBalanceSource,
    ],
  );

  const handleWhiteBalanceModeChange = async (mode: WhiteBalanceMode) => {
    clearWhiteBalancePreview();
    if (!isForMask && (!whiteBalanceSource || !matchesWhiteBalanceSource(whiteBalanceSource))) return;
    if (mode !== 'auto') {
      const values = mode === 'custom' ? {} : getWhiteBalancePreset(mode, asShotKelvin, version);
      setAdjustments((previous) => ({ ...previous, ...values, whiteBalanceMode: mode }));
      return;
    }
    if (isForMask || !whiteBalanceSource || !selectedImage?.path) return;

    const original = useEditorStore.getState().adjustments;
    const canApply = (current: Adjustments) =>
      matchesWhiteBalanceSource(whiteBalanceSource) &&
      current.processVersion === original.processVersion &&
      current.temperature === original.temperature &&
      current.tint === original.tint &&
      current.whiteBalanceMode === original.whiteBalanceMode;

    setWhiteBalanceRequestSource(whiteBalanceSource);
    try {
      const values = await calculateWhiteBalance(whiteBalanceSource, selectedImage.path);
      if (canApply(useEditorStore.getState().adjustments)) {
        setAdjustments((previous) => ({ ...previous, ...values, whiteBalanceMode: 'auto' }));
      }
    } catch (error) {
      if (canApply(useEditorStore.getState().adjustments)) {
        message.error(t('adjustments.color.autoWhiteBalanceFailed', { error: String(error) }));
      }
    } finally {
      setWhiteBalanceRequestSource((current) => (current === whiteBalanceSource ? null : current));
    }
  };

  const handleHslChange = (colorName: string, key: 'hue' | 'saturation' | 'luminance', value: string) => {
    setAdjustments((prev: Partial<Adjustments>) => ({
      ...prev,
      hsl: {
        ...(prev.hsl || {}),
        [colorName]: {
          ...(prev.hsl?.[colorName] || INITIAL_ADJUSTMENTS.hsl[colorName]),
          [key]: parseFloat(value),
        },
      },
    }));
  };

  const mixerTabs = useMemo(
    () => [
      { id: 'hue' as const, label: t('adjustments.color.hue') },
      { id: 'saturation' as const, label: t('adjustments.color.saturation') },
      { id: 'luminance' as const, label: t('adjustments.color.luminance') },
      { id: 'all' as const, label: t('adjustments.color.all') },
    ],
    [t],
  );
  const tatMode = useEditorStore((state) => state.tatMode);
  const setEditorState = useEditorStore((state) => state.setEditor);
  const activeTatTarget: 'hsl-hue' | 'hsl-saturation' | 'hsl-luminance' =
    mixerChannel === 'hue' ? 'hsl-hue' : mixerChannel === 'luminance' ? 'hsl-luminance' : 'hsl-saturation';
  const isTatActive = tatMode !== 'off';
  const visibleMixerChannels =
    mixerChannel === 'all' ? (['hue', 'saturation', 'luminance'] as const) : ([mixerChannel] as const);
  const showWhiteBalance = variant === 'all' || variant === 'whiteBalance';
  const showPresence = variant === 'all' || variant === 'presence' || variant === 'presenceBare';
  const showMixer = variant === 'all' || variant === 'mixer';
  const showGrading = variant === 'all' || variant === 'grading';
  const showCalibration = variant === 'all' || variant === 'calibration';

  return (
    <div className="space-y-4">
      {showWhiteBalance && (
        <div className="camera-raw-white-balance">
          <div className="camera-raw-field camera-raw-white-balance-field">
            <label className="camera-raw-field-label" htmlFor={whiteBalanceModeId}>
              {t('adjustments.color.whiteBalance')}
            </label>
            <div className="camera-raw-white-balance-control">
              <Dropdown<WhiteBalanceMode>
                ariaLabel={t('adjustments.color.whiteBalance')}
                className="min-w-0 flex-1"
                disabled={!canEditWhiteBalance || isCalculatingWhiteBalance}
                id={whiteBalanceModeId}
                key={whiteBalanceSource ?? 'unloaded'}
                onChange={(mode) => void handleWhiteBalanceModeChange(mode)}
                onOptionHover={handleWhiteBalanceHover}
                options={whiteBalanceOptions}
                placeholder="—"
                triggerClassName="camera-raw-select"
                value={whiteBalanceValuePending ? null : isCalculatingWhiteBalance ? 'auto' : whiteBalanceMode}
              />
              {!isForMask && toggleWbPicker && (
                <button
                  aria-label={t('adjustments.color.wbPickerTooltip')}
                  aria-pressed={isWbPickerActive}
                  disabled={!canEditWhiteBalance}
                  onClick={toggleWbPicker}
                  className={`camera-raw-wb-picker ${isWbPickerActive ? 'is-active' : ''}`}
                  data-tooltip={t('adjustments.color.wbPickerTooltip')}
                  type="button"
                >
                  <Pipette aria-hidden="true" size={16} />
                </button>
              )}
            </div>
          </div>
          {isCalculatingWhiteBalance && (
            <div
              aria-live="polite"
              className="camera-raw-white-balance-status semantic-status"
              data-tone="processing"
              role="status"
            >
              <Loader2 aria-hidden="true" className="animate-spin" size={11} />
              <span>{t('adjustments.color.calculatingWhiteBalance')}</span>
            </div>
          )}
          <Slider
            disabled={!canEditWhiteBalance || isCalculatingWhiteBalance}
            displayDecimals={0}
            displayStep={50}
            fromDisplayValue={kelvinToTemperature}
            label={t('adjustments.color.temperature')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(ColorAdjustment.Temperature, e.target.value)}
            showPositiveSign={false}
            step={1}
            suffix="K"
            toDisplayValue={temperatureToKelvin}
            value={adjustments.temperature || 0}
            valuePending={whiteBalanceValuePending}
            trackClassName="temperature-gradient-track"
            onDragStateChange={onDragStateChange}
          />
          <Slider
            disabled={!canEditWhiteBalance || isCalculatingWhiteBalance}
            displayDecimals={0}
            displayStep={1}
            fromDisplayValue={cameraRawTintToRelative}
            label={t('adjustments.color.tint')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(ColorAdjustment.Tint, e.target.value)}
            step={1}
            toDisplayValue={relativeTintToCameraRaw}
            value={adjustments.tint || 0}
            valuePending={whiteBalanceValuePending}
            trackClassName="tint-gradient-track"
            onDragStateChange={onDragStateChange}
          />
        </div>
      )}

      {showPresence && (
        <div className={variant === 'presenceBare' ? '' : 'p-2 bg-bg-tertiary rounded-md'}>
          {variant !== 'presenceBare' && (
            <Text variant={TextVariants.heading} className="mb-2">
              {t('adjustments.color.presence')}
            </Text>
          )}
          {!isForMask && (
            <div className="mb-2">
              <Switch
                checked={Boolean(adjustments.blackAndWhite)}
                label={t('adjustments.color.blackAndWhite')}
                onChange={(checked) =>
                  setAdjustments((prev: Partial<Adjustments>) => ({ ...prev, blackAndWhite: checked }))
                }
              />
            </div>
          )}
          <Slider
            label={t('adjustments.color.vibrance')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(ColorAdjustment.Vibrance, e.target.value)}
            step={1}
            value={adjustments.vibrance || 0}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.color.saturation')}
            max={100}
            min={-100}
            onChange={(e: any) => handleAdjustmentChange(ColorAdjustment.Saturation, e.target.value)}
            step={1}
            value={adjustments.saturation || 0}
            onDragStateChange={onDragStateChange}
          />
        </div>
      )}

      {showMixer && (
        <div className="camera-raw-section-body">
          <AdjustmentSubsection title={isForMask ? t('adjustments.color.localHue') : t('adjustments.color.hue')}>
            <Slider
              label={t('adjustments.color.hue')}
              max={180}
              min={-180}
              onChange={(e: any) => handleAdjustmentChange(ColorAdjustment.Hue, e.target.value)}
              step={1}
              value={adjustments.hue || 0}
              trackClassName="hue-range-track"
              onDragStateChange={onDragStateChange}
            />
          </AdjustmentSubsection>

          <AdjustmentSubsection>
            <div className="flex items-center justify-between gap-2">
              <div className="min-w-0 flex-1">
                <AdjustmentTabs
                  ariaLabel={t('adjustments.color.colorMixer')}
                  onChange={setMixerChannel}
                  tabs={mixerTabs}
                  value={mixerChannel}
                />
              </div>
              {!isForMask && (
                <button
                  aria-label={t('adjustments.color.tatToggle')}
                  aria-pressed={isTatActive}
                  className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded transition-colors ${
                    isTatActive
                      ? 'bg-accent text-button-text'
                      : 'bg-bg-secondary text-text-secondary hover:text-text-primary'
                  }`}
                  onClick={() => setEditorState({ tatMode: isTatActive ? 'off' : activeTatTarget })}
                  title={t('adjustments.color.tatToggle')}
                  type="button"
                >
                  <Crosshair aria-hidden="true" size={14} strokeWidth={1.8} />
                </button>
              )}
            </div>

            <div className="camera-raw-mixer-channels">
              {visibleMixerChannels.map((channel) => (
                <div className="camera-raw-mixer-channel" key={channel}>
                  {mixerChannel === 'all' && (
                    <div className="camera-raw-mixer-channel-title">
                      {mixerTabs.find((tab) => tab.id === channel)?.label}
                    </div>
                  )}
                  {HSL_COLORS.map(({ baseHue, name, label }) => {
                    const colorValues = adjustments.hsl?.[name] || INITIAL_ADJUSTMENTS.hsl[name];
                    const effectiveHue = (((baseHue + colorValues.hue) % 360) + 360) % 360;
                    const effectiveSaturation = (colorValues.saturation + 100) / 2;
                    const trackPrefix = channel === 'luminance' ? 'lum' : channel === 'saturation' ? 'sat' : 'hue';
                    const customProperties = {
                      [`--hsl-mixer-hue-${name}`]: effectiveHue,
                      [`--hsl-mixer-sat-${name}`]: `${effectiveSaturation}%`,
                    } as CSSProperties;

                    return (
                      <div key={`${channel}-${name}`} style={customProperties}>
                        <Slider
                          label={label}
                          max={100}
                          min={-100}
                          onChange={(event) => handleHslChange(name, channel, String(event.target.value))}
                          step={1}
                          value={colorValues[channel]}
                          trackClassName={`${trackPrefix}-slider-${name}`}
                          onDragStateChange={onDragStateChange}
                        />
                      </div>
                    );
                  })}
                </div>
              ))}
            </div>
          </AdjustmentSubsection>

          {!isForMask && (
            <PointColorPanel
              adjustments={adjustments}
              setAdjustments={setAdjustments}
              onDragStateChange={onDragStateChange}
            />
          )}
        </div>
      )}

      {showGrading && (
        <div className={variant === 'grading' ? '' : 'p-2 bg-bg-tertiary rounded-md'}>
          {variant === 'all' && (
            <Text variant={TextVariants.heading} className="mb-3">
              {t('adjustments.color.colorGrading')}
            </Text>
          )}
          <ColorGradingPanel
            adjustments={adjustments}
            setAdjustments={setAdjustments}
            appSettings={appSettings}
            onDragStateChange={onDragStateChange}
          />
        </div>
      )}

      {!isForMask && showCalibration && adjustmentVisibility.colorCalibration !== false && (
        <>
          <label className="camera-raw-field mb-2">
            <span className="camera-raw-field-label">{t('adjustments.color.processVersion')}</span>
            <select
              aria-label={t('adjustments.color.processVersion')}
              className="camera-raw-select ui-native-select"
              onChange={(event) => {
                const next = Number(event.target.value) as NonNullable<Adjustments['processVersion']>;
                setAdjustments((prev: Partial<Adjustments>) => ({
                  ...convertProcessUnits(prev, prev.processVersion ?? 2, next),
                  processVersion: next,
                }));
              }}
              value={adjustments.processVersion ?? 2}
            >
              <option value={27}>{t('adjustments.color.processVersionV27')}</option>
              <option value={26}>{t('adjustments.color.processVersionV26')}</option>
              <option value={25}>{t('adjustments.color.processVersionV25')}</option>
              <option value={24}>{t('adjustments.color.processVersionV24')}</option>
              <option value={23}>{t('adjustments.color.processVersionV23')}</option>
              <option value={22}>{t('adjustments.color.processVersionV22')}</option>
              <option value={21}>{t('adjustments.color.processVersionV21')}</option>
              <option value={20}>{t('adjustments.color.processVersionV20')}</option>
              <option value={19}>{t('adjustments.color.processVersionV19')}</option>
              <option value={18}>{t('adjustments.color.processVersionV18')}</option>
              <option value={17}>{t('adjustments.color.processVersionV17')}</option>
              <option value={16}>{t('adjustments.color.processVersionV16')}</option>
              <option value={15}>{t('adjustments.color.processVersionV15')}</option>
              <option value={14}>{t('adjustments.color.processVersionV14')}</option>
              <option value={13}>{t('adjustments.color.processVersionV13')}</option>
              <option value={12}>{t('adjustments.color.processVersionV12')}</option>
              <option value={11}>{t('adjustments.color.processVersionV11')}</option>
              <option value={10}>{t('adjustments.color.processVersionV10')}</option>
              <option value={9}>{t('adjustments.color.processVersionV9')}</option>
              <option value={8}>{t('adjustments.color.processVersionV8')}</option>
              <option value={7}>{t('adjustments.color.processVersionV7')}</option>
              <option value={6}>{t('adjustments.color.processVersionV6')}</option>
              <option value={5}>{t('adjustments.color.processVersionV5')}</option>
              <option value={4}>{t('adjustments.color.processVersionV4')}</option>
              <option value={3}>{t('adjustments.color.processVersionV3')}</option>
              <option value={2}>{t('adjustments.color.processVersionV2')}</option>
              <option value={1}>{t('adjustments.color.processVersionV1')}</option>
            </select>
          </label>
          <ColorCalibrationPanel
            adjustments={adjustments}
            setAdjustments={setAdjustments}
            appSettings={appSettings}
            onDragStateChange={onDragStateChange}
            variant={variant}
          />
        </>
      )}
    </div>
  );
}
