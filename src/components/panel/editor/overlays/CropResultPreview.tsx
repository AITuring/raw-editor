import type { Crop } from 'react-image-crop';
import { getOrientedDimensions, resolveCropPixelRect } from '../../../../utils/cropUtils';

interface CropResultPreviewProps {
  crop: Crop | null;
  imageHeight: number;
  imageWidth: number;
  label: string;
  orientation: number;
  rotation: number;
  src: string;
  viewportHeight: number;
  viewportWidth: number;
}

export default function CropResultPreview({
  crop,
  imageHeight,
  imageWidth,
  label,
  orientation,
  rotation,
  src,
  viewportHeight,
  viewportWidth,
}: CropResultPreviewProps) {
  const image = getOrientedDimensions(imageWidth, imageHeight, orientation);
  const rect = resolveCropPixelRect(imageWidth, imageHeight, orientation, crop);
  const margin = Math.min(24, viewportWidth * 0.06, viewportHeight * 0.06);
  const scale = Math.min((viewportWidth - 2 * margin) / rect.width, (viewportHeight - 2 * margin) / rect.height);

  return (
    <div className="absolute inset-0 z-10 grid place-items-center bg-bg-secondary" data-crop-result-preview>
      <div
        className="crop-preview-canvas relative overflow-hidden"
        style={{ width: rect.width * scale, height: rect.height * scale }}
      >
        <img
          alt={label}
          className="absolute max-w-none object-contain"
          draggable={false}
          src={src}
          style={{
            left: -rect.x * scale,
            top: -rect.y * scale,
            width: image.width * scale,
            height: image.height * scale,
            transform: `rotate(${rotation}deg)`,
          }}
        />
      </div>
    </div>
  );
}
