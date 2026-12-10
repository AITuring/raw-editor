import { useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { useContextMenu } from '../../../../context/ContextMenuContext';
import { useEditorStore } from '../../../../store/useEditorStore';
import {
  CROP_GUIDE_MODES,
  CROP_GUIDE_TRANSLATION_KEYS,
  getCropGuideOrientationCount,
  ROTATABLE_CROP_GUIDES,
  type CropGuideMode,
} from '../../../../types/crop';
import { OPTION_SEPARATOR, type Option } from '../../../ui/AppProperties';

export function useCropGuideMenu(mode: CropGuideMode, onChange?: (mode: CropGuideMode) => void) {
  const { t } = useTranslation();
  const { showContextMenu } = useContextMenu();

  return useCallback(
    (x: number, y: number, anchor: HTMLElement) => {
      if (!onChange) return;

      const focusCanvas = () =>
        document.querySelector<HTMLElement>('[data-crop-canvas]')?.focus({ preventScroll: true });
      const guideOption = (guide: CropGuideMode): Option => ({
        checked: guide === mode,
        label: t(`editor.crop.overlays.${CROP_GUIDE_TRANSLATION_KEYS[guide]}.name`),
        onClick: () => {
          onChange(guide);
          focusCanvas();
        },
      });

      const options = [...CROP_GUIDE_MODES.map(guideOption), { type: OPTION_SEPARATOR }, guideOption('none')];
      if (ROTATABLE_CROP_GUIDES.has(mode)) {
        options.push({
          label: t('editor.crop.tooltips.rotateGuide'),
          onClick: () => {
            useEditorStore.getState().setEditor((state) => ({
              cropGuideRotation: (state.cropGuideRotation + 1) % getCropGuideOrientationCount(mode),
            }));
            focusCanvas();
          },
        });
      }

      showContextMenu(x, y, options, anchor, {
        ariaLabel: t('editor.crop.tooltips.compositionOverlay'),
        compact: true,
      });
    },
    [mode, onChange, showContextMenu, t],
  );
}
