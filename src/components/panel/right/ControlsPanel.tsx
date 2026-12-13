import React, { useCallback, useId, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { RotateCcw, Copy, ClipboardPaste, Camera, X, ChevronDown, Ellipsis } from 'lucide-react';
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
import {
  Adjustments,
  ADJUSTMENT_GROUPS,
  INITIAL_ADJUSTMENTS,
  CAMERA_RAW_ADJUSTMENT_SECTIONS,
} from '../../../utils/adjustments';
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
  { name: 'curves', titleKey: 'editor.adjustments.sections.curves' },
  { name: 'colorMixer', titleKey: 'editor.adjustments.sections.colorMixer' },
  { name: 'colorGrading', titleKey: 'editor.adjustments.sections.colorGrading' },
  { name: 'details', titleKey: 'editor.adjustments.sections.details' },
  { name: 'optics', titleKey: 'editor.adjustments.sections.optics' },
  { name: 'geometry', titleKey: 'editor.adjustments.sections.geometry' },
  { name: 'effects', titleKey: 'editor.adjustments.sections.effects' },
  { name: 'lensBlur', titleKey: 'adjustments.effects.lensBlur' },
  { name: 'calibration', titleKey: 'editor.adjustments.sections.calibration' },
] as const;

type CameraRawSectionName = (typeof CAMERA_RAW_SECTIONS)[number]['name'];

const PHOTO_SPECIFIC_EDITS = [
  ...ADJUSTMENT_GROUPS.geometry.flatMap((group) => group.keys),
  'aiPatches',
  'dcpProfilePath',
  'dcpStyle',
  'lensDistortionParams',
  'masks',
  'rating',
];

const EMPTY_SNAPSHOTS: ReturnType<typeof useEditorStore.getState>['snapshots'] = [];

export default function Controls() {
  const { t } = useTranslation();
  const { showContextMenu } = useContextMenu();
  const { setAdjustments, handleAutoAdjustments, handleLutSelect, setLutPreviewOverride } = useEditorActions();
  const { handleGenerateAiForegroundMask, handleGenerateAiSkyMask, handleGenerateAiDepthMask, handleGenerateAiMask } =
    useAiMasking();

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
    snapshotReady,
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
      snapshots: state.snapshotPath === state.selectedImage?.path ? state.snapshots : EMPTY_SNAPSHOTS,
      snapshotReady: state.snapshotPath === state.selectedImage?.path && !state.snapshotSaving,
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
        if (current.imageLoadRevision !== imageLoadRevision || current.selectedImage?.path !== selectedImage.path)
          return;
        if (sm.type === Mask.AiForeground) {
          await handleGenerateAiForegroundMask(sm.id);
        } else if (sm.type === Mask.AiSky) {
          await handleGenerateAiSkyMask(sm.id);
        } else if (sm.type === Mask.AiDepth) {
          await handleGenerateAiDepthMask(sm.id, sm.parameters);
        } else if (sm.type === Mask.AiSubject) {
          const { startX, startY, endX, endY, rotation, orientationSteps, flipHorizontal, flipVertical } =
            sm.parameters;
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

  const maxProfileAmount = adjustments.cameraProfile === 'monochrome' ? 100 : 200;
  const hasProfileAmount = (adjustments.cameraProfile ?? 'standard') !== 'standard';
  const hasProfileOptions = hasProfileAmount || selectedImage?.isRaw || !appSettings?.tonemapperOverrideEnabled;
  const profileOptionsLabel = t('editor.adjustments.profileOptions');
  const profileOptionsId = useId();
  const [areProfileOptionsOpen, setAreProfileOptionsOpen] = useState(false);
  const customProfileName = selectedImage?.isRaw ? adjustments.dcpProfilePath?.split(/[\\/]/).pop() : undefined;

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
            disabled={!selectedImage?.isReady || selectedImage.isNativeReady === false}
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
            disabled={!selectedImage?.isReady}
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
            variant="secondary"
          >
            {t('adjustments.hdr.button')}
          </Button>
          <Button
            aria-label={t('editor.adjustments.tooltips.resetAdjustments')}
            className="develop-adjustment-action develop-adjustment-action--reset"
            disabled={!selectedImage?.isReady}
            onClick={handleResetAdjustments}
            size="sm"
            data-tooltip={t('editor.adjustments.tooltips.resetAdjustments')}
            type="button"
            variant="secondary"
          >
            <RotateCcw aria-hidden="true" size={15} />
          </Button>
        </div>
      </div>

      <div className="develop-adjustment-stack custom-scrollbar">
        {selectedImage ? (
          <>
            <div className="develop-profile-options">
              <div className="develop-profile-options-row">
                <label className="develop-profile-strip">
                  <span>{t('adjustments.basic.cameraProfile')}</span>
                  <select
                    aria-label={t('adjustments.basic.cameraProfile')}
                    disabled={!selectedImage.isReady}
                    className="camera-raw-select ui-native-select"
                    onChange={(event) =>
                      setAdjustments((previous: Adjustments) => ({
                        ...previous,
                        cameraProfile: event.target.value as Adjustments['cameraProfile'],
                        cameraProfileAmount:
                          event.target.value === 'monochrome'
                            ? Math.min(previous.cameraProfileAmount ?? 100, 100)
                            : previous.cameraProfileAmount,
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
                {hasProfileOptions && (
                  <button
                    aria-controls={profileOptionsId}
                    aria-expanded={areProfileOptionsOpen}
                    aria-label={profileOptionsLabel}
                    className="develop-profile-options-toggle"
                    data-tooltip={
                      customProfileName ? `${profileOptionsLabel} · ${customProfileName}` : profileOptionsLabel
                    }
                    onClick={() => setAreProfileOptionsOpen((open) => !open)}
                    type="button"
                  >
                    <Ellipsis aria-hidden="true" size={16} />
                    <span>{profileOptionsLabel}</span>
                  </button>
                )}
              </div>
              {hasProfileOptions && (
                <div className="develop-profile-options-more" hidden={!areProfileOptionsOpen} id={profileOptionsId}>
                  {hasProfileAmount && (
                    <Slider
                      defaultValue={100}
                      fillOrigin="min"
                      label={t('adjustments.basic.profileAmount')}
                      max={maxProfileAmount}
                      min={0}
                      onChange={(event: any) =>
                        setAdjustments((previous: Adjustments) => ({
                          ...previous,
                          cameraProfileAmount: parseInt(event.target.value, 10),
                        }))
                      }
                      onDragStateChange={onDragStateChange}
                      step={1}
                      value={Math.min(adjustments.cameraProfileAmount ?? 100, maxProfileAmount)}
                    />
                  )}
                  {selectedImage.isRaw && (
                    <label className="develop-profile-strip">
                      <span>{t('adjustments.basic.rawSourceProfile')}</span>
                      <select
                        className="camera-raw-select ui-native-select"
                        disabled={!selectedImage.isReady}
                        onChange={(event) => void handleSourceProfileChange(event.target.value)}
                        value={
                          adjustments.dcpProfilePath === ''
                            ? 'builtin'
                            : adjustments.dcpProfilePath
                              ? 'custom'
                              : 'default'
                        }
                      >
                        <option value="default">{t('adjustments.basic.rawSourceProfileDefault')}</option>
                        <option value="builtin">{t('adjustments.basic.rawSourceProfileBuiltIn')}</option>
                        {customProfileName && <option value="custom">{customProfileName}</option>}
                        <option value="pick">{t('settings.processing.preprocessing.chooseDcpProfile')}</option>
                      </select>
                    </label>
                  )}
                  {selectedImage.isRaw &&
                    (adjustments.processVersion ?? 2) >= 15 &&
                    (adjustments.dcpProfilePath ?? appSettings?.dcpProfilePath) && (
                      <label className="develop-profile-strip">
                        <span>{t('adjustments.basic.dcpRendering')}</span>
                        <select
                          className="camera-raw-select ui-native-select"
                          disabled={!selectedImage.isReady}
                          onChange={(event) =>
                            setAdjustments({ dcpStyle: event.target.value as Adjustments['dcpStyle'] })
                          }
                          value={adjustments.dcpStyle ?? 'calibration'}
                        >
                          <option value="calibration">{t('adjustments.basic.dcpCalibration')}</option>
                          <option value="look">{t('adjustments.basic.dcpLook')}</option>
                          <option value="full">{t('adjustments.basic.dcpStyle')}</option>
                        </select>
                      </label>
                    )}
                  {!appSettings?.tonemapperOverrideEnabled && (
                    <label className="develop-profile-strip">
                      <span>{t('adjustments.basic.toneMapper')}</span>
                      <select
                        aria-label={t('adjustments.basic.toneMapper')}
                        className="camera-raw-select ui-native-select"
                        disabled={!selectedImage.isReady}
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
                </div>
              )}
            </div>
            {adjustments.hdrMode && (
              <div className="develop-hdr-controls">
                <div className="grid grid-cols-2 gap-1.5">
                  <button
                    aria-pressed={!!adjustments.hdrSdrPreview}
                    className={`rounded px-2 py-1 text-[11px] font-medium transition-colors ${
                      adjustments.hdrSdrPreview
                        ? 'bg-accent text-button-text'
                        : 'bg-bg-tertiary text-text-secondary hover:text-text-primary'
                    }`}
                    disabled={!selectedImage.isReady}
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
                    disabled={!selectedImage.isReady}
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

            {CAMERA_RAW_SECTIONS.map(({ name: sectionName, titleKey }) => {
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
            })}
            <details className="develop-workflow-section">
              <summary>
                <ChevronDown aria-hidden="true" size={14} />
                <span>{t('editor.adjustments.snapshots.title')}</span>
                {snapshots.length > 0 && <span className="develop-snapshot-count">{snapshots.length}</span>}
              </summary>
              <div className="develop-workflow-body">
                <div className="flex flex-wrap items-center gap-1.5">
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
                          ...Object.fromEntries(PHOTO_SPECIFIC_EDITS.map((key) => [key, prev[key]])),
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
                    disabled={!selectedImage.isReady || !snapshotReady}
                    onClick={() => addSnapshot()}
                    type="button"
                  >
                    <Camera aria-hidden="true" size={12} />
                    <span>{t('editor.adjustments.snapshots.save')}</span>
                  </button>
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
                          disabled={!snapshotReady}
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
            </details>

            {adjustments.masks?.some((mask) =>
              mask.subMasks.some((subMask) => String(subMask.type).startsWith('ai-')),
            ) && (
              <div className="develop-workflow-section develop-workflow-body" aria-busy={isGeneratingAiMask}>
                <Button
                  disabled={!selectedImage.isReady || isGeneratingAiMask}
                  onClick={() => void handleRefreshAllAiEdits()}
                  size="sm"
                  type="button"
                  variant="secondary"
                >
                  {t('editor.aiStatus.refreshAll')}
                </Button>
              </div>
            )}
          </>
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
