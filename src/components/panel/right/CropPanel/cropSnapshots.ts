import { Adjustments, INITIAL_ADJUSTMENTS } from '../../../../utils/adjustments';

const CROP_RESET_KEYS = [
  'aspectRatio',
  'constrainCrop',
  'crop',
  'flipHorizontal',
  'flipVertical',
  'orientationSteps',
  'rotation',
  'transformProjection',
  'transformVertical',
  'transformHorizontal',
  'transformRotate',
  'transformAspect',
  'transformScale',
  'transformXOffset',
  'transformYOffset',
] as const satisfies ReadonlyArray<keyof Adjustments>;

type CropResetSnapshot = Pick<Adjustments, (typeof CROP_RESET_KEYS)[number]>;

export function createCropResetSnapshot(originalAspectRatio: number | null): CropResetSnapshot {
  return {
    ...(Object.fromEntries(CROP_RESET_KEYS.map((key) => [key, INITIAL_ADJUSTMENTS[key]])) as CropResetSnapshot),
    aspectRatio: originalAspectRatio,
  };
}
