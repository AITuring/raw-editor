import { useTranslation } from 'react-i18next';

const checkpointFull = '[export-checkpoint-full]Cannot save export checkpoint';

export default function ExportErrorMessage({ message }: { message: string }) {
  const { t } = useTranslation();
  if (!message.includes(checkpointFull)) return message;

  return (
    <details data-export-checkpoint-full className="break-normal">
      <summary className="cursor-pointer">{t('export.recovery.checkpointFull')}</summary>
      <p className="mt-1 max-h-32 overflow-auto break-all">{message.replaceAll('[export-checkpoint-full]', '')}</p>
    </details>
  );
}
