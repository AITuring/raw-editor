import type { PixelCrop } from 'react-image-crop';
import type { Adjustments } from '../../utils/adjustments';
import { getOrientedDimensions, isCropWithinBounds, resolveCropPixelRect } from '../../utils/cropUtils';

export interface ExportCropEdges {
  currentCrop: PixelCrop;
  trimmedCrop: PixelCrop | null;
}

export function getExportCropEdges(
  imageWidth: number,
  imageHeight: number,
  adjustments: Adjustments,
): ExportCropEdges | null {
  if (imageWidth <= 0 || imageHeight <= 0) return null;

  const orientationSteps = adjustments.orientationSteps ?? 0;
  const { width, height } = getOrientedDimensions(imageWidth, imageHeight, orientationSteps);
  const currentCrop = resolveCropPixelRect(imageWidth, imageHeight, orientationSteps, adjustments.crop);
  const isCovered = (crop: PixelCrop) =>
    isCropWithinBounds(crop, width, height, adjustments.rotation ?? 0, true, adjustments);
  if (isCovered(currentCrop)) return null;

  const aspectRatio = adjustments.aspectRatio;
  const ratio = aspectRatio && aspectRatio > 0 ? aspectRatio : currentCrop.width / currentCrop.height;
  const fitWidth = Math.min(currentCrop.width, currentCrop.height * ratio);
  const fitHeight = fitWidth / ratio;

  // Stay inside the chosen frame and preserve its centre. If the centre has no
  // coverage, leave the framing alone and let the user choose transparent output.
  let lower = 0;
  let upper = 1;
  let trimmedCrop: PixelCrop | null = null;
  for (let i = 0; i < 20; i += 1) {
    const scale = (lower + upper) / 2;
    const cropWidth = Math.floor(fitWidth * scale);
    const cropHeight = Math.floor(fitHeight * scale);
    if (cropWidth < 1 || cropHeight < 1) break;

    const candidate: PixelCrop = {
      unit: 'px',
      x: currentCrop.x + Math.floor((currentCrop.width - cropWidth) / 2),
      y: currentCrop.y + Math.floor((currentCrop.height - cropHeight) / 2),
      width: cropWidth,
      height: cropHeight,
    };
    if (isCovered(candidate)) {
      trimmedCrop = candidate;
      lower = scale;
    } else {
      upper = scale;
    }
  }

  return { currentCrop, trimmedCrop };
}
