import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import { Invokes } from '../../ui/AppProperties';
import type { RenderSize } from '../../../hooks/useImageRenderSize';
import { INITIAL_ADJUSTMENTS, type Adjustments } from '../../../utils/adjustments';

type HslColorKey = Extract<keyof Adjustments['hsl'], string>;

const HSL_BANDS: Array<{ key: HslColorKey; hue: number }> = [
  { key: 'red', hue: 0 },
  { key: 'orange', hue: 30 },
  { key: 'yellow', hue: 60 },
  { key: 'green', hue: 120 },
  { key: 'aqua', hue: 180 },
  { key: 'blue', hue: 240 },
  { key: 'purple', hue: 285 },
  { key: 'magenta', hue: 330 },
];

function rgbToHueDeg(r: number, g: number, b: number): number {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const delta = max - min;
  if (delta < 1e-5) return 0;
  let h = 0;
  if (max === r) h = 60 * (((g - b) / delta) % 6);
  else if (max === g) h = 60 * ((b - r) / delta + 2);
  else h = 60 * ((r - g) / delta + 4);
  return h < 0 ? h + 360 : h;
}

function resolveHslBandWeights(hueDeg: number): Array<{ key: HslColorKey; weight: number }> {
  const distances = HSL_BANDS.map((band) => {
    const raw = Math.abs(hueDeg - band.hue);
    const dist = Math.min(raw, 360 - raw);
    return { key: band.key, dist };
  }).sort((a, b) => a.dist - b.dist);

  const primary = distances[0];
  const secondary = distances[1];
  const span = primary.dist + secondary.dist;
  if (span <= 1e-4) return [{ key: primary.key, weight: 1 }];
  const w1 = secondary.dist / span;
  const w2 = primary.dist / span;
  return w2 > 0.12
    ? [
        { key: primary.key, weight: w1 },
        { key: secondary.key, weight: w2 },
      ]
    : [{ key: primary.key, weight: 1 }];
}

interface TargetedAdjustmentOverlayProps {
  mode: 'off' | 'hsl-hue' | 'hsl-saturation' | 'hsl-luminance';
  imageRenderSize: RenderSize;
  adjustments: Adjustments;
  setAdjustments(update: Partial<Adjustments> | ((previous: Adjustments) => Adjustments)): void;
  onExit(): void;
}

export default function TargetedAdjustmentOverlay({
  mode,
  imageRenderSize,
  adjustments,
  setAdjustments,
  onExit,
}: TargetedAdjustmentOverlayProps) {
  const { t } = useTranslation();
  const frameRef = useRef<HTMLDivElement>(null);
  const dragSessionRef = useRef<{
    startY: number;
    channel: 'hue' | 'saturation' | 'luminance';
    weights: Array<{ key: HslColorKey; weight: number }>;
    baseHsl: Record<HslColorKey, { hue: number; saturation: number; luminance: number }>;
  } | null>(null);
  const [hudText, setHudText] = useState<string | null>(null);

  useEffect(() => {
    if (mode === 'off') return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        onExit();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [mode, onExit]);

  const handlePointerDown = useCallback(
    async (event: React.PointerEvent<HTMLDivElement>) => {
      if (mode === 'off') return;
      const rect = frameRef.current?.getBoundingClientRect();
      if (!rect || rect.width <= 0 || rect.height <= 0) return;

      event.stopPropagation();
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);

      const normalizedX = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
      const normalizedY = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
      const channel =
        mode === 'hsl-hue' ? 'hue' : mode === 'hsl-saturation' ? 'saturation' : 'luminance';

      try {
        const rgb = await invoke<[number, number, number]>(Invokes.SamplePreviewPixelRgb, {
          normalizedX,
          normalizedY,
        });
        const hue = rgbToHueDeg(rgb[0], rgb[1], rgb[2]);
        const weights = resolveHslBandWeights(hue);
        const currentHsl = { ...INITIAL_ADJUSTMENTS.hsl, ...(adjustments.hsl || {}) };
        const baseHsl = Object.fromEntries(
          HSL_BANDS.map((band) => [band.key, { ...currentHsl[band.key] }]),
        ) as Record<HslColorKey, { hue: number; saturation: number; luminance: number }>;

        dragSessionRef.current = {
          startY: event.clientY,
          channel,
          weights,
          baseHsl,
        };
        setHudText(`${weights[0].key.toUpperCase()} · ${channel}`);
      } catch {
        dragSessionRef.current = null;
      }
    },
    [mode, adjustments.hsl],
  );

  const handlePointerMove = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      const session = dragSessionRef.current;
      if (!session) return;
      event.stopPropagation();

      const delta = Math.round((session.startY - event.clientY) * 0.6);
      setAdjustments((prev) => {
        const nextHsl = { ...INITIAL_ADJUSTMENTS.hsl, ...(prev.hsl || {}) };
        for (const { key, weight } of session.weights) {
          const baseVal = session.baseHsl[key][session.channel];
          const updated = Math.max(-100, Math.min(100, Math.round(baseVal + delta * weight)));
          nextHsl[key] = { ...nextHsl[key], [session.channel]: updated };
        }
        return { ...prev, hsl: nextHsl };
      });

      const primary = session.weights[0];
      const nextVal = Math.max(
        -100,
        Math.min(100, Math.round(session.baseHsl[primary.key][session.channel] + delta * primary.weight)),
      );
      setHudText(`${primary.key.toUpperCase()} ${nextVal >= 0 ? `+${nextVal}` : nextVal}`);
    },
    [setAdjustments],
  );

  const handlePointerUp = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
    if (!dragSessionRef.current) return;
    event.stopPropagation();
    dragSessionRef.current = null;
    setHudText(null);
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  }, []);

  if (mode === 'off' || imageRenderSize.width <= 0 || imageRenderSize.height <= 0) {
    return null;
  }

  return (
    <div
      ref={frameRef}
      className="absolute z-40 cursor-ns-resize select-none"
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      style={{
        width: `${imageRenderSize.width}px`,
        height: `${imageRenderSize.height}px`,
      }}
    >
      <div className="pointer-events-none absolute left-1/2 top-3 -translate-x-1/2 rounded-full border border-white/25 bg-black/75 px-3 py-1 text-xs font-medium text-white shadow-md backdrop-blur-xs">
        {hudText ?? t('adjustments.color.tatHint')}
      </div>
    </div>
  );
}
