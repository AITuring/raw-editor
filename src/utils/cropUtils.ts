import type { Crop, PixelCrop } from 'react-image-crop';
import type { Adjustments } from './adjustments';

export type CropConstraintTransform = Pick<
  Adjustments,
  | 'orientationSteps'
  | 'flipHorizontal'
  | 'flipVertical'
  | 'transformDistortion'
  | 'transformProjection'
  | 'transformVertical'
  | 'transformHorizontal'
  | 'transformRotate'
  | 'transformAspect'
  | 'transformScale'
  | 'transformXOffset'
  | 'transformYOffset'
  | 'lensDistortionAmount'
  | 'lensDistortionEnabled'
  | 'lensDistortionParams'
  | 'lensTcaAmount'
  | 'lensTcaEnabled'
  | 'lensVignetteAmount'
  | 'lensVignetteEnabled'
  | 'sectionVisibility'
>;

export function getOrientedDimensions(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
): { width: number; height: number } {
  const isSwapped = orientationSteps === 1 || orientationSteps === 3;
  return {
    width: isSwapped ? imageHeight : imageWidth,
    height: isSwapped ? imageWidth : imageHeight,
  };
}

export function calculateCenteredCrop(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  aspectRatio: number | null,
  rotation: number = 0,
  constrainToImage: boolean = false,
  transform?: CropConstraintTransform,
): Crop | null {
  if (!aspectRatio || aspectRatio <= 0) return null;

  const { width: W, height: H } = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);

  const angle = constrainToImage ? Math.abs(rotation) : 0;
  const rad = ((angle % 180) * Math.PI) / 180;
  const sin = Math.sin(rad);
  const cos = Math.cos(rad);

  const h_c = Math.min(H / (aspectRatio * sin + cos), W / (aspectRatio * cos + sin));
  const w_c = aspectRatio * h_c;

  const candidate: Crop = {
    unit: 'px',
    x: Math.round((W - w_c) / 2),
    y: Math.round((H - h_c) / 2),
    width: Math.round(w_c),
    height: Math.round(h_c),
  };

  if (isCropWithinBounds(candidate, W, H, rotation, constrainToImage, transform)) return candidate;

  let lower = 0;
  let upper = 1;
  let best: Crop | null = null;
  for (let index = 0; index < 18; index += 1) {
    const factor = (lower + upper) / 2;
    const width = w_c * factor;
    const height = h_c * factor;
    const test: Crop = {
      unit: 'px',
      x: (W - width) / 2,
      y: (H - height) / 2,
      width,
      height,
    };
    if (isCropWithinBounds(test, W, H, rotation, constrainToImage, transform)) {
      best = test;
      lower = factor;
    } else {
      upper = factor;
    }
  }

  if (!best) return null;

  const centerX = best.x + best.width / 2;
  const centerY = best.y + best.height / 2;
  for (let inset = 0; inset <= 32; inset += 1) {
    const factor = Math.max(0, 1 - inset / Math.min(best.width, best.height));
    const width = Math.max(1, Math.floor(best.width * factor));
    const height = Math.max(1, Math.floor(best.height * factor));
    const rounded: Crop = {
      unit: 'px',
      x: Math.ceil(centerX - width / 2),
      y: Math.ceil(centerY - height / 2),
      width,
      height,
    };
    if (isCropWithinBounds(rounded, W, H, rotation, constrainToImage, transform)) return rounded;
  }

  return null;
}

const MAX_PROJECTION_STRENGTH = 1.1;

function invertProjectionPoint(
  x: number,
  y: number,
  centerX: number,
  centerY: number,
  projection: number,
): [number, number] {
  if (Math.abs(projection) < 1e-5) return [x, y];

  const dx = x - centerX;
  const dy = y - centerY;
  const halfDiagonal = Math.hypot(centerX, centerY);
  const radius = Math.hypot(dx, dy);
  if (radius < 1e-6 || halfDiagonal < 1e-6) return [x, y];

  const normalizedRadius = radius / halfDiagonal;
  const strength = (Math.abs(projection) / 100) * MAX_PROJECTION_STRENGTH;
  const sourceRadius =
    projection > 0
      ? Math.tan(Math.min(strength * normalizedRadius, Math.PI / 2 - 1e-4)) / strength
      : Math.atan(strength * normalizedRadius) / strength;
  const radialScale = sourceRadius / normalizedRadius;
  return [centerX + dx * radialScale, centerY + dy * radialScale];
}

function hasNativeGeometryWarp(transform: CropConstraintTransform): boolean {
  const geometryVisible = transform.sectionVisibility?.geometry ?? true;
  const geometryControls = [
    transform.transformProjection,
    transform.transformVertical,
    transform.transformHorizontal,
    transform.transformRotate,
    transform.transformAspect,
    transform.transformXOffset,
    transform.transformYOffset,
  ];
  if (
    geometryVisible &&
    ((transform.transformScale ?? 100) !== 100 || geometryControls.some((value) => (value ?? 0) !== 0))
  )
    return true;

  const opticsVisible = transform.sectionVisibility?.optics ?? transform.sectionVisibility?.details ?? true;
  if (!opticsVisible) return false;
  const optics = transform.lensDistortionParams;
  const nonDefaultAmount = (amount: number | undefined) => Math.abs((amount ?? 100) / 100 - 1) >= 1e-4;
  return (
    (transform.transformDistortion ?? 0) !== 0 ||
    (transform.lensDistortionEnabled !== false &&
      (nonDefaultAmount(transform.lensDistortionAmount) ||
        Boolean(optics && [optics.k1, optics.k2, optics.k3].some((value) => Math.abs(value) >= 1e-6)))) ||
    (transform.lensTcaEnabled !== false &&
      (nonDefaultAmount(transform.lensTcaAmount) ||
        Boolean(optics && [optics.tca_vr, optics.tca_vb].some((value) => Math.abs(value - 1) >= 1e-6)))) ||
    (transform.lensVignetteEnabled !== false &&
      (nonDefaultAmount(transform.lensVignetteAmount) ||
        Boolean(optics && [optics.vig_k1, optics.vig_k2, optics.vig_k3].some((value) => Math.abs(value) >= 1e-6))))
  );
}

function isGeometrySampleVisible(
  orientedX: number,
  orientedY: number,
  orientedWidth: number,
  orientedHeight: number,
  sourceWidth: number,
  sourceHeight: number,
  rotation: number,
  hasGeometryWarp: boolean,
  transform: CropConstraintTransform,
): boolean {
  const orientedCenterX = orientedWidth / 2;
  const orientedCenterY = orientedHeight / 2;
  const rotationRadians = (-rotation * Math.PI) / 180;
  const rotationCosine = Math.cos(rotationRadians);
  const rotationSine = Math.sin(rotationRadians);
  const rotatedX =
    rotationCosine * (orientedX - orientedCenterX) - rotationSine * (orientedY - orientedCenterY) + orientedCenterX;
  const rotatedY =
    rotationSine * (orientedX - orientedCenterX) + rotationCosine * (orientedY - orientedCenterY) + orientedCenterY;

  // Native geometry samples pixel centers and fills uncovered rotation edges with transparency.
  const lastOrientedX = orientedWidth - 1;
  const lastOrientedY = orientedHeight - 1;
  const pixelTolerance = 1e-6;
  if (
    rotatedX < -pixelTolerance ||
    rotatedY < -pixelTolerance ||
    rotatedX > lastOrientedX + pixelTolerance ||
    rotatedY > lastOrientedY + pixelTolerance
  ) {
    return false;
  }
  if (!hasGeometryWarp) return true;

  const unflippedX = transform.flipHorizontal ? lastOrientedX - rotatedX : rotatedX;
  const unflippedY = transform.flipVertical ? lastOrientedY - rotatedY : rotatedY;
  const lastSourceX = sourceWidth - 1;
  const lastSourceY = sourceHeight - 1;
  const steps = ((transform.orientationSteps % 4) + 4) % 4;
  let geometryX = unflippedX;
  let geometryY = unflippedY;
  if (steps === 1) {
    geometryX = unflippedY;
    geometryY = lastSourceY - unflippedX;
  } else if (steps === 2) {
    geometryX = lastSourceX - unflippedX;
    geometryY = lastSourceY - unflippedY;
  } else if (steps === 3) {
    geometryX = lastSourceX - unflippedY;
    geometryY = unflippedX;
  }

  const geometryVisible = transform.sectionVisibility?.geometry ?? true;
  const projection = geometryVisible ? (transform.transformProjection ?? 0) : 0;
  const vertical = geometryVisible ? (transform.transformVertical ?? 0) : 0;
  const horizontal = geometryVisible ? (transform.transformHorizontal ?? 0) : 0;
  const geometryRotation = geometryVisible ? (transform.transformRotate ?? 0) : 0;
  const aspect = geometryVisible ? (transform.transformAspect ?? 0) : 0;
  const scale = geometryVisible ? (transform.transformScale ?? 100) : 100;
  const xOffset = geometryVisible ? (transform.transformXOffset ?? 0) : 0;
  const yOffset = geometryVisible ? (transform.transformYOffset ?? 0) : 0;
  const centerX = sourceWidth / 2;
  const centerY = sourceHeight / 2;
  const offsetX = (xOffset / 100) * sourceWidth;
  const offsetY = (yOffset / 100) * sourceHeight;
  let x = geometryX - centerX - offsetX;
  let y = geometryY - centerY - offsetY;
  const perspectiveHorizontal = -horizontal / (50 * sourceWidth);
  const perspectiveVertical = vertical / (50 * sourceHeight);
  const perspectiveDenominator = 1 - perspectiveHorizontal * x - perspectiveVertical * y;
  if (!Number.isFinite(perspectiveDenominator) || Math.abs(perspectiveDenominator) < 1e-6) return false;
  x /= perspectiveDenominator;
  y /= perspectiveDenominator;

  const geometryRadians = (-geometryRotation * Math.PI) / 180;
  const geometryCosine = Math.cos(geometryRadians);
  const geometrySine = Math.sin(geometryRadians);
  const unrotatedX = geometryCosine * x - geometrySine * y;
  const unrotatedY = geometrySine * x + geometryCosine * y;
  const aspectFactor = aspect >= 0 ? 1 + aspect / 100 : 1 / (1 + Math.abs(aspect) / 100);
  const scaleFactor = scale / 100;
  if (Math.abs(scaleFactor) < 1e-6 || Math.abs(aspectFactor) < 1e-6) return false;
  let sourceX = centerX + unrotatedX / (scaleFactor * aspectFactor);
  let sourceY = centerY + unrotatedY / scaleFactor;

  [sourceX, sourceY] = invertProjectionPoint(sourceX, sourceY, centerX, centerY, projection);

  const opticsVisible = transform.sectionVisibility?.optics ?? transform.sectionVisibility?.details ?? true;
  const optics = opticsVisible ? transform.lensDistortionParams : null;
  const params = transform.lensDistortionEnabled !== false ? optics : null;
  if (params) {
    const dx = sourceX - centerX;
    const dy = sourceY - centerY;
    const radius = Math.hypot(dx, dy);
    if (radius > 1e-6) {
      const halfDiagonal = Math.hypot(centerX, centerY);
      const normalizedRadius = radius / halfDiagonal;
      const radiusSquared = normalizedRadius * normalizedRadius;
      const distortedRadius =
        params.model === 1
          ? normalizedRadius *
            (params.k1 * radiusSquared * normalizedRadius +
              params.k2 * radiusSquared +
              params.k3 * normalizedRadius +
              (1 - params.k1 - params.k2 - params.k3))
          : normalizedRadius *
            (1 + params.k1 * radiusSquared + params.k2 * radiusSquared ** 2 + params.k3 * radiusSquared ** 3);
      const lensAmount = ((transform.lensDistortionAmount ?? 100) / 100) * 2.5;
      const effectiveRadius = normalizedRadius + (distortedRadius - normalizedRadius) * lensAmount;
      const radialScale = effectiveRadius / normalizedRadius;
      sourceX = centerX + dx * radialScale;
      sourceY = centerY + dy * radialScale;
    }
  }

  const manualDistortion = opticsVisible ? (transform.transformDistortion ?? 0) : 0;
  if (Math.abs(manualDistortion) >= 1e-5) {
    const dx = sourceX - centerX;
    const dy = sourceY - centerY;
    const normalizedRadiusSquared = (dx * dx + dy * dy) / (centerX * centerX + centerY * centerY);
    const factor = 1 + (manualDistortion / 100) * 2.5 * normalizedRadiusSquared;
    sourceX = centerX + dx * factor;
    sourceY = centerY + dy * factor;
  }

  // Non-identity geometry needs both bilinear neighbours to exist in the source buffer.
  return sourceX >= 0 && sourceY >= 0 && sourceX < lastSourceX && sourceY < lastSourceY;
}

export function isCropWithinBounds(
  crop: Partial<Crop>,
  imageW: number,
  imageH: number,
  rotation: number,
  constrainToImage: boolean = false,
  transform?: CropConstraintTransform,
): boolean {
  if (
    crop.x === undefined ||
    crop.y === undefined ||
    !crop.width ||
    !crop.height ||
    crop.x < -1 ||
    crop.y < -1 ||
    crop.x + crop.width > imageW + 1 ||
    crop.y + crop.height > imageH + 1
  ) {
    return false;
  }

  if (!constrainToImage) {
    return true;
  }

  if (transform) {
    const steps = ((transform.orientationSteps % 4) + 4) % 4;
    const sourceWidth = steps === 1 || steps === 3 ? imageH : imageW;
    const sourceHeight = steps === 1 || steps === 3 ? imageW : imageH;
    const hasGeometryWarp = hasNativeGeometryWarp(transform);
    const samples = [0, 0.25, 0.5, 0.75, 1];
    for (const xFactor of samples) {
      for (const yFactor of samples) {
        if (
          !isGeometrySampleVisible(
            crop.x + Math.max(0, crop.width - 1) * xFactor,
            crop.y + Math.max(0, crop.height - 1) * yFactor,
            imageW,
            imageH,
            sourceWidth,
            sourceHeight,
            rotation,
            hasGeometryWarp,
            transform,
          )
        ) {
          return false;
        }
      }
    }
    return true;
  }

  if (Math.abs(rotation) < 1e-6) return true;

  const cx = imageW / 2;
  const cy = imageH / 2;
  const rad = (-rotation * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);
  const pts = [
    { x: crop.x, y: crop.y },
    { x: crop.x + crop.width, y: crop.y },
    { x: crop.x, y: crop.y + crop.height },
    { x: crop.x + crop.width, y: crop.y + crop.height },
  ];
  for (let i = 0; i < 4; i++) {
    const nx = cos * (pts[i].x - cx) - sin * (pts[i].y - cy) + cx;
    const ny = sin * (pts[i].x - cx) + cos * (pts[i].y - cy) + cy;
    if (nx < -1 || nx > imageW + 1 || ny < -1 || ny > imageH + 1) return false;
  }
  return true;
}

export function calculateAreaPreservingCrop(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  aspectRatio: number | null,
  rotation: number,
  currentCrop: Crop | null | undefined,
  constrainToImage: boolean = false,
  transform?: CropConstraintTransform,
): Crop | null {
  if (!aspectRatio || aspectRatio <= 0 || !currentCrop || !currentCrop.width || !currentCrop.height) return null;

  const { width: W, height: H } = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);

  const area = currentCrop.width * currentCrop.height;
  const newH = Math.sqrt(area / aspectRatio);
  const newW = aspectRatio * newH;
  const centerX = currentCrop.x + currentCrop.width / 2;
  const centerY = currentCrop.y + currentCrop.height / 2;

  const candidate: Crop = {
    unit: 'px',
    x: Math.round(centerX - newW / 2),
    y: Math.round(centerY - newH / 2),
    width: Math.round(newW),
    height: Math.round(newH),
  };

  return isCropWithinBounds(candidate, W, H, rotation, constrainToImage, transform) ? candidate : null;
}

export function areCropsApproximatelyEqual(
  first: Crop | null | undefined,
  second: Crop | null | undefined,
  tolerance: number = 2,
): boolean {
  if (!first || !second) return first === second;
  return (
    Math.abs(first.x - second.x) <= tolerance &&
    Math.abs(first.y - second.y) <= tolerance &&
    Math.abs(first.width - second.width) <= tolerance &&
    Math.abs(first.height - second.height) <= tolerance
  );
}

export function cropToPixels(crop: Crop, width: number, height: number): Crop {
  if (crop.unit !== '%') return { ...crop, unit: 'px' };
  return {
    unit: 'px',
    x: (crop.x / 100) * width,
    y: (crop.y / 100) * height,
    width: (crop.width / 100) * width,
    height: (crop.height / 100) * height,
  };
}

export function resolveCropPixelRect(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  crop?: Crop | null,
): PixelCrop {
  const oriented = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);
  const full = {
    unit: 'px' as const,
    x: 0,
    y: 0,
    width: Math.max(1, Math.round(oriented.width) || 1),
    height: Math.max(1, Math.round(oriented.height) || 1),
  };
  if (!crop || ![crop.x, crop.y, crop.width, crop.height].every(Number.isFinite)) return full;

  // Match the native encoder: round the crop before clipping it to the rotated image.
  const { x, y, width, height } = cropToPixels(crop, full.width, full.height);
  const left = Math.max(0, Math.round(x));
  const top = Math.max(0, Math.round(y));
  const croppedWidth = Math.min(Math.round(width), full.width - left);
  const croppedHeight = Math.min(Math.round(height), full.height - top);
  return croppedWidth > 0 && croppedHeight > 0
    ? { unit: 'px', x: left, y: top, width: croppedWidth, height: croppedHeight }
    : full;
}

export function getCropOutputDimensions(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  crop?: Crop | null,
): { width: number; height: number } {
  const { width, height } = resolveCropPixelRect(imageWidth, imageHeight, orientationSteps, crop);
  return { width, height };
}

export function finalizeCropBounds(
  crop: Crop,
  imageWidth: number,
  imageHeight: number,
  rotation: number,
  constrainToImage: boolean,
  transform: CropConstraintTransform,
  aspectRatio: number | null,
): Crop | null {
  const { x, y, width, height } = cropToPixels(crop, imageWidth, imageHeight);

  const toPixelRect = (roundStart: (value: number) => number, roundEnd: (value: number) => number): Crop => {
    const left = Math.max(0, roundStart(x));
    const top = Math.max(0, roundStart(y));
    const spanX = Math.min(imageWidth, roundEnd(x + width)) - left;
    const spanY = Math.min(imageHeight, roundEnd(y + height)) - top;
    const cropWidth = aspectRatio ? Math.min(spanX, Math.round(spanY * aspectRatio)) : spanX;
    const cropHeight = aspectRatio ? Math.min(spanY, Math.round(spanX / aspectRatio)) : spanY;
    return {
      unit: 'px',
      x: left + Math.floor((spanX - cropWidth) / 2),
      y: top + Math.floor((spanY - cropHeight) / 2),
      width: cropWidth,
      height: cropHeight,
    };
  };

  const isValid = (rect: Crop) =>
    rect.width > 0 &&
    rect.height > 0 &&
    isCropWithinBounds(rect, imageWidth, imageHeight, rotation, constrainToImage, transform);

  const rounded = toPixelRect(Math.round, Math.round);
  if (isValid(rounded)) return rounded;

  // Rounding an edge outward can cross a rotated image boundary after a valid drag.
  const inset = toPixelRect(Math.ceil, Math.floor);
  return isValid(inset) ? inset : null;
}

export function cropForTransfer(crop: Crop, imageWidth: number, imageHeight: number, orientation: number): Crop {
  if (crop.unit === '%') return crop;
  const { width, height } = getOrientedDimensions(imageWidth, imageHeight, orientation);
  if (width <= 0 || height <= 0) throw new Error('Source dimensions are unavailable');
  return {
    unit: '%',
    x: (crop.x / width) * 100,
    y: (crop.y / height) * 100,
    width: (crop.width / width) * 100,
    height: (crop.height / height) * 100,
  };
}

export function fitTransferredCrop(
  crop: Crop,
  imageWidth: number,
  imageHeight: number,
  orientation: number,
  ratio?: number | null,
): Crop {
  const { width, height } = getOrientedDimensions(imageWidth, imageHeight, orientation);
  const pixels = cropToPixels(crop, width, height);
  if (!ratio || ratio <= 0 || crop.unit !== '%') return pixels;
  const fittedWidth = Math.min(pixels.width, pixels.height * ratio);
  const fittedHeight = fittedWidth / ratio;
  return {
    unit: 'px',
    x: pixels.x + (pixels.width - fittedWidth) / 2,
    y: pixels.y + (pixels.height - fittedHeight) / 2,
    width: fittedWidth,
    height: fittedHeight,
  };
}

export type CropSyncMode = 'ratio' | 'frame';

type CropSource = {
  width: number;
  height: number;
  adjustments: Pick<Adjustments, 'crop' | 'aspectRatio' | 'orientationSteps'>;
};
type CropTarget = { width: number; height: number; adjustments: Adjustments };

export function getCropSyncEdits(
  mode: CropSyncMode,
  source: CropSource,
  target: CropTarget,
): Pick<Adjustments, 'crop' | 'aspectRatio'> | null {
  const from = source.adjustments;
  const to = target.adjustments;
  const sourceFrame = resolveCropPixelRect(source.width, source.height, from.orientationSteps, from.crop);
  const oriented = getOrientedDimensions(target.width, target.height, to.orientationSteps);
  const targetFrame = resolveCropPixelRect(target.width, target.height, to.orientationSteps, to.crop);
  const sourceRatio = from.aspectRatio ?? sourceFrame.width / sourceFrame.height;
  const landscapeRatio = Math.max(sourceRatio, 1 / sourceRatio);
  const targetIsPortrait =
    targetFrame.width === targetFrame.height
      ? oriented.width < oriented.height
      : targetFrame.width < targetFrame.height;
  const ratio = mode === 'frame' ? from.aspectRatio : targetIsPortrait ? 1 / landscapeRatio : landscapeRatio;
  let desired: Crop;

  if (mode === 'frame') {
    const transferred = cropForTransfer(sourceFrame, source.width, source.height, from.orientationSteps);
    desired = fitTransferredCrop(transferred, target.width, target.height, to.orientationSteps, ratio);
  } else {
    const frame = targetFrame;
    const aspect = ratio ?? sourceRatio;
    const width = Math.min(frame.width, frame.height * aspect);
    const height = width / aspect;
    desired = {
      unit: 'px',
      width,
      height,
      x: frame.x + (frame.width - width) / 2,
      y: frame.y + (frame.height - height) / 2,
    };
  }

  const resolve = (frame: Crop) =>
    finalizeCropBounds(frame, oriented.width, oriented.height, to.rotation ?? 0, to.constrainCrop ?? false, to, ratio);
  let best = resolve(desired);
  if (!best && to.constrainCrop) {
    let low = 0;
    let high = 1;
    for (let step = 0; step < 18; step += 1) {
      const scale = (low + high) / 2;
      const width = desired.width * scale;
      const height = desired.height * scale;
      const candidate = resolve({
        unit: 'px',
        width,
        height,
        x: desired.x + (desired.width - width) / 2,
        y: desired.y + (desired.height - height) / 2,
      });
      if (candidate) {
        best = candidate;
        low = scale;
      } else {
        high = scale;
      }
    }
  }
  return best ? { crop: best, aspectRatio: ratio } : null;
}

export function normalizeCropToSourcePixels(
  adjustments: Adjustments,
  imageWidth: number,
  imageHeight: number,
): Adjustments {
  if (adjustments.crop?.unit !== '%' || imageWidth <= 0 || imageHeight <= 0) return adjustments;
  const { width, height } = getOrientedDimensions(imageWidth, imageHeight, adjustments.orientationSteps ?? 0);
  return { ...adjustments, crop: cropToPixels(adjustments.crop, width, height) };
}

/**
 * Keeps a hand-authored crop intact while making the constraint switch behave
 * like Camera Raw: enabling it trims blank transform edges, disabling it
 * restores the full available canvas when the crop was auto-managed.
 */
export function resolveCropForConstraintChange(
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  aspectRatio: number | null,
  rotation: number,
  currentCrop: Crop | null | undefined,
  nextConstrainToImage: boolean,
  transform?: CropConstraintTransform,
): Crop | null {
  const { width, height } = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);
  const ratio = aspectRatio && aspectRatio > 0 ? aspectRatio : width / height;
  const currentPixelCrop = currentCrop ? cropToPixels(currentCrop, width, height) : null;
  const nextMaximum = calculateCenteredCrop(
    imageWidth,
    imageHeight,
    orientationSteps,
    ratio,
    rotation,
    nextConstrainToImage,
    transform,
  );

  if (!currentPixelCrop) return nextMaximum;

  if (nextConstrainToImage) {
    return isCropWithinBounds(currentPixelCrop, width, height, rotation, true, transform)
      ? currentPixelCrop
      : nextMaximum;
  }

  const constrainedMaximum = calculateCenteredCrop(
    imageWidth,
    imageHeight,
    orientationSteps,
    ratio,
    rotation,
    true,
    transform,
  );
  const wasAutoManaged = areCropsApproximatelyEqual(currentPixelCrop, constrainedMaximum, 3);
  return wasAutoManaged ? (nextMaximum ?? currentPixelCrop) : currentPixelCrop;
}

export function rotateCropQuarterTurn(
  crop: Crop,
  imageWidth: number,
  imageHeight: number,
  orientationSteps: number,
  direction: 1 | -1,
): Crop {
  const { width: currentWidth, height: currentHeight } = getOrientedDimensions(
    imageWidth,
    imageHeight,
    orientationSteps,
  );
  const pixelCrop =
    crop.unit === '%'
      ? {
          unit: 'px' as const,
          x: (crop.x / 100) * currentWidth,
          y: (crop.y / 100) * currentHeight,
          width: (crop.width / 100) * currentWidth,
          height: (crop.height / 100) * currentHeight,
        }
      : { ...crop, unit: 'px' as const };

  const rotated =
    direction === 1
      ? {
          x: currentHeight - pixelCrop.y - pixelCrop.height,
          y: pixelCrop.x,
        }
      : {
          x: pixelCrop.y,
          y: currentWidth - pixelCrop.x - pixelCrop.width,
        };

  return {
    unit: 'px',
    x: Math.round(rotated.x),
    y: Math.round(rotated.y),
    width: Math.round(pixelCrop.height),
    height: Math.round(pixelCrop.width),
  };
}
