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
  mode: 'off' | 'hsl-hue' | 'hsl-saturation' | 'hsl-luminance' | 'curve-luma';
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
  const dragSessionRef = useRef<
    | {
        kind: 'hsl';
        startY: number;
        channel: 'hue' | 'saturation' | 'luminance';
        weights: Array<{ key: HslColorKey; weight: number }>;
        baseHsl: Record<HslColorKey, { hue: number; saturation: number; luminance: number }>;
      }
    | {
        kind: 'curve-luma';
        startY: number;
        pointIndex: number;
        pointX: number;
        baseY: number;
        basePoints: Array<{ x: number; y: number }>;
      }
    | null
  >(null);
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

      try {
        const rgb = await invoke<[number, number, number]>(Invokes.SamplePreviewPixelRgb, {
          normalizedX,
          normalizedY,
        });

        if (mode === 'curve-luma') {
          const sampledLuma = Math.min(0.95, Math.max(0.05, 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]));
          const existing = (adjustments.curves?.luma ?? [
            { x: 0, y: 0 },
            { x: 1, y: 1 },
          ]).map((pt) => ({ ...pt }));
          existing.sort((a, b) => a.x - b.x);

          let pointIndex = existing.findIndex(
            (pt, idx) => idx > 0 && idx < existing.length - 1 && Math.abs(pt.x - sampledLuma) < 0.06,
          );
          if (pointIndex < 0 && existing.length < 16) {
            // Interpolate initial Y on current curve before inserting control point
            let interpY = sampledLuma;
            for (let i = 0; i < existing.length - 1; i += 1) {
              if (sampledLuma >= existing[i].x && sampledLuma <= existing[i + 1].x) {
                const span = Math.max(1e-5, existing[i + 1].x - existing[i].x);
                const t = (sampledLuma - existing[i].x) / span;
                interpY = existing[i].y + (existing[i + 1].y - existing[i].y) * t;
                break;
              }
            }
            existing.push({ x: sampledLuma, y: interpY });
            existing.sort((a, b) => a.x - b.x);
            pointIndex = existing.findIndex((pt) => Math.abs(pt.x - sampledLuma) < 1e-4);
          }
          if (pointIndex < 0) {
            pointIndex = Math.max(1, Math.min(existing.length - 2, Math.floor(existing.length / 2)));
          }

          dragSessionRef.current = {
            kind: 'curve-luma',
            startY: event.clientY,
            pointIndex,
            pointX: existing[pointIndex].x,
            baseY: existing[pointIndex].y,
            basePoints: existing,
          };
          setHudText(`LUMA ${Math.round(existing[pointIndex].x * 100)}%`);
          return;
        }

        const channel =
          mode === 'hsl-hue' ? 'hue' : mode === 'hsl-saturation' ? 'saturation' : 'luminance';
        const hue = rgbToHueDeg(rgb[0], rgb[1], rgb[2]);
        const weights = resolveHslBandWeights(hue);
        const currentHsl = { ...INITIAL_ADJUSTMENTS.hsl, ...(adjustments.hsl || {}) };
        const baseHsl = Object.fromEntries(
          HSL_BANDS.map((band) => [band.key, { ...currentHsl[band.key] }]),
        ) as Record<HslColorKey, { hue: number; saturation: number; luminance: number }>;

        dragSessionRef.current = {
          kind: 'hsl',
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
    [mode, adjustments.hsl, adjustments.curves?.luma],
  );

  const handlePointerMove = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      const session = dragSessionRef.current;
      if (!session) return;
      event.stopPropagation();

      if (session.kind === 'curve-luma') {
        const deltaY = (session.startY - event.clientY) / 260;
        const nextY = Math.min(1, Math.max(0, session.baseY + deltaY));
        const nextPoints = session.basePoints.map((pt, idx) =>
          idx === session.pointIndex ? { x: pt.x, y: nextY } : pt,
        );
        setAdjustments((prev) => ({
          ...prev,
          curveMode: 'point',
          curves: {
            ...INITIAL_ADJUSTMENTS.curves,
            ...(prev.curves || {}),
            luma: nextPoints,
          },
        }));
        setHudText(`LUMA ${Math.round(session.pointX * 100)}% → ${Math.round(nextY * 100)}%`);
        return;
      }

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
        {hudText ?? t(mode === 'curve-luma' ? 'adjustments.curves.tatHint' : 'adjustments.color.tatHint')}
      </div>
    </div>
  );
}
