import { invoke } from '@tauri-apps/api/core';

export async function testDesktopUx({ paths, exportDir }, { report, sleep }) {
  const embeddedMs = [];
  for (const path of paths) {
    const t0 = performance.now();
    const bytes = await invoke('load_fast_embedded_preview', { path });
    const ms = performance.now() - t0;
    const len = bytes?.byteLength ?? bytes?.length ?? 0;
    embeddedMs.push({ path: path.split('/').pop(), ms: Number(ms.toFixed(2)), bytes: len });
  }
  await report('embedded', { samples: embeddedMs });

  // Cold full 60MP RAW load for photo 0
  const tCold0 = performance.now();
  const loaded0 = await invoke('load_image', { path: paths[0], rawProfileOverride: null });
  const coldLoadMs = Number((performance.now() - tCold0).toFixed(2));
  await report('cold-load', {
    file: paths[0].split('/').pop(),
    ms: coldLoadMs,
    width: loaded0.width,
    height: loaded0.height,
  });

  // Trigger neighbor prefetch for photos 1..3 and wait until photo 1 is cached
  await invoke('prefetch_neighbor_images', { paths: paths.slice(1) });
  const prefetchStart = performance.now();
  let cached = false;
  while (performance.now() - prefetchStart < 30000) {
    if (await invoke('is_image_cached', { path: paths[1] })) {
      cached = true;
      break;
    }
    await sleep(50);
  }
  const prefetchWaitMs = Number((performance.now() - prefetchStart).toFixed(2));

  // Switch to prefetched photo 1
  const tWarm0 = performance.now();
  const loaded1 = await invoke('load_image', { path: paths[1], rawProfileOverride: null });
  const prefetchedLoadMs = Number((performance.now() - tWarm0).toFixed(2));
  await report('prefetched-load', {
    file: paths[1].split('/').pop(),
    cached,
    prefetchWaitMs,
    ms: prefetchedLoadMs,
    width: loaded1.width,
    height: loaded1.height,
  });

  // Slider drag benchmark: 20 rapid interactive frames on 60MP RAW
  const baseAdj = {
    processVersion: 26,
    exposure: 0.0,
    contrast: 8,
    shadows: 12,
    highlights: -10,
    temperature: 0,
    tint: 0,
  };
  // Warm up GPU processor once
  await invoke('apply_adjustments', {
    jsAdjustments: baseAdj,
    isInteractive: true,
    targetResolution: 1280,
    renderTier: 'rapidPreview',
    roi: null,
    computeWaveform: false,
    activeWaveformChannel: null,
    preferNativeDisplay: false,
  });

  const rapidMs = [];
  for (let i = 0; i < 20; i++) {
    const adj = {
      ...baseAdj,
      exposure: Number((-0.5 + i * 0.06).toFixed(2)),
      temperature: -10 + i,
    };
    const t0 = performance.now();
    await invoke('apply_adjustments', {
      jsAdjustments: adj,
      isInteractive: true,
      targetResolution: 1280,
      renderTier: 'rapidPreview',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    rapidMs.push(Number((performance.now() - t0).toFixed(2)));
  }
  await report('slider-rapid', { samplesMs: rapidMs });

  // Settled half-resolution edit frames (1920px)
  const settledMs = [];
  for (let i = 0; i < 8; i++) {
    const adj = {
      ...baseAdj,
      exposure: Number((0.1 + i * 0.05).toFixed(2)),
      contrast: 10 + i,
    };
    const t0 = performance.now();
    await invoke('apply_adjustments', {
      jsAdjustments: adj,
      isInteractive: false,
      targetResolution: 1920,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    settledMs.push(Number((performance.now() - t0).toFixed(2)));
  }
  await report('slider-settled', { samplesMs: settledMs });

  // 100% ROI zoom & pan at full 60MP source resolution
  const sourceLongEdge = Math.max(loaded1.width, loaded1.height);
  const rois = [
    [0.2, 0.2, 0.18, 0.18],
    [0.35, 0.25, 0.18, 0.18],
    [0.5, 0.35, 0.18, 0.18],
    [0.45, 0.55, 0.18, 0.18],
    [0.25, 0.5, 0.18, 0.18],
  ];
  const roiMs = [];
  const finalAdj = { ...baseAdj, exposure: 0.35, contrast: 14, temperature: 6 };
  for (const roi of rois) {
    const t0 = performance.now();
    await invoke('apply_adjustments', {
      jsAdjustments: finalAdj,
      isInteractive: false,
      targetResolution: sourceLongEdge,
      renderTier: 'fullResolutionRoi',
      roi,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    roiMs.push(Number((performance.now() - t0).toFixed(2)));
  }
  await report('roi-100', { sourceLongEdge, samplesMs: roiMs });

  // Full-resolution 60MP export
  const tExp0 = performance.now();
  await invoke('export_images', {
    paths: [paths[1]],
    outputFolderOrFile: exportDir,
    outputFormat: 'jpg',
    baseOriginFolders: [],
    currentEditPath: paths[1],
    currentEditAdjustments: finalAdj,
    isExplicitFilePath: false,
    waitForCompletion: true,
    exportSettings: {
      bitDepth: 8,
      jpegQuality: 91,
      resize: null,
      keepMetadata: true,
      stripGps: true,
      colorSpace: 'srgb',
      filenameTemplate: '{original_filename}',
    },
  });
  const exportMs = Number((performance.now() - tExp0).toFixed(2));
  await report('export-60mp', { ms: exportMs });
  await report('done', { ms: exportMs });
}
