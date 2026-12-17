import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import { History, X } from 'lucide-react';
import { useProcessStore } from '../../store/useProcessStore';
import { Invokes } from '../ui/AppProperties';
import Button from '../ui/Button';
import { Status } from '../ui/ExportImportProperties';
import TaskProgress from '../ui/TaskProgress';
import ExportErrorMessage from '../ui/ExportErrorMessage';

interface ExportJob {
  id: string;
  folder: string;
  total: number;
  completed: number;
  failed: { index: number; path: string; error: string }[];
}

export default function ExportRecovery({ inline = false }: { inline?: boolean }) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDialogElement>(null);
  const [jobs, setJobs] = useState<ExportJob[]>([]);
  const [error, setError] = useState('');
  const [confirm, setConfirm] = useState('');
  const [pending, setPending] = useState(false);
  const { status, progress } = useProcessStore((s) => s.exportState);
  const setExportState = useProcessStore((s) => s.setExportState);
  const busy = status === Status.Exporting || status === Status.Cancelling;

  // The native plan outlives the view, selection, and even the process.
  useEffect(() => {
    if (busy || pending) return;
    let current = true;
    invoke<ExportJob[]>(Invokes.ListExportJobs)
      .then((list) => {
        if (!current) return;
        setJobs(list);
        if (!list.length) dialog.current?.close();
      })
      .catch((e) => {
        if (current) setError(String(e));
      });
    return () => {
      current = false;
    };
  }, [busy, pending]);

  async function run(job: ExportJob, index?: number) {
    if (pending || busy) return;
    setError('');
    setConfirm('');
    setPending(true);
    setExportState({
      status: Status.Exporting,
      progress: { current: 0, total: index == null ? job.total - job.completed : 1 },
      errorMessage: '',
    });
    try {
      await invoke(Invokes.ResumeExportJob, { id: job.id, index: index ?? null });
    } catch (e) {
      const current = useProcessStore.getState().exportState.status;
      if (current !== Status.Cancelled && current !== Status.Cancelling) {
        setError(String(e));
        setExportState({ status: Status.Error, errorMessage: String(e) });
      }
    } finally {
      setPending(false);
    }
  }

  async function discard(id: string) {
    setPending(true);
    setError('');
    try {
      await invoke(Invokes.DiscardExportJob, { id });
    } catch (e) {
      setError(String(e));
    } finally {
      setConfirm('');
      setPending(false);
    }
  }

  if (!jobs.length && !error) return null;
  return (
    <>
      <Button
        size="sm"
        variant="secondary"
        className={inline ? 'w-full' : 'fixed bottom-12 right-4 z-40 shadow-lg'}
        disabled={busy || pending}
        data-export-recovery
        onClick={() => dialog.current?.showModal()}
      >
        <History size={14} aria-hidden="true" />
        {t('export.recovery.title')} ({jobs.length})
      </Button>
      <dialog
        ref={dialog}
        aria-label={t('export.recovery.title')}
        onClose={() => {
          setConfirm('');
          setError('');
        }}
        onCancel={(event) => {
          if (busy) event.preventDefault();
        }}
        onKeyDown={(event) => event.stopPropagation()}
        className="m-auto max-w-lg w-full bg-transparent text-inherit backdrop:bg-black/50"
      >
        <div className="app-modal-surface app-modal-surface--padded space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="font-semibold">{t('export.recovery.title')}</h2>
            <button
              type="button"
              aria-label={t('export.exportDialog.close')}
              className="ui-icon-button"
              disabled={busy}
              onClick={() => dialog.current?.close()}
            >
              <X size={16} />
            </button>
          </div>
          {error && (
            <div role="alert" className="break-all text-xs text-status-error">
              <ExportErrorMessage message={error} />
            </div>
          )}
          {busy ? (
            <>
              <TaskProgress
                ariaLabel={t('export.status.exporting')}
                current={progress.current}
                total={progress.total}
                label={t('export.status.exportingProgress', { current: progress.current, total: progress.total })}
              />
              <Button
                variant="secondary"
                disabled={status === Status.Cancelling}
                onClick={() => void invoke(Invokes.CancelExport).catch((e) => setError(String(e)))}
              >
                {t('export.status.cancelExport')}
              </Button>
            </>
          ) : (
            jobs.map((job) => (
              <section key={job.id} className="space-y-2 text-sm">
                <p className="break-all">{job.folder}</p>
                <p className="text-xs opacity-80">
                  {t('export.recovery.summary', { done: job.completed, total: job.total, failed: job.failed.length })}
                </p>
                {job.failed.map((file) => (
                  <div key={file.index} className="flex items-center gap-2">
                    <div className="min-w-0 flex-1 text-xs">
                      <p title={file.path} className="truncate">
                        {file.index + 1}. {file.path.split(/[\\/]/).pop()}
                      </p>
                      <div className="break-all text-status-error">
                        <ExportErrorMessage message={file.error} />
                      </div>
                    </div>
                    <Button
                      variant="secondary"
                      size="sm"
                      data-export-retry={file.index}
                      disabled={pending}
                      onClick={() => void run(job, file.index)}
                    >
                      {t('library.actions.retry')}
                    </Button>
                  </div>
                ))}
                {confirm === job.id ? (
                  <>
                    <p>{t('export.recovery.confirm')}</p>
                    <div className="app-modal-actions">
                      <Button variant="secondary" size="sm" onClick={() => setConfirm('')}>
                        {t('modals.confirm.cancel')}
                      </Button>
                      <Button variant="destructive" size="sm" disabled={pending} onClick={() => void discard(job.id)}>
                        {t('export.recovery.discard')}
                      </Button>
                    </div>
                  </>
                ) : (
                  <div className="app-modal-actions">
                    <Button variant="ghost" size="sm" disabled={pending} onClick={() => setConfirm(job.id)}>
                      {t('export.recovery.discard')}
                    </Button>
                    <Button size="sm" data-export-resume disabled={pending} onClick={() => void run(job)}>
                      {t('export.recovery.resume')} ({job.total - job.completed})
                    </Button>
                  </div>
                )}
              </section>
            ))
          )}
        </div>
      </dialog>
    </>
  );
}
