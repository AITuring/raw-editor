import type { Adjustments } from './adjustments/types';

// Mirrors native adjustment_parsing and sidecar_edits. Old recipes use 0.8 units per EV.
const WARM_SCALE = (153.75154 - 40) / 220;
export const exposureInEV = (value: number, version = 2) => (version >= 21 ? value : value / 0.8);
export const exposureFromEV = (ev: number, version = 2) => Math.max(-5, Math.min(5, version >= 21 ? ev : ev * 0.8));

export function convertProcessUnits<T extends Partial<Adjustments>>(edits: T, from: number, to: number): T {
  if (from >= 21 === to >= 21) return edits;
  const result = { ...edits };
  if (typeof edits.exposure === 'number') result.exposure = exposureFromEV(exposureInEV(edits.exposure, from), to);
  if (edits.temperature && edits.temperature > 0) {
    result.temperature = Math.min(100, to >= 21 ? edits.temperature / WARM_SCALE : edits.temperature * WARM_SCALE);
  }
  if (edits.masks)
    result.masks = edits.masks.map((mask) => ({
      ...mask,
      adjustments: convertProcessUnits(mask.adjustments, from, to),
    }));
  return result;
}
