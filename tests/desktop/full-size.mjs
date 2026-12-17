import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import i18n from '../../src/i18n';

export async function testFullSize(
  { paths, fullSize, phase, interruptAfter = 1, format = 'jpg', bitDepth = 8 },
  { report, waitFor, sleep },
) {
  let progressReports = Promise.resolve();
  let resumedCount = 0;
  await listen('batch-export-progress', ({ payload }) => {
    if (phase === 'cancel' && payload.path && payload.current === 1) void invoke('cancel_export');
    if (!payload.path) return;
    if (phase === 'resume') resumedCount++;
    // Two conflicts can be reported in the same tick. Preserve native order
    // across HTTP requests handled on different server threads.
    progressReports = progressReports.then(() =>
      report('progress', {
        current: payload.current,
        total: payload.total,
        worker: payload.worker,
        index: payload.index,
        profile: payload.profile,
        success: payload.success,
        decodeMs: payload.decodeMs,
        elapsedMs: payload.elapsedMs,
      }),
    );
  });
  if (phase === 'offline') {
    const [job] = await invoke('list_export_jobs');
    const error = await invoke('resume_export_job', { id: job.id, index: null }).catch(String);
    if (!error?.includes('Export directory was replaced')) throw Error('Wrong target accepted: ' + error);
    await report('blocked', { error });
    return;
  }
  if (phase === 'resume' || phase === 'restored' || phase === 'checkpoint-full') {
    const jobs = () => invoke('list_export_jobs');
    const click = async (selector) =>
      (await waitFor(() => document.querySelector(selector + ':not(:disabled)'))).click();
    const [job] = await jobs();
    if (phase === 'checkpoint-full') {
      if (job.completed !== 1 || job.total !== paths.length) throw Error(JSON.stringify(job));
      await click('[data-export-recovery]');
      await click('[data-export-resume]');
      const details = await waitFor(() =>
        document.querySelector('dialog[open] [role="alert"] [data-export-checkpoint-full]'),
      );
      const summary = details.querySelector('summary');
      if (details.open || summary.textContent !== i18n.t('export.recovery.checkpointFull'))
        throw Error('Missing localized checkpoint warning');
      summary.click();
      const error = details.querySelector('p').textContent;
      if (
        !details.open ||
        !['Export paused', 'Cannot save export checkpoint', 'os error 28'].every((part) => error.includes(part))
      )
        throw Error('Expected checkpoint ENOSPC: ' + error);
      const [paused] = await jobs();
      if (paused?.id !== job.id || paused.total !== job.total) throw Error('Lost original job');
      await progressReports;
      await report('paused', {
        warning: summary.textContent,
        error,
        completed: paused.completed,
        failed: paused.failed.length,
      });
      return;
    }
    if (phase === 'restored') {
      await report('restored', { completed: job.completed, failed: job.failed.length });
      await click('[data-export-recovery]');
      await click('[data-export-resume]');
      await waitFor(() => !document.querySelector('[data-export-recovery]'), 240000);
      if ((await jobs()).length) throw Error('job still listed');
      await progressReports;
      await report('done', { ms: null });
      return;
    }
    const n = paths.length;
    const first = n - 2;
    const second = n - 1;
    const retry = (index) => `[data-export-retry="${index}"]`;
    if (job.completed !== interruptAfter || job.total !== n) throw Error(JSON.stringify(job));
    await report('offered', { completed: job.completed });
    await click('[data-export-recovery]');
    const start = performance.now();
    await click('[data-export-resume]');
    // Wait for the native terminal event and for React to display both errors.
    await waitFor(
      () =>
        resumedCount === n - interruptAfter &&
        document.querySelectorAll('[data-export-retry]:not(:disabled)').length === 2,
      1080000, // Full-resolution range masks can exceed 10 minutes on 50 RAWs.
    );
    await progressReports;
    const [partial] = await jobs();
    if (partial.completed !== first || partial.failed.map((f) => f.index).join(',') !== [first, second].join(','))
      throw Error(JSON.stringify(partial));
    await report('fix', { completed: partial.completed, failed: partial.failed.length });
    while (!(await (await fetch('/case.json', { cache: 'no-store' })).json()).ready) await sleep(100);
    await click(retry(first));
    await waitFor(
      () => !document.querySelector(retry(first)) && document.querySelector(retry(second) + ':not(:disabled)'),
    );
    const [retried] = await jobs();
    if (retried.completed !== second || retried.failed.length !== 1 || retried.failed[0].index !== second)
      throw Error(JSON.stringify(retried));
    await report('retried', { completed: retried.completed });
    await click(retry(second));
    await waitFor(() => !document.querySelector('[data-export-recovery]'));
    if ((await jobs()).length) throw Error('finished job still listed');
    await progressReports;
    await report('done', { ms: Math.round(performance.now() - start) });
    return;
  }
  await invoke('read_exif_for_paths', { paths });
  await report('begin', { count: paths.length });
  const start = performance.now();
  const exportTask = invoke('export_images', {
    paths,
    outputFolderOrFile: fullSize,
    outputFormat: format,
    baseOriginFolders: [],
    currentEditPath: null,
    currentEditAdjustments: null,
    isExplicitFilePath: false,
    waitForCompletion: true,
    exportSettings: {
      bitDepth,
      jpegQuality: 91,
      resize: null,
      keepMetadata: true,
      stripGps: true,
      colorSpace: 'srgb',
      filenameTemplate: '{sequence}-{original_filename}',
    },
  });
  if (phase === 'full-disk') {
    const outcome = await exportTask.catch(String);
    const [job] = await invoke('list_export_jobs');
    if (
      !outcome?.includes('Export paused') ||
      outcome.includes('[export-checkpoint-full]') ||
      job.completed !== 0 ||
      !job.failed.length ||
      job.failed.length > 2 ||
      !job.failed.every((f) => f.error.includes('os error 28'))
    )
      throw Error(JSON.stringify({ outcome, job }));
    await report('paused', { error: outcome, failed: job.failed.length });
    return;
  }
  if (phase === 'cancel') {
    const outcome = await exportTask.catch(String);
    if (outcome !== 'Export cancelled') throw Error(String(outcome));
    const [job] = await invoke('list_export_jobs');
    if (job.completed !== 1 || job.failed.length) throw Error(JSON.stringify(job));
    await report('cancelled', { remaining: job.total - job.completed });
    await invoke('discard_export_job', { id: job.id });
    if ((await invoke('list_export_jobs')).length) throw Error('discarded job still listed');
  } else await exportTask;
  const ms = Math.round(performance.now() - start);
  await progressReports;
  await report('done', { ms });
}
