import { useEffect, useState } from 'react';
import { Eye, Plus, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import Slider from '../ui/Slider';
import { AdjustmentSubsection } from '../ui/AdjustmentSubsection';
import type { Adjustments, PointColorSwatchItem } from '../../utils/adjustments/types';

const MAX_POINT_COLORS = 8;

const STARTER_SWATCHES = ['#d9534f', '#e89b3c', '#5cb85c', '#3b82f6', '#8b5cf6', '#ec4899'];

function hexToHsv(hex: string): { h: number; s: number; l: number } {
  const clean = hex.replace('#', '');
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const delta = max - min;
  let h = 0;
  if (delta > 1e-5) {
    if (max === r) h = 60 * (((g - b) / delta) % 6);
    else if (max === g) h = 60 * ((b - r) / delta + 2);
    else h = 60 * ((r - g) / delta + 4);
  }
  if (h < 0) h += 360;
  const s = max > 1e-5 ? delta / max : 0;
  const l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return { h, s, l };
}

interface PointColorPanelProps {
  adjustments: Adjustments;
  setAdjustments(adjustments: Partial<Adjustments> | ((previous: Adjustments) => Adjustments)): void;
  onDragStateChange?: (isDragging: boolean) => void;
}

export default function PointColorPanel({
  adjustments,
  setAdjustments,
  onDragStateChange,
}: PointColorPanelProps) {
  const { t } = useTranslation();
  const swatches = adjustments.pointColor ?? [];
  const [selectedIndex, setSelectedIndex] = useState<number>(0);
  const [isVisualizingRange, setIsVisualizingRange] = useState(false);

  const clampedIndex = swatches.length > 0 ? Math.min(selectedIndex, swatches.length - 1) : -1;
  const activeSwatch = clampedIndex >= 0 ? swatches[clampedIndex] : null;

  useEffect(() => {
    const nextPreviewIndex = isVisualizingRange && clampedIndex >= 0 ? clampedIndex : -1;
    setAdjustments((prev) =>
      (prev.pointColorPreviewIndex ?? -1) === nextPreviewIndex
        ? prev
        : { ...prev, pointColorPreviewIndex: nextPreviewIndex },
    );
  }, [isVisualizingRange, clampedIndex, setAdjustments]);

  useEffect(() => {
    return () => {
      setAdjustments((prev) =>
        (prev.pointColorPreviewIndex ?? -1) === -1 ? prev : { ...prev, pointColorPreviewIndex: -1 },
      );
    };
  }, [setAdjustments]);

  const updateSwatches = (updater: (current: PointColorSwatchItem[]) => PointColorSwatchItem[]) => {
    setAdjustments((prev) => ({
      ...prev,
      pointColor: updater(prev.pointColor ?? []),
    }));
  };

  const handleAddSwatch = (hex?: string) => {
    if (swatches.length >= MAX_POINT_COLORS) return;
    const chosenHex = hex ?? STARTER_SWATCHES[swatches.length % STARTER_SWATCHES.length];
    const { h, s, l } = hexToHsv(chosenHex);
    const id =
      typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
        ? crypto.randomUUID()
        : `pc-${Date.now()}-${swatches.length}`;
    const newItem: PointColorSwatchItem = {
      id,
      hex: chosenHex,
      srcHue: h,
      srcSat: s,
      srcLum: l,
      range: 50,
      hueShift: 0,
      satShift: 0,
      lumShift: 0,
      enabled: true,
    };
    updateSwatches((current) => [...current, newItem]);
    setSelectedIndex(swatches.length);
  };

  const handleUpdateActive = (patch: Partial<PointColorSwatchItem>) => {
    if (clampedIndex < 0) return;
    updateSwatches((current) =>
      current.map((item, idx) => (idx === clampedIndex ? { ...item, ...patch } : item)),
    );
  };

  const handleDeleteActive = () => {
    if (clampedIndex < 0) return;
    updateSwatches((current) => current.filter((_, idx) => idx !== clampedIndex));
    setSelectedIndex((prev) => Math.max(0, prev - 1));
    setIsVisualizingRange(false);
  };

  return (
    <AdjustmentSubsection title={t('adjustments.color.pointColor.title')}>
      <div className="flex flex-wrap items-center gap-1.5 mb-2">
        {swatches.map((swatch, idx) => (
          <button
            aria-label={`${t('adjustments.color.pointColor.swatch')} ${idx + 1}`}
            className={`h-6 w-6 rounded-full border-2 transition-transform ${
              idx === clampedIndex ? 'scale-110 border-text-primary' : 'border-border-primary opacity-80'
            } ${!swatch.enabled ? 'opacity-35' : ''}`}
            key={swatch.id}
            onClick={() => setSelectedIndex(idx)}
            style={{ backgroundColor: swatch.hex }}
            type="button"
          />
        ))}
        {swatches.length < MAX_POINT_COLORS && (
          <button
            className="inline-flex h-6 items-center gap-1 rounded-full border border-border-primary bg-bg-secondary px-2 text-xs text-text-primary hover:bg-bg-tertiary"
            onClick={() => handleAddSwatch()}
            type="button"
          >
            <Plus aria-hidden="true" size={12} />
            <span>{t('adjustments.color.pointColor.add')}</span>
          </button>
        )}
      </div>

      {activeSwatch && (
        <div className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <label className="inline-flex items-center gap-1.5 text-xs text-text-secondary">
              <span>{t('adjustments.color.pointColor.targetColor')}</span>
              <input
                aria-label={t('adjustments.color.pointColor.targetColor')}
                className="h-5 w-7 cursor-pointer rounded border border-border-primary bg-transparent p-0"
                onChange={(event) => {
                  const hex = event.target.value;
                  const { h, s, l } = hexToHsv(hex);
                  handleUpdateActive({ hex, srcHue: h, srcSat: s, srcLum: l });
                }}
                type="color"
                value={activeSwatch.hex}
              />
            </label>
            <div className="flex items-center gap-1">
              <button
                aria-pressed={isVisualizingRange}
                className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs ${
                  isVisualizingRange
                    ? 'bg-accent text-button-text'
                    : 'bg-bg-secondary text-text-secondary hover:text-text-primary'
                }`}
                onClick={() => setIsVisualizingRange((prev) => !prev)}
                type="button"
              >
                <Eye aria-hidden="true" size={12} />
                <span>{t('adjustments.color.pointColor.visualizeRange')}</span>
              </button>
              <button
                aria-label={t('adjustments.color.pointColor.remove')}
                className="rounded p-1 text-text-secondary hover:bg-bg-tertiary hover:text-text-primary"
                onClick={handleDeleteActive}
                type="button"
              >
                <Trash2 aria-hidden="true" size={12} />
              </button>
            </div>
          </div>

          <Slider
            label={t('adjustments.color.hue')}
            max={100}
            min={-100}
            defaultValue={0}
            onChange={(event) => handleUpdateActive({ hueShift: Number(event.target.value) })}
            step={1}
            value={activeSwatch.hueShift}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.color.saturation')}
            max={100}
            min={-100}
            defaultValue={0}
            onChange={(event) => handleUpdateActive({ satShift: Number(event.target.value) })}
            step={1}
            value={activeSwatch.satShift}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.color.luminance')}
            max={100}
            min={-100}
            defaultValue={0}
            onChange={(event) => handleUpdateActive({ lumShift: Number(event.target.value) })}
            step={1}
            value={activeSwatch.lumShift}
            onDragStateChange={onDragStateChange}
          />
          <Slider
            label={t('adjustments.color.pointColor.range')}
            max={100}
            min={5}
            defaultValue={50}
            fillOrigin="min"
            onChange={(event) => handleUpdateActive({ range: Number(event.target.value) })}
            step={1}
            value={activeSwatch.range}
            onDragStateChange={onDragStateChange}
          />
        </div>
      )}
    </AdjustmentSubsection>
  );
}
