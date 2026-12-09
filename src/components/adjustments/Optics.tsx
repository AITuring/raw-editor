import { useEffect, useMemo, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Aperture, Check, ChevronRight, Loader2, RefreshCw, TriangleAlert } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import {
  DetailsAdjustment,
  Effect,
  LensAdjustment,
  TransformAdjustment,
  type Adjustments,
} from '../../utils/adjustments';
import type { AppSettings } from '../ui/AppProperties';
import { useEditorStore } from '../../store/useEditorStore';
import LensCorrectionModal from '../modals/LensCorrectionModal';
import Dropdown from '../ui/Dropdown';
import Slider from '../ui/Slider';
import Switch from '../ui/Switch';
import { AdjustmentSubsection, AdjustmentTabs } from '../ui/AdjustmentSubsection';
import type { LensProfileStatus } from '../../hooks/useAutoLensProfile';
import { detectLensProfileFromExif, parseExifNumber, type LensDistortionParams } from '../../utils/lensProfiles';

interface OpticsPanelProps {
  adjustments: Adjustments;
  setAdjustments(update: Partial<Adjustments> | ((previous: Adjustments) => Adjustments)): void;
  appSettings: AppSettings | null;
  lensProfileStatus?: LensProfileStatus;
  onDragStateChange?: (isDragging: boolean) => void;
}

export default function OpticsPanel({
  adjustments,
  setAdjustments,
  lensProfileStatus = 'idle',
  onDragStateChange,
}: OpticsPanelProps) {
  const { t } = useTranslation();
  const selectedImage = useEditorStore((state) => state.selectedImage);
  const [isLensModalOpen, setIsLensModalOpen] = useState(false);
  const [activeTab, setActiveTab] = useState<'profile' | 'manual'>('profile');
  const [makers, setMakers] = useState<string[]>([]);
  const [lenses, setLenses] = useState<string[]>([]);
  const [isDetectingInline, setIsDetectingInline] = useState(false);

  useEffect(() => {
    if (activeTab !== 'profile' || makers.length > 0) return;
    invoke<string[]>('get_lensfun_makers')
      .then((list) => {
        if (Array.isArray(list)) setMakers(list);
      })
      .catch(console.error);
  }, [activeTab, makers.length]);

  useEffect(() => {
    if (activeTab !== 'profile' || !adjustments.lensMaker) {
      setLenses([]);
      return;
    }
    let cancelled = false;
    invoke<string[]>('get_lensfun_lenses_for_maker', { maker: adjustments.lensMaker })
      .then((list) => {
        if (!cancelled && Array.isArray(list)) setLenses(list);
      })
      .catch(console.error);
    return () => {
      cancelled = true;
    };
  }, [activeTab, adjustments.lensMaker]);

  const makerOptions = useMemo(() => makers.map((m) => ({ label: m, value: m })), [makers]);
  const lensOptions = useMemo(() => lenses.map((l) => ({ label: l, value: l })), [lenses]);

  const handleInlineMakerChange = (maker: string) => {
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      lensCorrectionMode: 'manual',
      lensMaker: maker,
      lensModel: null,
      lensDistortionParams: null,
    }));
  };

  const handleInlineLensChange = async (model: string) => {
    const maker = adjustments.lensMaker;
    if (!maker) return;
    const exif = selectedImage?.exif;
    const focalLength = parseExifNumber(exif?.FocalLength) ?? parseExifNumber(exif?.FocalLengthIn35mmFilm) ?? 50;
    const aperture = parseExifNumber(exif?.FNumber) ?? parseExifNumber(exif?.ApertureValue);
    const distance = parseExifNumber(exif?.SubjectDistance);
    try {
      const distParams = await invoke<LensDistortionParams | null>('get_lens_distortion_params', {
        maker,
        model,
        focalLength,
        aperture,
        distance,
      });
      setAdjustments((prev: Adjustments) => ({
        ...prev,
        lensCorrectionMode: 'manual',
        lensMaker: maker,
        lensModel: model,
        lensDistortionParams: distParams,
        lensDistortionEnabled: Boolean(distParams),
        lensVignetteEnabled: Boolean(distParams),
      }));
    } catch (err) {
      console.error('Failed to fetch inline lens distortion params:', err);
    }
  };

  const handleInlineAutoDetect = async () => {
    if (!selectedImage?.exif || isDetectingInline) return;
    setIsDetectingInline(true);
    try {
      const profile = await detectLensProfileFromExif(selectedImage.exif);
      if (profile) {
        setAdjustments((prev: Adjustments) => ({
          ...prev,
          lensCorrectionMode: 'auto',
          lensMaker: profile.maker,
          lensModel: profile.model,
          lensDistortionParams: profile.params,
          lensDistortionEnabled: Boolean(profile.params),
          lensVignetteEnabled: Boolean(profile.params),
        }));
      }
    } catch (err) {
      console.error('Inline auto-detect lens profile failed:', err);
    } finally {
      setIsDetectingInline(false);
    }
  };

  const tabs = useMemo(
    () => [
      { id: 'profile' as const, label: t('adjustments.optics.profile') },
      { id: 'manual' as const, label: t('modals.lensCorrection.modeManual') },
    ],
    [t],
  );

  const updateAdjustment = (key: string, value: boolean | number | string) => {
    setAdjustments((prev: Adjustments) => ({ ...prev, [key]: value }));
  };

  const handleTabChange = (tab: 'profile' | 'manual') => {
    setActiveTab(tab);
  };

  const handleManualAdjustment = (key: DetailsAdjustment | Effect | TransformAdjustment, value: string | number) => {
    updateAdjustment(key, Number(value));
  };

  const hasProfile = Boolean(adjustments.lensDistortionParams);
  const profileCorrectionsEnabled =
    hasProfile && Boolean(adjustments.lensDistortionEnabled && adjustments.lensVignetteEnabled);
  const profileDetectionTone =
    lensProfileStatus === 'success' && hasProfile
      ? 'success'
      : lensProfileStatus === 'not_found'
        ? 'warning'
        : 'processing';

  const handleProfileToggle = (enabled: boolean) => {
    if (enabled && !hasProfile) {
      setIsLensModalOpen(true);
      return;
    }
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      lensDistortionEnabled: enabled,
      lensVignetteEnabled: enabled,
    }));
  };

  const handleTcaToggle = (enabled: boolean) => {
    if (enabled && !hasProfile) {
      setIsLensModalOpen(true);
      return;
    }
    updateAdjustment(LensAdjustment.LensTcaEnabled, enabled);
  };

  return (
    <div className="camera-raw-section-body camera-raw-optics">
      <div className="camera-raw-optics-tabs">
        <AdjustmentTabs
          ariaLabel={t('editor.adjustments.sections.optics')}
          onChange={handleTabChange}
          tabs={tabs}
          value={activeTab}
        />
      </div>

      {activeTab === 'profile' ? (
        <div className="camera-raw-optics-pane" data-tab="profile">
          <AdjustmentSubsection className="camera-raw-optics-toggles">
            <Switch
              checked={hasProfile && Boolean(adjustments.lensTcaEnabled)}
              label={t('adjustments.optics.removeChromaticAberration')}
              onChange={handleTcaToggle}
            />
            <Switch
              checked={profileCorrectionsEnabled}
              label={t('adjustments.optics.useProfileCorrections')}
              onChange={handleProfileToggle}
            />
          </AdjustmentSubsection>

          <AdjustmentSubsection title={t('adjustments.optics.lensProfile')}>
            <div
              aria-live="polite"
              className="camera-raw-profile-detection semantic-status semantic-status--badge"
              data-state={lensProfileStatus}
              data-tone={profileDetectionTone}
              role="status"
            >
              {lensProfileStatus === 'detecting' ? (
                <>
                  <Loader2 aria-hidden="true" className="animate-spin" size={12} />
                  <span>{t('modals.lensCorrection.detectingExif')}</span>
                </>
              ) : lensProfileStatus === 'success' && hasProfile ? (
                <>
                  <Check aria-hidden="true" size={12} />
                  <span>{t('modals.lensCorrection.lensFound')}</span>
                </>
              ) : lensProfileStatus === 'not_found' ? (
                <>
                  <TriangleAlert aria-hidden="true" size={12} />
                  <span>{t('modals.lensCorrection.lensProfileNotFound')}</span>
                </>
              ) : (
                <>
                  <span aria-hidden="true" className="semantic-status__dot" />
                  <span>{t('modals.lensCorrection.waitingAutoDetect')}</span>
                </>
              )}
            </div>
            <div className="flex flex-col gap-2">
              <div className="flex flex-col gap-1">
                <span className="text-[11px] text-text-secondary">{t('modals.lensCorrection.selectManufacturer')}</span>
                <Dropdown
                  ariaLabel={t('modals.lensCorrection.selectManufacturer')}
                  onChange={handleInlineMakerChange}
                  options={makerOptions}
                  placeholder={adjustments.lensMaker || t('modals.lensCorrection.notFound')}
                  value={adjustments.lensMaker || null}
                />
              </div>
              <div className="flex flex-col gap-1">
                <span className="text-[11px] text-text-secondary">{t('modals.lensCorrection.selectLensModel')}</span>
                <Dropdown
                  ariaLabel={t('modals.lensCorrection.selectLensModel')}
                  disabled={!adjustments.lensMaker}
                  onChange={(model) => void handleInlineLensChange(model)}
                  options={lensOptions}
                  placeholder={adjustments.lensModel || t('modals.lensCorrection.notFound')}
                  value={adjustments.lensModel || null}
                />
              </div>
              <div className="flex items-center gap-1.5">
                <button
                  className="ui-button ui-button--secondary ui-button--xs flex-1 inline-flex items-center justify-center gap-1.5"
                  disabled={!selectedImage?.exif || isDetectingInline}
                  onClick={() => void handleInlineAutoDetect()}
                  type="button"
                >
                  <RefreshCw aria-hidden="true" className={isDetectingInline ? 'animate-spin' : undefined} size={12} />
                  <span>{t('adjustments.optics.autoDetect')}</span>
                </button>
                <button
                  className="ui-button ui-button--secondary ui-button--xs inline-flex items-center gap-1"
                  onClick={() => setIsLensModalOpen(true)}
                  type="button"
                >
                  <Aperture aria-hidden="true" size={12} strokeWidth={1.8} />
                  <span>{t('adjustments.optics.chooseProfile')}</span>
                  <ChevronRight aria-hidden="true" size={12} strokeWidth={1.8} />
                </button>
              </div>
            </div>
          </AdjustmentSubsection>

          {hasProfile && (
            <AdjustmentSubsection title={t('modals.lensCorrection.corrections')}>
              <Slider
                disabled={!adjustments.lensDistortionEnabled}
                label={t('modals.lensCorrection.distortion')}
                max={200}
                min={0}
                defaultValue={100}
                onChange={(event) =>
                  updateAdjustment(LensAdjustment.LensDistortionAmount, Number.parseFloat(String(event.target.value)))
                }
                step={1}
                value={adjustments.lensDistortionAmount}
                onDragStateChange={onDragStateChange}
              />
              <Slider
                disabled={!adjustments.lensVignetteEnabled}
                label={t('modals.lensCorrection.vignetting')}
                max={200}
                min={0}
                defaultValue={100}
                onChange={(event) =>
                  updateAdjustment(LensAdjustment.LensVignetteAmount, Number.parseFloat(String(event.target.value)))
                }
                step={1}
                value={adjustments.lensVignetteAmount}
                onDragStateChange={onDragStateChange}
              />
              <Slider
                disabled={!adjustments.lensTcaEnabled}
                label={t('modals.lensCorrection.chromaticAberration')}
                max={200}
                min={0}
                defaultValue={100}
                onChange={(event) =>
                  updateAdjustment(LensAdjustment.LensTcaAmount, Number.parseFloat(String(event.target.value)))
                }
                step={1}
                value={adjustments.lensTcaAmount}
                onDragStateChange={onDragStateChange}
              />
            </AdjustmentSubsection>
          )}
        </div>
      ) : (
        <div className="camera-raw-optics-pane" data-tab="manual">
          <AdjustmentSubsection title={t('modals.lensCorrection.distortion')}>
            <Slider
              label={t('modals.lensCorrection.amount')}
              max={100}
              min={-100}
              defaultValue={0}
              onChange={(event) => handleManualAdjustment(TransformAdjustment.TransformDistortion, event.target.value)}
              step={1}
              value={adjustments.transformDistortion}
              onDragStateChange={onDragStateChange}
            />
          </AdjustmentSubsection>

          <AdjustmentSubsection title={t('adjustments.optics.defringe')}>
            <Slider
              label={t('adjustments.details.redCyan')}
              max={100}
              min={-100}
              defaultValue={0}
              onChange={(event) =>
                handleManualAdjustment(DetailsAdjustment.ChromaticAberrationRedCyan, event.target.value)
              }
              step={1}
              value={adjustments.chromaticAberrationRedCyan}
              onDragStateChange={onDragStateChange}
            />
            <Slider
              label={t('adjustments.details.blueYellow')}
              max={100}
              min={-100}
              defaultValue={0}
              onChange={(event) =>
                handleManualAdjustment(DetailsAdjustment.ChromaticAberrationBlueYellow, event.target.value)
              }
              step={1}
              value={adjustments.chromaticAberrationBlueYellow}
              onDragStateChange={onDragStateChange}
            />
            <Slider
              label={t('adjustments.optics.defringePurple')}
              max={100}
              min={0}
              defaultValue={0}
              fillOrigin="min"
              onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringePurple, event.target.value)}
              step={1}
              value={adjustments.defringePurple}
              onDragStateChange={onDragStateChange}
            />
            {adjustments.defringePurple > 0 && (
              <>
                <Slider
                  label={t('adjustments.optics.purpleHueLo')}
                  max={60}
                  min={0}
                  defaultValue={30}
                  fillOrigin="min"
                  onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringePurpleHueLo, event.target.value)}
                  step={1}
                  value={adjustments.defringePurpleHueLo ?? 30}
                  onDragStateChange={onDragStateChange}
                />
                <Slider
                  label={t('adjustments.optics.purpleHueHi')}
                  max={100}
                  min={40}
                  defaultValue={70}
                  fillOrigin="min"
                  onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringePurpleHueHi, event.target.value)}
                  step={1}
                  value={adjustments.defringePurpleHueHi ?? 70}
                  onDragStateChange={onDragStateChange}
                />
              </>
            )}
            <Slider
              label={t('adjustments.optics.defringeGreen')}
              max={100}
              min={0}
              defaultValue={0}
              fillOrigin="min"
              onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringeGreen, event.target.value)}
              step={1}
              value={adjustments.defringeGreen}
              onDragStateChange={onDragStateChange}
            />
            {adjustments.defringeGreen > 0 && (
              <>
                <Slider
                  label={t('adjustments.optics.greenHueLo')}
                  max={60}
                  min={0}
                  defaultValue={40}
                  fillOrigin="min"
                  onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringeGreenHueLo, event.target.value)}
                  step={1}
                  value={adjustments.defringeGreenHueLo ?? 40}
                  onDragStateChange={onDragStateChange}
                />
                <Slider
                  label={t('adjustments.optics.greenHueHi')}
                  max={100}
                  min={40}
                  defaultValue={60}
                  fillOrigin="min"
                  onChange={(event) => handleManualAdjustment(DetailsAdjustment.DefringeGreenHueHi, event.target.value)}
                  step={1}
                  value={adjustments.defringeGreenHueHi ?? 60}
                  onDragStateChange={onDragStateChange}
                />
              </>
            )}
          </AdjustmentSubsection>

          <AdjustmentSubsection title={t('adjustments.optics.lensVignetting')}>
            <Slider
              label={t('adjustments.effects.amount')}
              max={100}
              min={-100}
              defaultValue={0}
              onChange={(event) => handleManualAdjustment(Effect.VignetteAmount, event.target.value)}
              step={1}
              value={adjustments.vignetteAmount}
              onDragStateChange={onDragStateChange}
            />
            <Slider
              label={t('adjustments.effects.midpoint')}
              max={100}
              min={0}
              defaultValue={50}
              fillOrigin="min"
              onChange={(event) => handleManualAdjustment(Effect.VignetteMidpoint, event.target.value)}
              step={1}
              value={adjustments.vignetteMidpoint}
              onDragStateChange={onDragStateChange}
            />
          </AdjustmentSubsection>
        </div>
      )}

      <LensCorrectionModal
        isOpen={isLensModalOpen}
        onClose={() => setIsLensModalOpen(false)}
        onApply={(newParams) => {
          setAdjustments((prev: Adjustments) => ({ ...prev, ...newParams }));
        }}
        currentAdjustments={adjustments}
        selectedImage={selectedImage}
      />
    </div>
  );
}
