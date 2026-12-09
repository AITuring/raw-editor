import type { Adjustments } from './types';

export type ClippingWarning = 'shadows' | 'highlights';
export type ClippingWarnings = Record<ClippingWarning, boolean>;

export function getClippingWarnings(
  adjustments: Pick<Adjustments, 'showClipping' | 'clippingWarnings'>,
): ClippingWarnings {
  return {
    shadows: adjustments.showClipping || adjustments.clippingWarnings?.shadows === true,
    highlights: adjustments.showClipping || adjustments.clippingWarnings?.highlights === true,
  };
}

export function toggleClippingWarning(adjustments: Adjustments, side?: ClippingWarning): Adjustments {
  const current = getClippingWarnings(adjustments);
  const enableBoth = !current.shadows || !current.highlights;
  const clippingWarnings = side
    ? { ...current, [side]: !current[side] }
    : { shadows: enableBoth, highlights: enableBoth };
  return { ...adjustments, showClipping: false, clippingWarnings };
}
