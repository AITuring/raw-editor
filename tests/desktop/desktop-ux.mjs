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
  { paths, exportDir, libraryRoot, consistency, wideGamut, trackA, arch2, trackB, phase, processVersion },
  { report, sleep },
) {
  if (arch2) {
    const path = paths[0];
    const adj = {
      processVersion: 26,
      exposure: 0.35,
      contrast: 12,
      highlights: -20,
      shadows: 18,
      temperature: 8,
      tint: -4,
      vibrance: 15,
      saturation: 10,
      masks: [
        {
          id: 'arch2-radial',
          name: 'Center Lift',
          visible: true,
          invert: false,
          opacity: 85,
          adjustments: { exposure: 0.3, contrast: 8 },
          subMasks: [
            {
              id: 'arch2-sub-radial',
              type: 'radial',
              visible: true,
              mode: 'additive',
              parameters: {
                centerX: 3000,
                centerY: 2000,
                radiusX: 1600,
                radiusY: 1100,
                rotation: 10,
                feather: 0.5,
              },
            },
          ],
        },
        {
          id: 'arch2-lum',
          name: 'Shadow Warmth',
          visible: true,
          invert: false,
          opacity: 90,
          adjustments: { shadows: 20, temperature: 12 },
          subMasks: [
            {
              id: 'arch2-sub-lum',
              type: 'luminance',
              visible: true,
              mode: 'additive',
              parameters: {
                targetX: 2500,
                targetY: 1800,
                tolerance: 30,
                feather: 40,
              },
            },
          ],
        },
      ],
    };
    await invoke('save_metadata_and_update_thumbnail', { path, adjustments: adj });
    await invoke('export_images', {
      paths: [path],
      outputFolderOrFile: `${exportDir}/gui-export.tiff`,
      outputFormat: 'tiff',
      baseOriginFolders: [],
      currentEditPath: null,
      currentEditAdjustments: null,
      isExplicitFilePath: true,
      waitForCompletion: true,
      exportSettings: {
        bitDepth: 16,
        jpegQuality: 95,
        resize: null,
        keepMetadata: false,
        stripGps: false,
        embedColorProfile: true,
        colorSpace: 'display-p3',
        filenameTemplate: null,
      },
    });
    await invoke('export_images', {
      paths: [path],
      outputFolderOrFile: `${exportDir}/gui-export.jpg`,
      outputFormat: 'jpg',
      baseOriginFolders: [],
      currentEditPath: null,
      currentEditAdjustments: null,
      isExplicitFilePath: true,
      waitForCompletion: true,
      exportSettings: {
        bitDepth: 8,
        jpegQuality: 95,
        resize: null,
        keepMetadata: false,
        stripGps: false,
        embedColorProfile: true,
        colorSpace: 'srgb',
        filenameTemplate: null,
      },
    });
    await report('done', { phase: 'arch2-gui' });
    return;
  }
  if (trackB) {
    const path = paths[0];
    const baseAdj = { processVersion: 26, exposure: 0.15, contrast: 6 };
    const makeMasks = (invertFlags) => [
      {
        id: 'tb-brush',
        name: 'Brush Stroke',
        visible: true,
        invert: false,
        opacity: 90,
        adjustments: { exposure: 0.5, temperature: 14 },
        subMasks: [
          {
            id: 'tb-sub-brush',
            type: 'brush',
            visible: true,
            mode: 'additive',
            parameters: {
              lines: [
                {
                  tool: 'brush',
                  brushSize: 420,
                  feather: 0.45,
                  flow: 80,
                  points: [
                    { x: 1200, y: 1200 },
                    { x: 2600, y: 1800 },
                    { x: 3600, y: 1400 },
                  ],
                },
                {
                  tool: 'eraser',
                  brushSize: 180,
                  feather: 0.5,
                  flow: 100,
                  points: [
                    { x: 2200, y: 1500 },
                    { x: 2500, y: 1700 },
                  ],
                },
              ],
            },
          },
        ],
      },
      {
        id: 'tb-linear',
        name: 'Top Sky Linear',
        visible: true,
        invert: false,
        opacity: 85,
        adjustments: { exposure: -0.45, highlights: -25 },
        subMasks: [
          {
            id: 'tb-sub-linear',
            type: 'linear',
            visible: true,
            mode: 'additive',
            parameters: {
              startX: 3500,
              startY: 200,
              endX: 3500,
              endY: 2200,
              range: 800,
            },
          },
        ],
      },
      {
        id: 'tb-radial',
        name: 'Subject Radial',
        visible: true,
        invert: invertFlags.radial,
        opacity: 85,
        adjustments: { exposure: 0.35, contrast: 12 },
        subMasks: [
          {
            id: 'tb-sub-radial',
            type: 'radial',
            visible: true,
            mode: 'additive',
            parameters: {
              centerX: 3500,
              centerY: 2300,
              radiusX: 1600,
              radiusY: 1200,
              rotation: 15,
              feather: 0.5,
            },
          },
        ],
      },
      {
        id: 'tb-lum',
        name: 'Luminance Range',
        visible: true,
        invert: invertFlags.lum,
        opacity: 80,
        adjustments: { shadows: 24, saturation: 12 },
        subMasks: [
          {
            id: 'tb-sub-lum',
            type: 'luminance',
            visible: true,
            mode: 'additive',
            parameters: {
              targetX: 2500,
              targetY: 1800,
              tolerance: 30,
              feather: 40,
            },
          },
        ],
      },
      {
        id: 'tb-color',
        name: 'Color Range',
        visible: true,
        invert: invertFlags.color,
        opacity: 75,
        adjustments: { saturation: 22, tint: -10 },
        subMasks: [
          {
            id: 'tb-sub-color',
            type: 'color',
            visible: true,
            mode: 'additive',
            parameters: {
              targetX: 2400,
              targetY: 2000,
              tolerance: 35,
              feather: 30,
            },
          },
        ],
      },
    ];
    const normalAdj = { ...baseAdj, masks: makeMasks({ radial: false, lum: false, color: false }) };
    const noLumAdj = { ...baseAdj, masks: normalAdj.masks.filter((mask) => mask.id !== 'tb-lum') };
    const invertedAdj = { ...baseAdj, masks: makeMasks({ radial: true, lum: true, color: true }) };

    // Removing only luminance must change both the preview and the export.
    await invoke('load_image', { path, rawProfileOverride: { processVersion: 26 } });
    const renderPreview = (jsAdjustments) =>
      invoke('apply_adjustments', {
        jsAdjustments,
        isInteractive: false,
        targetResolution: 1280,
        renderTier: 'halfResolutionEdit',
        roi: null,
        computeWaveform: false,
        activeWaveformChannel: null,
        preferNativeDisplay: false,
      });
    const prevBase = await renderPreview(baseAdj);
    const prevNormal = await renderPreview(normalAdj);
    const prevInverted = await renderPreview(invertedAdj);
    await uploadBlob('tb-preview-base.jpg', prevBase);
    await uploadBlob('tb-preview-normal.jpg', prevNormal);
    await uploadBlob('tb-preview-inverted.jpg', prevInverted);
    await uploadBlob('tb-preview-no-lum.jpg', await renderPreview(noLumAdj));

    for (const [name, adj] of [
      ['tb-base.tiff', baseAdj],
      ['tb-normal.tiff', normalAdj],
      ['tb-no-lum.tiff', noLumAdj],
      ['tb-inverted.tiff', invertedAdj],
    ]) {
      await invoke('export_images', {
        paths: [path],
        outputFolderOrFile: `${exportDir}/${name}`,
        outputFormat: 'tiff',
        baseOriginFolders: [],
        currentEditPath: path,
        currentEditAdjustments: adj,
        isExplicitFilePath: true,
        waitForCompletion: true,
        exportSettings: {
          bitDepth: 8,
          jpegQuality: 95,
          resize: null,
          keepMetadata: false,
          stripGps: false,
          embedColorProfile: true,
          colorSpace: 'srgb',
          filenameTemplate: null,
        },
      });
    }
    await report('done', { phase: 'track-b' });
    return;
  }
  if (trackA) {
    if (phase === 'setup') {
      const settings = await invoke('load_settings');
      await invoke('save_settings', {
        settings: { ...settings, enableXmpSync: true, createXmpIfMissing: true },
      });

      const listed = await invoke('list_images_recursive', { path: libraryRoot });
      if (listed.length !== 5) {
        throw new Error(`Expected 5 images in multi-level library, got ${listed.length}`);
      }
      const listedPaths = listed.map((i) => i.path).sort();
      const exif = await invoke('read_exif_for_paths', { paths: listedPaths });
      await invoke('update_thumbnail_queue', { paths: listedPaths });
      await sleep(600);

      // Assign ratings (5, 4, 3, 2, 1) and color labels
      const ratings = [5, 4, 3, 2, 1];
      const colors = ['red', 'red', 'blue', 'green', null];
      for (let i = 0; i < listedPaths.length; i++) {
        await invoke('set_rating_for_paths', { paths: [listedPaths[i]], rating: ratings[i] });
        await invoke('set_color_label_for_paths', { paths: [listedPaths[i]], color: colors[i] });
      }

      // Virtual Copy isolation: edit primary and virtual copy independently
      const primary = listedPaths.find((p) => p.endsWith('.ARW')) ?? listedPaths[0];
      const vcPath = await invoke('create_virtual_copy', {
        sourceVirtualPath: primary,
        targetAlbumId: null,
      });
      const primaryAdj = { processVersion: 26, exposure: 0.4, temperature: 10, contrast: 5 };
      const vcAdj = { processVersion: 26, exposure: -0.8, temperature: -20, contrast: 30 };
      await invoke('save_metadata_and_update_thumbnail', { path: primary, adjustments: primaryAdj });
      await invoke('save_metadata_and_update_thumbnail', { path: vcPath, adjustments: vcAdj });
      await sleep(400);

      const pMeta = await invoke('load_metadata', { path: primary });
      const vMeta = await invoke('load_metadata', { path: vcPath });
      if (pMeta.adjustments.exposure !== 0.4 || vMeta.adjustments.exposure !== -0.8) {
        throw new Error(`Virtual copy isolation failed: ${JSON.stringify({ pMeta, vMeta })}`);
      }

      // SQLite WAL catalog: record branched revisions on main & bw-alt
      const r1 = await invoke('catalog_record_revision', {
        assetPath: primary,
        branchName: 'main',
        label: 'Initial develop',
        adjustmentsJson: JSON.stringify(primaryAdj),
      });
      const r2 = await invoke('catalog_record_revision', {
        assetPath: primary,
        branchName: 'bw-alt',
        label: 'Monochrome look',
        adjustmentsJson: JSON.stringify({ ...primaryAdj, saturation: -100 }),
      });
      const stats = await invoke('catalog_stats');
      if (String(stats.journalMode).toLowerCase() !== 'wal') {
        throw new Error(`Expected WAL mode, got ${JSON.stringify(stats)}`);
      }
      await report('done', {
        phase,
        listedCount: listed.length,
        exifCount: Object.keys(exif).length,
        primary,
        vcPath,
        revIds: [r1, r2],
        journalMode: stats.journalMode,
      });
      return;
    }

    // phase === 'verify' (after cold restart of the desktop binary)
    const listed = await invoke('list_images_recursive', { path: libraryRoot });
    // 5 originals + 1 virtual copy = 6 entries
    if (listed.length !== 6) {
      throw new Error(`Expected 6 entries after restart (5 + 1 VC), got ${listed.length}`);
    }
    const fiveStarRed = listed.filter((i) => i.rating >= 4 && i.tags?.includes('color:red'));
    if (fiveStarRed.length !== 2) {
      throw new Error(`Rating+color filter mismatch after restart: ${JSON.stringify(listed)}`);
    }
    const primaryItem = listed.find((i) => !i.is_virtual_copy && i.is_edited);
    const vcItem = listed.find((i) => i.is_virtual_copy);
    if (!primaryItem || !vcItem) {
      throw new Error('Missing primary or virtual copy after restart');
    }
    const pMeta = await invoke('load_metadata', { path: primaryItem.path });
    const vMeta = await invoke('load_metadata', { path: vcItem.path });
    if (
      pMeta.adjustments.exposure !== 0.4 ||
      pMeta.adjustments.temperature !== 10 ||
      vMeta.adjustments.exposure !== -0.8 ||
      vMeta.adjustments.temperature !== -20 ||
      vMeta.adjustments.contrast !== 30
    ) {
      throw new Error(`Sidecar/VC persistence mismatch after restart: ${JSON.stringify({ pMeta, vMeta })}`);
    }
    const stats = await invoke('catalog_stats');
    const mainRevs = await invoke('catalog_list_revisions', {
      assetPath: primaryItem.path,
      branchName: 'main',
      limit: 10,
    });
    const bwRevs = await invoke('catalog_list_revisions', {
      assetPath: primaryItem.path,
      branchName: 'bw-alt',
      limit: 10,
    });
    const hasMainRev = mainRevs.some((r) => r.label === 'Initial develop');
    const hasBwRev = bwRevs.some((r) => r.label === 'Monochrome look');
    if (String(stats.journalMode).toLowerCase() !== 'wal' || !hasMainRev || !hasBwRev) {
      throw new Error(`Catalog WAL persistence mismatch: ${JSON.stringify({ stats, mainRevs, bwRevs })}`);
    }
    await report('done', {
      phase,
      listedAfterRestart: listed.length,
      fiveStarRedCount: fiveStarRed.length,
      primaryExposure: pMeta.adjustments.exposure,
      vcExposure: vMeta.adjustments.exposure,
      catalogJournalMode: stats.journalMode,
      catalogRevisionCount: stats.revisionCount,
      mainRevisionCount: mainRevs.length,
      bwRevisionCount: bwRevs.length,
    });
    return;
  }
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
