import { ChartArea, ChevronUp, Pipette, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useShallow } from 'zustand/react/shallow';

import { BASIC_MODE } from '../../basic/runtime';
import { useEditorActions } from '../../hooks/useEditorActions';
import { useWaveformControls } from '../../hooks/useWaveformControls';
import { useEditorStore } from '../../store/useEditorStore';
import { useSettingsStore } from '../../store/useSettingsStore';
import { Adjustments, DisplayMode } from '../../utils/adjustments';
import { formatExposureTime } from '../../utils/exifFormatting';
import Waveform from './editor/Waveform';

export default function DevelopHistogram() {
  const { t } = useTranslation();
  const theme = useSettingsStore((state) => state.theme);
  const { setAdjustments } = useEditorActions();
  const { setActiveWaveformChannel } = useWaveformControls();
  const {
    activeWaveformChannel,
    adjustments,
    cursorColorSample,
    histogram,
    isColorSamplerActive,
    isWaveformVisible,
    pinnedColorSamplers,
    selectedImage,
    setEditor,
    waveform,
  } = useEditorStore(
    useShallow((state) => ({
      activeWaveformChannel: state.activeWaveformChannel,
      adjustments: state.adjustments,
      cursorColorSample: state.cursorColorSample,
      histogram: state.histogram,
      isColorSamplerActive: state.isColorSamplerActive,
      isWaveformVisible: state.isWaveformVisible,
      pinnedColorSamplers: state.pinnedColorSamplers,
      selectedImage: state.selectedImage,
      setEditor: state.setEditor,
      waveform: state.waveform,
    })),
  );

  const exif = selectedImage?.exif || {};
  const captureDetails = [
    exif.PhotographicSensitivity || exif.ISOSpeed ? `ISO ${exif.PhotographicSensitivity || exif.ISOSpeed}` : null,
    exif.LensSpecification || exif.LensModel || (exif.FocalLength ? `${exif.FocalLength} mm` : null),
    exif.FNumber || exif.ApertureValue || null,
    formatExposureTime(exif.ExposureTime) || null,
  ].filter(Boolean) as string[];

  const toggleLabel = t('editor.adjustments.tooltips.toggleAnalytics');

  if (!isWaveformVisible) {
    return (
      <button
        aria-label={toggleLabel}
        className="develop-histogram-collapsed"
        data-tooltip={toggleLabel}
        onClick={() => setEditor({ isWaveformVisible: true })}
        type="button"
      >
        <ChartArea aria-hidden="true" size={15} strokeWidth={1.7} />
      </button>
    );
  }

  return (
    <div className="develop-histogram">
      <div className="develop-histogram-graph">
        <Waveform
          displayMode={BASIC_MODE ? DisplayMode.Histogram : activeWaveformChannel || DisplayMode.Histogram}
          histogram={histogram}
          histogramOnly={BASIC_MODE}
          onToggleClipping={() => {
            setAdjustments((previous: Adjustments) => ({
              ...previous,
              showClipping: !previous.showClipping,
            }));
          }}
          setDisplayMode={setActiveWaveformChannel}
          showClipping={adjustments.showClipping || false}
          theme={theme}
          waveformData={waveform || null}
        />
      </div>
      {adjustments.hdrMode && (
        <div className="flex items-center justify-between px-2.5 py-0.5 text-[9px] font-mono bg-bg-secondary/70 text-text-secondary">
          <span>{t('adjustments.hdr.sdrRange')}</span>
          <span className="h-2.5 w-px bg-text-primary/50" aria-hidden="true" />
          <span className="text-cyan-400">{'+1'}</span>
          <span className="text-yellow-400">{'+2'}</span>
          <span className="text-orange-400">{'+3'}</span>
          <span className="text-fuchsia-400">{'+4 EV'}</span>
        </div>
      )}
      <div className="develop-capture-strip">
        {captureDetails.length > 0 ? (
          captureDetails.map((detail, index) => (
            <span className="truncate" key={`${detail}-${index}`} title={detail}>
              {detail}
            </span>
          ))
        ) : (
          <span aria-hidden="true">—</span>
        )}
      </div>
      <div className="flex items-center justify-between gap-1.5 px-2.5 py-1 text-[10px] font-mono text-text-secondary">
        <span className="truncate">
          {cursorColorSample
            ? `R:${cursorColorSample.r} G:${cursorColorSample.g} B:${cursorColorSample.b} · L:${cursorColorSample.l} a:${cursorColorSample.a} b:${cursorColorSample.bLab}`
            : 'R:— G:— B:—'}
        </span>
        <button
          aria-pressed={isColorSamplerActive}
          className={`inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10px] transition-colors ${
            isColorSamplerActive
              ? 'bg-accent text-button-text'
              : 'bg-bg-tertiary text-text-secondary hover:text-text-primary'
          }`}
          onClick={() => setEditor((st) => ({ isColorSamplerActive: !st.isColorSamplerActive }))}
          title={t('editor.colorSampler.toggleTooltip')}
          type="button"
        >
          <Pipette aria-hidden="true" size={11} />
          <span>{t('editor.colorSampler.label')}</span>
        </button>
      </div>
      {pinnedColorSamplers.length > 0 && (
        <div className="px-2.5 pb-1.5 flex flex-col gap-0.5 text-[10px] font-mono text-text-secondary">
          <div className="flex items-center justify-between">
            <span>{t('editor.colorSampler.pinsTitle')}</span>
            <button
              className="text-[10px] text-text-secondary hover:text-text-primary"
              onClick={() => setEditor({ pinnedColorSamplers: [] })}
              type="button"
            >
              {t('editor.colorSampler.clearAll')}
            </button>
          </div>
          {pinnedColorSamplers.map((pin) => (
            <div className="flex items-center justify-between gap-1" key={pin.id}>
              <span className="inline-flex items-center gap-1 truncate">
                <span
                  className="inline-block h-2 w-2 shrink-0 rounded-full"
                  style={{ backgroundColor: `rgb(${pin.r}, ${pin.g}, ${pin.b})` }}
                />
                {`#${pin.id} R:${pin.r} G:${pin.g} B:${pin.b} (L:${pin.l})`}
              </span>
              <button
                aria-label={t('editor.colorSampler.removePin')}
                className="opacity-70 hover:opacity-100"
                onClick={() =>
                  setEditor((st) => ({
                    pinnedColorSamplers: st.pinnedColorSamplers.filter((item) => item.id !== pin.id),
                  }))
                }
                type="button"
              >
                <X aria-hidden="true" size={10} />
              </button>
            </div>
          ))}
        </div>
      )}
      <button
        aria-label={toggleLabel}
        className="develop-histogram-collapse"
        data-tooltip={toggleLabel}
        onClick={() => setEditor({ isWaveformVisible: false })}
        type="button"
      >
        <ChevronUp aria-hidden="true" size={13} strokeWidth={1.8} />
      </button>
    </div>
  );
}
