import { invoke } from '@tauri-apps/api/core';

async function uploadBlob(name, data) {
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data);
  const res = await fetch(`/upload/${encodeURIComponent(name)}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/octet-stream' },
    body: bytes,
  });
  if (!res.ok) throw new Error(`Upload ${name} failed: ${res.status}`);
}

export async function testDesktopUx(
  { paths, exportDir, consistency, wideGamut, phase, processVersion },
  { report, sleep },
) {
  if (wideGamut) {
    const path = paths[0];
    const adj = {
      processVersion: 26,
      exposure: 0.2,
      contrast: 8,
      saturation: 25,
      temperature: 6,
    };
    const cases = [
      { format: 'jpg', bitDepth: 8, colorSpace: 'srgb', name: 'jpg-8-srgb' },
      { format: 'jpg', bitDepth: 8, colorSpace: 'display-p3', name: 'jpg-8-p3' },
      { format: 'jpg', bitDepth: 8, colorSpace: 'rec2020', name: 'jpg-8-rec2020' },
      { format: 'png', bitDepth: 8, colorSpace: 'display-p3', name: 'png-8-p3' },
      { format: 'png', bitDepth: 16, colorSpace: 'rec2020', name: 'png-16-rec2020' },
      { format: 'tiff', bitDepth: 8, colorSpace: 'srgb', name: 'tiff-8-srgb' },
      { format: 'tiff', bitDepth: 16, colorSpace: 'display-p3', name: 'tiff-16-p3' },
      { format: 'tiff', bitDepth: 16, colorSpace: 'rec2020', name: 'tiff-16-rec2020' },
      { format: 'webp', bitDepth: 8, colorSpace: 'rec2020', name: 'webp-8-rec2020' },
    ];
    for (const c of cases) {
      await invoke('export_images', {
        paths: [path],
        outputFolderOrFile: exportDir,
        outputFormat: c.format,
        baseOriginFolders: [],
        currentEditPath: path,
        currentEditAdjustments: adj,
        isExplicitFilePath: false,
        waitForCompletion: true,
        exportSettings: {
          bitDepth: c.bitDepth,
          jpegQuality: 94,
          resize: null,
          keepMetadata: true,
          stripGps: true,
          colorSpace: c.colorSpace,
          filenameTemplate: c.name,
        },
      });
    }
    await report('done', { count: cases.length });
    return;
  }
  if (consistency) {
    const path = paths[0];
    const ver = processVersion ?? 26;
    const roi = [0.25, 0.25, 0.2, 0.2];
    const recipe = {
      processVersion: ver,
      exposure: 0.45,
      contrast: 10,
      shadows: 15,
      temperature: 18,
      tint: -6,
      masks: [
        {
          id: 'mask-center-consistency',
          name: 'Center Radial',
          visible: true,
          invert: false,
          opacity: 100.0,
          adjustments: { exposure: 0.55, temperature: 12 },
          subMasks: [
            {
              id: 'sub-radial-consistency',
              type: 'radial',
              visible: true,
              mode: 'additive',
              parameters: {
                centerX: 3326.0,
                centerY: 2217.0,
                radiusX: 1400.0,
                radiusY: 1000.0,
                rotation: 0.0,
                feather: 0.4,
              },
            },
          ],
        },
      ],
    };

    const loaded = await invoke('load_image', {
      path,
      rawProfileOverride: phase === 'edit' ? { processVersion: ver } : null,
    });
    let activeAdj = recipe;
    if (phase === 'edit') {
      await invoke('save_metadata_and_update_thumbnail', { path, adjustments: recipe });
      await sleep(300);
      const saved = await invoke('load_metadata', { path });
      activeAdj = saved.adjustments;
    } else {
      const meta = await invoke('load_metadata', { path });
      activeAdj = meta.adjustments;
      if (
        activeAdj.processVersion !== ver ||
        activeAdj.exposure !== recipe.exposure ||
        activeAdj.temperature !== recipe.temperature ||
        activeAdj.tint !== recipe.tint ||
        !Array.isArray(activeAdj.masks) ||
        activeAdj.masks.length !== 1
      ) {
        throw new Error('Reopened sidecar mismatch: ' + JSON.stringify(activeAdj));
      }
    }

    const previewBytes = await invoke('apply_adjustments', {
      jsAdjustments: activeAdj,
      isInteractive: false,
      targetResolution: 1920,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    await uploadBlob(`${phase}-preview-v${ver}.jpg`, previewBytes);

    const longEdge = Math.max(loaded.width, loaded.height);
    const roiBytes = await invoke('apply_adjustments', {
      jsAdjustments: activeAdj,
      isInteractive: false,
      targetResolution: longEdge,
      renderTier: 'fullResolutionRoi',
      roi,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    await uploadBlob(`${phase}-roi-v${ver}.jpg`, roiBytes);

    await invoke('export_images', {
      paths: [path],
      outputFolderOrFile: exportDir,
      outputFormat: 'tiff',
      baseOriginFolders: [],
      currentEditPath: path,
      currentEditAdjustments: activeAdj,
      isExplicitFilePath: false,
      waitForCompletion: true,
      exportSettings: {
        bitDepth: 8,
        jpegQuality: 95,
        resize: null,
        keepMetadata: true,
        stripGps: true,
        colorSpace: 'srgb',
        filenameTemplate: `${phase}-export-v${ver}`,
      },
    });
    await report('done', { phase, version: ver, width: loaded.width, height: loaded.height });
    return;
  }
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
