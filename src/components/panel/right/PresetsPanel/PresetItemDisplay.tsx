import { useState, useEffect, useCallback, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Loader2, Layers, Crop, Wrench, ImageOff } from 'lucide-react';
import Text from '../../../ui/Text';
import { TextColors, TextWeights } from '../../../../types/typography';
import { ADJUSTMENT_GROUPS } from '../../../../utils/adjustments';
import { Preset } from '../../../ui/AppProperties';

interface PresetItemDisplayProps {
  isGeneratingPreviews: boolean;
  preset: Preset;
  previewUrl?: string | null;
  onApply?(): void;
  isActive?: boolean;
}

interface ImageLayer {
  id: string;
  url: string;
  opacity: number;
}

function PreviewImage({ src, alt }: { src: string; alt: string }) {
  const [layers, setLayers] = useState<ImageLayer[]>([]);

  useEffect(() => {
    if (!src) {
      setLayers([]);
      return;
    }

    setLayers((prev) => {
      if (prev.some((l) => l.id === src)) return prev;

      return [...prev, { id: src, url: src, opacity: 0 }];
    });
  }, [src]);

  useEffect(() => {
    const layerToFadeIn = layers.find((l) => l.opacity === 0);
    if (layerToFadeIn) {
      const frame = requestAnimationFrame(() => {
        setLayers((prev) => prev.map((l) => (l.id === layerToFadeIn.id ? { ...l, opacity: 1 } : l)));
      });
      return () => cancelAnimationFrame(frame);
    }
  }, [layers]);

  const handleTransitionEnd = useCallback((finishedId: string) => {
    setLayers((prev) => {
      const finishedIndex = prev.findIndex((l) => l.id === finishedId);
      if (finishedIndex < 0 || prev.length <= 1) return prev;
      return prev.slice(finishedIndex);
    });
  }, []);

  return (
    <span className="absolute inset-0 w-full h-full overflow-hidden rounded-md">
      {layers.map((layer) => (
        <span
          key={layer.id}
          className="absolute inset-0 w-full h-full"
          style={{
            opacity: layer.opacity,
            transition: 'opacity 300ms ease-in-out',
          }}
          onTransitionEnd={() => handleTransitionEnd(layer.id)}
        >
          <img src={layer.url} alt={alt} className="w-full h-full object-cover rounded-md pointer-events-none" />
        </span>
      ))}
    </span>
  );
}

export function PresetItemDisplay({
  preset,
  previewUrl,
  isGeneratingPreviews,
  onApply,
  isActive,
}: PresetItemDisplayProps) {
  const { t } = useTranslation();
  const geometryKeys = ADJUSTMENT_GROUPS.geometry.flatMap((g) => g.keys);

  const supportsMasks = preset.includeMasks ?? (preset.adjustments?.masks && preset.adjustments.masks.length > 0);
  const supportsGeometry =
    preset.includeCropTransform ?? geometryKeys.some((key) => preset.adjustments?.[key] !== undefined);
  const isTool = preset.presetType === 'tool';
  const isPreviewUnavailable = previewUrl === null || (!previewUrl && !isGeneratingPreviews);
  const previewUnavailableLabel = isPreviewUnavailable ? t('library.items.thumbnailError') : undefined;
  const tooltipContent = useMemo(() => {
    const features = [];
    if (supportsMasks) features.push(t('editor.presets.supports.masks'));
    if (supportsGeometry) features.push(t('editor.presets.supports.cropTransform'));

    if (features.length === 0) return undefined;
    return t('editor.presets.supports.label', { features: features.join(' + ') });
  }, [supportsMasks, supportsGeometry, t]);

  const Row = onApply ? 'button' : 'div';
  return (
    <Row
      aria-description={onApply ? previewUnavailableLabel : undefined}
      aria-label={onApply ? preset.name : undefined}
      aria-pressed={onApply ? Boolean(isActive) : undefined}
      className={`develop-preset-row${isActive ? ' is-active' : ''}`}
      onClick={onApply}
      type={onApply ? 'button' : undefined}
    >
      <span className="develop-preset-thumbnail" data-tooltip={previewUnavailableLabel ?? tooltipContent}>
        {previewUrl ? (
          <PreviewImage src={previewUrl} alt="" />
        ) : previewUrl === undefined && isGeneratingPreviews ? (
          <Loader2 aria-hidden="true" size={15} className="animate-spin text-status-info" />
        ) : (
          <ImageOff aria-label={t('library.items.thumbnailError')} size={15} className="text-text-secondary" />
        )}
      </span>
      <Text as="span" color={TextColors.primary} weight={TextWeights.medium} className="min-w-0 flex-1 truncate text-left">
        {preset.name}
      </Text>
      {(isTool || supportsMasks || supportsGeometry) && (
        <span className="develop-preset-attributes" data-tooltip={tooltipContent ?? t('editor.presets.types.tool')}>
          {isTool && <Wrench size={12} aria-label={t('editor.presets.types.tool')} />}
          {supportsMasks && <Layers size={12} aria-label={t('editor.presets.supports.masks')} />}
          {supportsGeometry && <Crop size={12} aria-label={t('editor.presets.supports.cropTransform')} />}
        </span>
      )}
    </Row>
  );
}
