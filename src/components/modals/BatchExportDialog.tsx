import { useEffect, type ComponentProps } from 'react';
import { X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import ExportPanel from '../panel/right/ExportPanel';
import { Status } from '../ui/ExportImportProperties';

type BatchExportDialogProps = ComponentProps<typeof ExportPanel> & { onClose: () => void };

export default function BatchExportDialog(props: BatchExportDialogProps) {
  const { t } = useTranslation();
  const { exportState, onClose } = props;
  const busy = exportState.status === Status.Exporting || exportState.status === Status.Cancelling;

  useEffect(() => {
    if (busy) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', escape);
    return () => window.removeEventListener('keydown', escape);
  }, [busy, onClose]);

  return (
    <div className="app-modal-backdrop" onClick={busy ? undefined : onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t('export.title')}
        className="app-modal-surface app-modal-surface--structured batch-export-dialog relative h-[85dvh] max-w-md"
        onClick={(event) => event.stopPropagation()}
      >
        <button
          type="button"
          aria-label={t('export.exportDialog.close')}
          className="ui-icon-button library-context-close disabled:opacity-40"
          disabled={busy}
          onClick={onClose}
        >
          <X aria-hidden="true" size={16} />
        </button>
        <ExportPanel {...props} />
      </div>
    </div>
  );
}
