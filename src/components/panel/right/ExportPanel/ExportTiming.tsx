import { useTranslation } from 'react-i18next';
import type { ExportState } from '../../../ui/ExportImportProperties';

export function ExportTiming({ progress }: Pick<ExportState, 'progress'>) {
  const { t, i18n } = useTranslation();
  const { profile, elapsedMs, success } = progress;
  if (!success || !profile || profile.cacheHit || profile.stagesUs.rawRead == null || elapsedMs == null) return null;

  const us = profile.stagesUs;
  const rows = [
    [t('export.status.timing.read'), (us.sourceOpen ?? 0) + profile.stagesUs.rawRead],
    ['Bayer', us.bayer],
    [
      t('export.status.timing.denoise'),
      (us.bayerDenoise ?? 0) + (us.rgbDenoise ?? 0) + (us.chroma ?? 0) + (us.luma ?? 0) + (us.detail ?? 0),
    ],
    [t('export.status.timing.prepare'), us.gpuPrepare],
    [t('export.status.timing.render'), us.gpuRender],
    [t('export.status.timing.output'), (us.output ?? 0) + (us.outputWait ?? 0)],
    [t('export.status.timing.other'), (us.color ?? 0) + (us.other ?? 0)],
  ] as const;
  const duration = new Intl.NumberFormat(i18n.language, {
    style: 'unit',
    unit: 'millisecond',
    maximumFractionDigits: 0,
  });
  return (
    <details className="text-xs text-text-secondary tabular-nums">
      <summary className="cursor-pointer">
        {t('export.status.timing.last')} · {profile.iso ? `ISO ${profile.iso} · ` : ''}
        {duration.format(elapsedMs)}
      </summary>
      <dl className="mt-1 max-h-32 overflow-auto">
        {rows.map(
          ([label, time]) =>
            time != null && (
              <div className="flex justify-between gap-2" key={label}>
                <dt>{label}</dt>
                <dd className="shrink-0">{duration.format(time / 1000)}</dd>
              </div>
            ),
        )}
      </dl>
    </details>
  );
}
