import type { Coord } from './adjustments';

export function getPointerAngle(origin: Coord, pointer: Coord): number {
  return (Math.atan2(pointer.y - origin.y, pointer.x - origin.x) * 180) / Math.PI;
}

export function getCropDragRotation(rotation: number, startAngle: number, pointerAngle: number): number {
  const delta = ((pointerAngle - startAngle + 540) % 360) - 180;
  if (Math.abs(delta) < 0.05) return rotation;
  return Math.max(-45, Math.min(45, Math.round((rotation + delta) * 10) / 10));
}

export function getStraightenCorrection(start: Coord, end: Coord): number | null {
  if (Math.hypot(end.x - start.x, end.y - start.y) < 6) return null;
  // The line is drawn over the already-rotated image, so it gives the remaining correction.
  const angle = getPointerAngle(start, end);
  return Math.round(angle / 90) * 90 - angle;
}
