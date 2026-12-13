import { invoke } from '@tauri-apps/api/core';
import i18n from '../i18n';
import { Invokes } from '../components/ui/AppProperties';
import { message } from '../components/ui/messageApi';
import { useEditorStore } from '../store/useEditorStore';
import { useLibraryStore } from '../store/useLibraryStore';
import { globalImageCache } from '../utils/ImageLRUCache';
import { normalizeLoadedAdjustments } from '../utils/adjustments';
import {
  type AutoReceipt,
  type BatchProgress,
  loadedBatchEdits,
  processAutoBatch,
  unfinished,
} from '../utils/autoBatch';
import { debouncedSave, debouncedSetHistory, getPendingImageSave, queueBatchEdit } from './useEditorActions';

const key = 'raw-editor.autoBatch.v1';
let running = false;
interface BatchJob {
  id: string;
  paths: string[];
  total: number;
}
let pending: BatchJob | null = null;

function restoredJob(stored: unknown): BatchJob | null {
  // The first V21 build stored a plain array. Upgrade it on explicit retry.
  const candidate = Array.isArray(stored) ? { paths: stored, id: crypto.randomUUID() } : stored;
  if (!candidate || typeof candidate !== 'object' || !('id' in candidate) || !('paths' in candidate)) return null;
  const { id, paths } = candidate;
  if (typeof id !== 'string' || !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(id)) return null;
  if (!Array.isArray(paths) || !paths.length || !paths.every((path) => typeof path === 'string' && path.length))
    return null;
  const unique = [...new Set<string>(paths)];
  const total = 'total' in candidate ? candidate.total : null;
  return {
    id,
    paths: unique,
    total: typeof total === 'number' && Number.isSafeInteger(total) && total >= unique.length ? total : unique.length,
  };
}

function checkpoint(job: BatchJob | null) {
  pending = job;
  try {
    if (job) localStorage.setItem(key, JSON.stringify(job));
    else localStorage.removeItem(key);
  } catch (error) {
    // Keep retry available in this session even when persistent storage is unavailable.
    message.error({ key: key + '.storage', content: String(error) });
  }
}

async function applyPhoto(path: string, batchId: string) {
  debouncedSetHistory.flush();
  debouncedSave.flush();
  const before = useEditorStore.getState();
  const pendingSave = getPendingImageSave(path);
  if ((before.selectedImage?.path === path && before.cropEditBase) || (pendingSave && !(await pendingSave))) {
    throw new Error(i18n.t('editor.crop.syncTargetSaveFailed'));
  }
  const result = await invoke<AutoReceipt>(Invokes.ApplyAutoAdjustmentsToPaths, { paths: [path], batchId });
  if (!result.saved.includes(path)) return result;

  globalImageCache.delete(path);
  const current = () => {
    const editor = useEditorStore.getState();
    return (
      before.selectedImage?.path === path &&
      editor.selectedImage?.path === path &&
      editor.imageLoadRevision === before.imageLoadRevision &&
      editor.adjustments === before.adjustments &&
      !editor.cropEditBase &&
      !getPendingImageSave(path)
    );
  };
  if (current() || useLibraryStore.getState().libraryActivePath === path) {
    try {
      const metadata = await invoke<{ adjustments: Parameters<typeof normalizeLoadedAdjustments>[0] }>(
        Invokes.LoadMetadata,
        { path },
      );
      const normalized = normalizeLoadedAdjustments(metadata.adjustments);
      if (current()) {
        loadedBatchEdits.add(normalized);
        useEditorStore.getState().resetHistory(normalized);
      }
      const library = useLibraryStore.getState();
      if (library.libraryActivePath === path) library.setLibrary({ libraryActiveAdjustments: normalized });
    } catch (error) {
      // A refresh failure must not put a confirmed write back into the retry queue.
      message.error(String(error));
    }
  }
  return result;
}

function summary(state: BatchProgress, total: number) {
  return i18n.t('contextMenus.toasts.autoBatchProgress', {
    saved: total - state.total + state.saved,
    total,
    failed: state.failed.length,
    remaining: state.remaining.length,
  });
}

function offerRetry(job: BatchJob, state?: BatchProgress) {
  message.warning({
    key,
    duration: 0,
    content: (
      <>
        {state
          ? summary(state, job.total)
          : i18n.t('contextMenus.toasts.autoBatchPending', { total: job.paths.length })}
        {state && state.failed.length > 0 && (
          <ul className="max-h-40 overflow-y-auto break-all" tabIndex={0}>
            {state.failed.map(({ path, error }) => (
              <li key={path}>
                {path} — {error}
              </li>
            ))}
          </ul>
        )}
        <button type="button" className="ml-2 underline" onClick={() => void execute(job)}>
          {i18n.t('library.actions.retry')}
        </button>
        <button
          type="button"
          className="ml-2 underline"
          onClick={() => {
            if (running || pending !== job) return;
            checkpoint(null);
            message.destroy(key);
          }}
        >
          {i18n.t('modals.collage.close')}
        </button>
      </>
    ),
  });
}

export function offerPendingAutoBatch() {
  if (running) return;
  try {
    pending = restoredJob(JSON.parse(localStorage.getItem(key) ?? 'null'));
  } catch (error) {
    message.error(String(error));
  }
  if (pending) offerRetry(pending);
}

export async function runAutoBatch(paths: string[]) {
  if (running || !paths.length) return;
  if (pending) {
    offerRetry(pending);
    return;
  }
  const unique = [...new Set(paths)];
  await execute({ id: crypto.randomUUID(), paths: unique, total: unique.length });
}

async function execute(job: BatchJob) {
  if (running || (pending && pending !== job)) return;
  running = true;
  let stopped = false;
  try {
    const result = await processAutoBatch(
      job.paths,
      (path) => queueBatchEdit(() => applyPhoto(path, job.id)),
      () => stopped,
      (state) => {
        const paths = unfinished(state);
        checkpoint(paths.length ? { ...job, paths } : null);
        if (!state.remaining.length || stopped) return;
        message.loading({
          key,
          duration: 0,
          content: (
            <>
              {summary(state, job.total)}
              <button
                type="button"
                className="ml-2 underline"
                onClick={() => {
                  stopped = true;
                  message.loading({ key, duration: 0, content: i18n.t('contextMenus.toasts.autoBatchStopping') });
                }}
              >
                {i18n.t('contextMenus.editor.cancel')}
              </button>
            </>
          ),
        });
      },
    );
    if (pending) offerRetry(pending, result);
    else message.success({ key, content: summary(result, job.total) });
  } finally {
    running = false;
  }
}
