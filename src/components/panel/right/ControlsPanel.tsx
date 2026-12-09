import React, { useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { RotateCcw, Copy, ClipboardPaste, Camera, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import CameraRawBasic from '../../adjustments/CameraRawBasic';
import CurveGraph from '../../adjustments/Curves';
import ColorPanel from '../../adjustments/Color';
import DetailsPanel from '../../adjustments/Details';
import EffectsPanel from '../../adjustments/Effects';
import GeometryPanel from '../../adjustments/Geometry';
import OpticsPanel from '../../adjustments/Optics';
import CollapsibleSection from '../../ui/CollapsibleSection';
import Button from '../../ui/Button';
import Slider from '../../ui/Slider';
import { Adjustments, INITIAL_ADJUSTMENTS, CAMERA_RAW_ADJUSTMENT_SECTIONS } from '../../../utils/adjustments';
import { useContextMenu } from '../../../context/ContextMenuContext';
import { Invokes, OPTION_SEPARATOR } from '../../ui/AppProperties';
import { message } from '../../ui/messageApi';
import Text from '../../ui/Text';
import { TextVariants, TextColors, TextWeights } from '../../../types/typography';
import { useShallow } from 'zustand/react/shallow';
import { useEditorStore } from '../../../store/useEditorStore';
import { useSettingsStore } from '../../../store/useSettingsStore';
import { useUIStore } from '../../../store/useUIStore';
import { useEditorActions } from '../../../hooks/useEditorActions';
import { useAiMasking } from '../../../hooks/useAiMasking';
import { useAutoLensProfile } from '../../../hooks/useAutoLensProfile';
import { Mask } from './Masks';

const CAMERA_RAW_SECTIONS = [
  { name: 'basic', titleKey: 'adjustments.basic.light' },
  { name: 'color', titleKey: 'editor.adjustments.sections.color' },
  { name: 'effects', titleKey: 'editor.adjustments.sections.effects' },
  { name: 'curves', titleKey: 'editor.adjustments.sections.curves' },
  { name: 'colorMixer', titleKey: 'editor.adjustments.sections.colorMixer' },
  { name: 'colorGrading', titleKey: 'editor.adjustments.sections.colorGrading' },
  { name: 'details', titleKey: 'editor.adjustments.sections.details' },
  { name: 'optics', titleKey: 'editor.adjustments.sections.optics' },
  { name: 'lensBlur', titleKey: 'adjustments.effects.lensBlur' },
  { name: 'geometry', titleKey: 'editor.adjustments.sections.geometry' },
  { name: 'calibration', titleKey: 'editor.adjustments.sections.calibration' },
] as const;

type CameraRawSectionName = (typeof CAMERA_RAW_SECTIONS)[number]['name'];

export default function Controls() {
  const { t } = useTranslation();
  const { showContextMenu } = useContextMenu();
  const { setAdjustments, handleAutoAdjustments, handleLutSelect, setLutPreviewOverride } = useEditorActions();
  const {
    handleGenerateAiForegroundMask,
    handleGenerateAiSkyMask,
    handleGenerateAiDepthMask,
    handleGenerateAiMask,
  } = useAiMasking();

  const { appSettings, theme } = useSettingsStore(
    useShallow((state) => ({
      appSettings: state.appSettings,
      theme: state.theme,
    })),
  );

  const { collapsibleSectionsState, setUI } = useUIStore(
    useShallow((state) => ({
      collapsibleSectionsState: state.collapsibleSectionsState,
      setUI: state.setUI,
    })),
  );

  const {
    adjustments,
    copiedSectionAdjustments,
    histogram,
    selectedImage,
    isWbPickerActive,
    setEditor,
    snapshots,
    activeSnapshotId,
    addSnapshot,
    restoreSnapshot,
    deleteSnapshot,
    openedAdjustments,
    previousImageAdjustments,
    isGeneratingAiMask,
  } = useEditorStore(
    useShallow((state) => ({
      adjustments: state.adjustments,
      copiedSectionAdjustments: state.copiedSectionAdjustments,
      histogram: state.histogram,
      selectedImage: state.selectedImage,
      isWbPickerActive: state.isWbPickerActive,
      setEditor: state.setEditor,
      snapshots: state.snapshots,
      activeSnapshotId: state.activeSnapshotId,
      addSnapshot: state.addSnapshot,
      restoreSnapshot: state.restoreSnapshot,
      deleteSnapshot: state.deleteSnapshot,
      openedAdjustments: state.openedAdjustments,
      previousImageAdjustments: state.previousImageAdjustments,
      isGeneratingAiMask: state.isGeneratingAiMask,
    })),
  );

  const handleRefreshAllAiEdits = useCallback(async () => {
    const { selectedImage, imageLoadRevision } = useEditorStore.getState();
    if (!selectedImage?.isReady) return;
    const masks = adjustments.masks ?? [];
    for (const mask of masks) {
      for (const sm of mask.subMasks) {
        const current = useEditorStore.getState();
        if (current.imageLoadRevision !== imageLoadRevision || current.selectedImage?.path !== selectedImage.path) return;
        if (sm.type === Mask.AiForeground) {
          await handleGenerateAiForegroundMask(sm.id);
        } else if (sm.type === Mask.AiSky) {
          await handleGenerateAiSkyMask(sm.id);
        } else if (sm.type === Mask.AiDepth) {
          await handleGenerateAiDepthMask(sm.id, sm.parameters);
        } else if (sm.type === Mask.AiSubject) {
          const { startX, startY, endX, endY, rotation, orientationSteps, flipHorizontal, flipVertical } = sm.parameters;
          if (
            [startX, startY, endX, endY].every(Number.isFinite) &&
            (rotation ?? 0) === (current.adjustments.rotation ?? 0) &&
            (orientationSteps ?? 0) === (current.adjustments.orientationSteps ?? 0) &&
            Boolean(flipHorizontal) === Boolean(current.adjustments.flipHorizontal) &&
            Boolean(flipVertical) === Boolean(current.adjustments.flipVertical)
          ) {
            await handleGenerateAiMask(sm.id, { x: startX, y: startY }, { x: endX, y: endY });
          }
        }
      }
    }
  }, [
    adjustments.masks,
    handleGenerateAiForegroundMask,
    handleGenerateAiSkyMask,
    handleGenerateAiDepthMask,
    handleGenerateAiMask,
  ]);

  const setCopiedSectionAdjustments = useCallback(
    (val: any) => setEditor({ copiedSectionAdjustments: val }),
    [setEditor],
  );

  const toggleWbPicker = useCallback(
    () => setEditor((state) => ({ isWbPickerActive: !state.isWbPickerActive })),
    [setEditor],
  );

  const onDragStateChange = useCallback(
    (isDragging: boolean) => setEditor({ isSliderDragging: isDragging }),
    [setEditor],
  );
  const lensProfileStatus = useAutoLensProfile({ adjustments, selectedImage, setAdjustments });

  const setCollapsibleState = useCallback(
    (updater: any) =>
      setUI((state) => ({
        collapsibleSectionsState: typeof updater === 'function' ? updater(state.collapsibleSectionsState) : updater,
      })),
    [setUI],
  );

  const handleResetAdjustments = () => {
    setAdjustments((prev: Adjustments) => ({
      ...prev,
      ...Object.keys(CAMERA_RAW_ADJUSTMENT_SECTIONS)
        .flatMap((s) => CAMERA_RAW_ADJUSTMENT_SECTIONS[s])
        .reduce((acc: any, key: string) => {
          acc[key] = INITIAL_ADJUSTMENTS[key as keyof Adjustments];
          return acc;
        }, {}),
      sectionVisibility: { ...INITIAL_ADJUSTMENTS.sectionVisibility },
    }));
  };

  const handleToggleSection = (section: string) => {
    setCollapsibleState((prev: any) => {
      const isOpening = !prev[section];
      if (appSettings?.enableFocusMode && isOpening) {
        const newState = { ...prev };
        Object.keys(newState).forEach((key) => {
          newState[key] = false;
        });
        newState[section] = true;
        return newState;
      }
      return { ...prev, [section]: !prev[section] };
    });
  };

  const handleSectionContextMenu = (event: any, sectionName: CameraRawSectionName, titleKey: string) => {
    event.preventDefault();
    event.stopPropagation();

    const sectionKeys = CAMERA_RAW_ADJUSTMENT_SECTIONS[sectionName];
    if (!sectionKeys) {
      return;
    }

    const handleCopy = () => {
      const adjustmentsToCopy: any = {};
      for (const key of sectionKeys) {
        if (Object.prototype.hasOwnProperty.call(adjustments, key)) {
          adjustmentsToCopy[key] = JSON.parse(JSON.stringify(adjustments[key as keyof Adjustments]));
        }
      }
      setCopiedSectionAdjustments({ section: sectionName, values: adjustmentsToCopy });
    };

    const handlePaste = () => {
      if (!copiedSectionAdjustments || copiedSectionAdjustments.section !== sectionName) {
        return;
      }
      setAdjustments((prev: Adjustments) => ({
        ...prev,
        ...copiedSectionAdjustments.values,
        sectionVisibility: {
          ...(prev.sectionVisibility || INITIAL_ADJUSTMENTS.sectionVisibility),
          [sectionName]: true,
        },
      }));
    };

    const handleReset = () => {
      const resetValues: any = {};
      for (const key of sectionKeys) {
        resetValues[key] = JSON.parse(JSON.stringify(INITIAL_ADJUSTMENTS[key as keyof Adjustments]));
      }
      setAdjustments((prev: Adjustments) => ({
        ...prev,
        ...resetValues,
        sectionVisibility: {
          ...(prev.sectionVisibility || INITIAL_ADJUSTMENTS.sectionVisibility),
          [sectionName]: true,
        },
      }));
    };

    const isPasteAllowed = copiedSectionAdjustments && copiedSectionAdjustments.section === sectionName;
    const translatedSection = t(titleKey as never) as string;

    const pasteLabel = copiedSectionAdjustments
      ? t('editor.adjustments.actions.pasteLabel', { section: translatedSection })
      : t('editor.adjustments.actions.pasteSettings');

    const options: any = [
      {
        label: t('editor.adjustments.actions.copySectionSettings', { section: translatedSection }),
        icon: Copy,
        onClick: handleCopy,
      },
      { label: pasteLabel, icon: ClipboardPaste, onClick: handlePaste, disabled: !isPasteAllowed },
      { type: OPTION_SEPARATOR },
      {
        label: t('editor.adjustments.actions.resetSectionSettings', { section: translatedSection }),
        icon: RotateCcw,
        onClick: handleReset,
      },
    ];

    showContextMenu(event.clientX, event.clientY, options);
  };

  const renderSection = (sectionName: CameraRawSectionName) => {
    const commonProps = {
      adjustments,
      setAdjustments,
      appSettings,
      onDragStateChange,
    };

    switch (sectionName) {
      case 'basic':
        return (
          <CameraRawBasic
            {...commonProps}
            isWbPickerActive={isWbPickerActive}
            toggleWbPicker={toggleWbPicker}
            variant="light"
          />
        );
      case 'color':
        return (
          <CameraRawBasic
            {...commonProps}
            isWbPickerActive={isWbPickerActive}
            selectedImage={selectedImage}
            toggleWbPicker={toggleWbPicker}
            variant="color"
          />
        );
      case 'curves':
        return <CurveGraph {...commonProps} histogram={histogram} theme={theme} />;
      case 'details':
        return <DetailsPanel {...commonProps} variant="detail" />;
      case 'colorMixer':
        return <ColorPanel {...commonProps} variant="mixer" />;
      case 'colorGrading':
        return <ColorPanel {...commonProps} variant="grading" />;
      case 'optics':
        return <OpticsPanel {...commonProps} lensProfileStatus={lensProfileStatus} />;
      case 'geometry':
        return <GeometryPanel {...commonProps} />;
      case 'effects':
        return (
          <EffectsPanel
            {...commonProps}
            handleLutSelect={handleLutSelect}
            onLutHover={setLutPreviewOverride}
            variant="effects"
          />
        );
      case 'lensBlur':
        return (
          <EffectsPanel
            {...commonProps}
            handleLutSelect={handleLutSelect}
            onLutHover={setLutPreviewOverride}
            variant="lensBlur"
          />
        );
      case 'calibration':
        return <ColorPanel {...commonProps} variant="calibration" />;
    }
  };

  const handleSourceProfileChange = async (value: string) => {
    const path = selectedImage?.path;
    if (!path) return;
    let profilePath: string | null = value === 'builtin' ? '' : null;
    if (value === 'pick') {
      try {
        const selected = await open({ multiple: false, filters: [{ name: 'DCP', extensions: ['dcp'] }] });
        if (typeof selected !== 'string') return;
        await invoke(Invokes.InspectDcpProfile, { path: selected });
        profilePath = selected;
      } catch (error) {
        message.error(String(error));
        return;
      }
    }
    if (useEditorStore.getState().selectedImage?.path !== path) return;
    setAdjustments({ dcpProfilePath: profilePath });
  };

  return (
    <div className="ui-panel-root develop-controls-panel">
      <div className="ui-panel-header">
        <div className="min-w-0">
          <Text variant={TextVariants.heading}>{t('editor.adjustments.title')}</Text>
        </div>
        <div className="ui-panel-header-actions">
          <Button
            aria-label={t('editor.adjustments.tooltips.autoAdjust')}
            className="develop-adjustment-action develop-adjustment-action--auto"
            disabled={!selectedImage}
            onClick={handleAutoAdjustments}
            size="sm"
            data-tooltip={t('editor.adjustments.tooltips.autoAdjust')}
            type="button"
            variant="primary"
          >
            {t('settings.processing.backends.auto')}
          </Button>
          <Button
            aria-pressed={!!adjustments.hdrMode}
            className="develop-adjustment-action"
            disabled={!selectedImage}
            onClick={() =>
              setAdjustments((previous: Adjustments) => ({
                ...previous,
                hdrMode: !previous.hdrMode,
                hdrSdrPreview: !previous.hdrMode ? previous.hdrSdrPreview : false,
                hdrVisualizeRanges: !previous.hdrMode ? previous.hdrVisualizeRanges : false,
              }))
            }
            size="sm"
            data-tooltip={t('adjustments.hdr.toggleTooltip')}
            type="button"
            variant={adjustments.hdrMode ? 'primary' : 'secondary'}
          >
            {t('adjustments.hdr.button')}
          </Button>
          <Button
            aria-label={t('editor.adjustments.tooltips.resetAdjustments')}
            className="develop-adjustment-action develop-adjustment-action--reset"
            disabled={!selectedImage}
            onClick={handleResetAdjustments}
            size="sm"
            data-tooltip={t('editor.adjustments.tooltips.resetAdjustments')}
            type="button"
            variant="secondary"
          >
            {t('adjustments.basic.reset')}
          </Button>
        </div>
      </div>

      {selectedImage && adjustments.hdrMode && (
        <div className="mx-3 mb-2 rounded-md bg-bg-secondary/60 px-2.5 py-2 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-accent">{t('adjustments.hdr.activeTitle')}</span>
            <span className="text-[10px] font-mono text-text-secondary">
              {t('adjustments.hdr.headroomBadge')}
            </span>
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <button
              aria-pressed={!!adjustments.hdrSdrPreview}
              className={`rounded px-2 py-1 text-[11px] font-medium transition-colors ${
                adjustments.hdrSdrPreview
                  ? 'bg-accent text-button-text'
                  : 'bg-bg-tertiary text-text-secondary hover:text-text-primary'
              }`}
              onClick={() =>
                setAdjustments((previous: Adjustments) => ({
                  ...previous,
                  hdrSdrPreview: !previous.hdrSdrPreview,
                }))
              }
              type="button"
            >
              {t('adjustments.hdr.sdrPreview')}
            </button>
            <button
              aria-pressed={!!adjustments.hdrVisualizeRanges}
              className={`rounded px-2 py-1 text-[11px] font-medium transition-colors ${
                adjustments.hdrVisualizeRanges
                  ? 'bg-accent text-button-text'
                  : 'bg-bg-tertiary text-text-secondary hover:text-text-primary'
              }`}
              onClick={() =>
                setAdjustments((previous: Adjustments) => ({
                  ...previous,
                  hdrVisualizeRanges: !previous.hdrVisualizeRanges,
                }))
              }
              type="button"
            >
              {t('adjustments.hdr.visualizeRanges')}
            </button>
          </div>
          {adjustments.hdrSdrPreview && (
            <Slider
              defaultValue={0}
              label={t('adjustments.hdr.sdrRenditionGain')}
              max={2}
              min={-2}
              onChange={(event: any) =>
                setAdjustments((previous: Adjustments) => ({
                  ...previous,
                  hdrSdrRenditionGain: Number(event.target.value),
                }))
              }
              onDragStateChange={onDragStateChange}
              step={0.1}
              value={adjustments.hdrSdrRenditionGain ?? 0}
            />
          )}
        </div>
      )}

      {selectedImage && (
        <div className="px-3 pb-1.5 flex flex-col gap-1.5">
          {selectedImage.isRaw && (
            <label className="develop-profile-strip !mx-0 !mb-0">
              <span>{t('adjustments.basic.rawSourceProfile')}</span>
              <select
                className="camera-raw-select ui-native-select"
                disabled={!selectedImage.isReady}
                onChange={(event) => void handleSourceProfileChange(event.target.value)}
                value={adjustments.dcpProfilePath === '' ? 'builtin' : adjustments.dcpProfilePath ? 'custom' : 'default'}
              >
                <option value="default">{t('adjustments.basic.rawSourceProfileDefault')}</option>
                <option value="builtin">{t('adjustments.basic.rawSourceProfileBuiltIn')}</option>
                {adjustments.dcpProfilePath && (
                  <option value="custom">{adjustments.dcpProfilePath.split(/[\\/]/).pop()}</option>
                )}
                <option value="pick">{t('settings.processing.preprocessing.chooseDcpProfile')}</option>
              </select>
            </label>
          )}
          <label className="develop-profile-strip !mx-0 !mb-0">
            <span>{t('adjustments.basic.cameraProfile')}</span>
            <select
              aria-label={t('adjustments.basic.cameraProfile')}
              className="camera-raw-select ui-native-select"
              onChange={(event) =>
                setAdjustments((previous: Adjustments) => ({
                  ...previous,
                  cameraProfile: event.target.value as Adjustments['cameraProfile'],
                }))
              }
              value={adjustments.cameraProfile || 'standard'}
            >
              <option value="standard">{t('adjustments.basic.cameraProfiles.standard')}</option>
              <option value="neutral">{t('adjustments.basic.cameraProfiles.neutral')}</option>
              <option value="vivid">{t('adjustments.basic.cameraProfiles.vivid')}</option>
              <option value="landscape">{t('adjustments.basic.cameraProfiles.landscape')}</option>
              <option value="portrait">{t('adjustments.basic.cameraProfiles.portrait')}</option>
              <option value="monochrome">{t('adjustments.basic.cameraProfiles.monochrome')}</option>
            </select>
          </label>
          {(adjustments.cameraProfile || 'standard') !== 'standard' && (
            <Slider
              defaultValue={100}
              fillOrigin="min"
              label={t('adjustments.basic.profileAmount')}
              max={200}
              min={0}
              onChange={(event: any) =>
                setAdjustments((previous: Adjustments) => ({
                  ...previous,
                  cameraProfileAmount: parseInt(event.target.value, 10),
                }))
              }
              onDragStateChange={onDragStateChange}
              step={1}
              value={adjustments.cameraProfileAmount ?? 100}
            />
          )}
        </div>
      )}

      {!appSettings?.tonemapperOverrideEnabled && (
        <label className="develop-profile-strip">
          <span>{t('adjustments.basic.toneMapper')}</span>
          <select
            aria-label={t('adjustments.basic.toneMapper')}
            className="camera-raw-select ui-native-select"
            onChange={(event) =>
              setAdjustments((previous: Adjustments) => ({
                ...previous,
                toneMapper: event.target.value as 'basic' | 'agx',
              }))
            }
            value={adjustments.toneMapper || 'basic'}
          >
            <option value="basic">{t('adjustments.basic.mappers.basic')}</option>
            <option value="agx">{t('adjustments.basic.mappers.agx')}</option>
          </select>
        </label>
      )}

      {selectedImage &&
        (adjustments.masks?.some((m) =>
          m.subMasks.some((sm) => String(sm.type).startsWith('ai-')),
        ) ||
          (adjustments.aiPatches?.length ?? 0) > 0 ||
          !!adjustments.lensBlurEnabled) && (
          <div className="mx-3 mb-2 rounded-md bg-bg-secondary/60 px-2.5 py-2 space-y-1.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-medium text-text-secondary">
                {t('editor.aiStatus.title')}
              </span>
              <div className="flex items-center gap-1.5">
                {adjustments.masks?.some((m) =>
                  m.subMasks.some((sm) => String(sm.type).startsWith('ai-')),
                ) && (
                  <button
                    type="button"
                    disabled={isGeneratingAiMask}
                    onClick={() => void handleRefreshAllAiEdits()}
                    className="rounded bg-bg-tertiary px-1.5 py-0.5 text-[10px] font-medium text-text-primary hover:bg-bg-primary transition-colors disabled:opacity-50"
                  >
                    {t('editor.aiStatus.refreshAll')}
                  </button>
                )}
                <span className="rounded bg-accent/15 px-1.5 py-0.5 text-[10px] font-medium text-accent">
                  {t('editor.aiStatus.upToDate')}
                </span>
              </div>
            </div>
            <div className="flex flex-wrap gap-1 text-[10px] text-text-secondary">
              {adjustments.masks?.some((m) =>
                m.subMasks.some((sm) => String(sm.type).startsWith('ai-')),
              ) && (
                <span className="rounded bg-bg-tertiary px-1.5 py-0.5">
                  {t('editor.aiStatus.aiMasks')}
                </span>
              )}
              {(adjustments.aiPatches?.length ?? 0) > 0 && (
                <span className="rounded bg-bg-tertiary px-1.5 py-0.5">
                  {t('editor.aiStatus.aiCleanup')}
                </span>
              )}
              {adjustments.lensBlurEnabled && (
                <span className="rounded bg-bg-tertiary px-1.5 py-0.5">
                  {t('editor.aiStatus.lensBlurDepth')}
                </span>
              )}
            </div>
          </div>
        )}

      {selectedImage && (
        <div className="mx-3 mb-2 rounded-md border border-border-primary bg-bg-secondary/60 px-2.5 py-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-text-secondary">
              {t('editor.adjustments.snapshots.title')}
            </span>
            <div className="flex items-center gap-1">
              {openedAdjustments && (
                <button
                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-text-secondary hover:bg-bg-tertiary hover:text-text-primary"
                  onClick={() => setAdjustments(structuredClone(openedAdjustments))}
                  title={t('editor.adjustments.actions.revertToOpened')}
                  type="button"
                >
                  <span>{t('editor.adjustments.actions.revertToOpened')}</span>
                </button>
              )}
              {previousImageAdjustments && (
                <button
                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-text-secondary hover:bg-bg-tertiary hover:text-text-primary"
                  onClick={() =>
                    setAdjustments((prev: Adjustments) => ({
                      ...structuredClone(previousImageAdjustments),
                      crop: prev.crop,
                      masks: prev.masks,
                      aiPatches: prev.aiPatches,
                    }))
                  }
                  title={t('editor.adjustments.actions.applyPrevious')}
                  type="button"
                >
                  <span>{t('editor.adjustments.actions.applyPrevious')}</span>
                </button>
              )}
              <button
                className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs text-text-primary hover:bg-bg-tertiary"
                onClick={() => addSnapshot()}
                type="button"
              >
                <Camera aria-hidden="true" size={12} />
                <span>{t('editor.adjustments.snapshots.save')}</span>
              </button>
            </div>
          </div>
          {snapshots.length > 0 && (
            <div className="mt-1.5 flex flex-wrap gap-1">
              {snapshots.map((snap) => (
                <div
                  className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs ${
                    activeSnapshotId === snap.id
                      ? 'bg-accent text-button-text'
                      : 'bg-bg-tertiary text-text-primary hover:bg-bg-primary'
                  }`}
                  key={snap.id}
                >
                  <button onClick={() => restoreSnapshot(snap.id)} type="button">
                    {snap.name}
                  </button>
                  <button
                    aria-label={t('editor.adjustments.snapshots.delete')}
                    className="opacity-70 hover:opacity-100"
                    onClick={() => deleteSnapshot(snap.id)}
                    type="button"
                  >
                    <X aria-hidden="true" size={11} />
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      <div className="develop-adjustment-stack custom-scrollbar">
        {selectedImage ? (
          CAMERA_RAW_SECTIONS.map(({ name: sectionName, titleKey }) => {
            const title = t(titleKey as never) as string;

            return (
              <div className="shrink-0 group" key={sectionName}>
                <CollapsibleSection
                  canToggleVisibility={false}
                  isContentVisible={true}
                  isOpen={collapsibleSectionsState[sectionName as keyof typeof collapsibleSectionsState] ?? false}
                  onContextMenu={(e: any) => handleSectionContextMenu(e, sectionName, titleKey)}
                  onToggle={() => handleToggleSection(sectionName)}
                  title={title}
                >
                  {renderSection(sectionName)}
                </CollapsibleSection>
              </div>
            );
          })
        ) : (
          <div className="flex items-center justify-center h-full">
            <Text
              variant={TextVariants.heading}
              color={TextColors.secondary}
              weight={TextWeights.normal}
              className="text-center"
            >
              {t('editor.ai.noImageSelected')}
            </Text>
          </div>
        )}
      </div>
    </div>
  );
}
