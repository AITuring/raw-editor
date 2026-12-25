import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

async function uploadBlob(name, data) {
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data);
  const res = await fetch(`/upload/${encodeURIComponent(name)}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/octet-stream' },
    body: bytes,
  });
  if (!res.ok) throw new Error(`Upload ${name} failed: ${res.status}`);
}

function isWgpuRenderToken(data) {
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data ?? []);
  if (bytes.byteLength !== 11) return false;
  return new TextDecoder().decode(bytes) === 'WGPU_RENDER';
}

export async function testDesktopUx(
  {
    paths,
    exportDir,
    libraryRoot,
    dcpPath,
    consistency,
    wideGamut,
    trackA,
    arch2,
    trackB,
    trackBFull,
    iqUx,
    phase,
    processVersion,
  },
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
  if (trackBFull) {
    // paths[0]: Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF (8256x5504, 12 GPU tiles of 2048px)
    // paths[1]: Sony_A7IV/DSC08215.ARW (7008x4672, portrait/outdoor subject for SAM & U2Net)
    // paths[2]: Sony_A7IV/DSC00704.ARW (7008x4672, for line, reflection & manual clone/heal patches)
    const [tileRaw, aiRaw, repairRaw] = paths;

    // 1. B.2 High-contrast edge, feather, invert & 2048px GPU tile-boundary seam test
    const loadedTile = await invoke('load_image', {
      path: tileRaw,
      rawProfileOverride: { processVersion: 26 },
    });
    const baseTileAdj = { processVersion: 26, exposure: 0.1, contrast: 8 };
    const makeSeamMasks = (invert) => [
      {
        id: 'seam-radial',
        name: 'Tile Seam Radial',
        visible: true,
        invert,
        opacity: 100,
        adjustments: { exposure: 1.15, highlights: -35, contrast: 15 },
        subMasks: [
          {
            id: 'seam-sub-radial',
            type: 'radial',
            visible: true,
            mode: 'additive',
            parameters: {
              // Centered right across x=2048 & x=4096 and y=2048 & y=4096 tile seams
              centerX: 3072,
              centerY: 2560,
              radiusX: 1850,
              radiusY: 1450,
              rotation: 12,
              feather: 0.65,
            },
          },
          {
            id: 'seam-sub-brush',
            type: 'brush',
            visible: true,
            mode: 'additive',
            parameters: {
              lines: [
                {
                  tool: 'brush',
                  brushSize: 520,
                  feather: 0.6,
                  flow: 90,
                  points: [
                    { x: 1500, y: 1600 },
                    { x: 2048, y: 2048 },
                    { x: 4096, y: 2400 },
                    { x: 4700, y: 2800 },
                  ],
                },
                {
                  tool: 'eraser',
                  brushSize: 220,
                  feather: 0.55,
                  flow: 85,
                  points: [
                    { x: 1900, y: 2048 },
                    { x: 2250, y: 2048 },
                  ],
                },
              ],
            },
          },
        ],
      },
    ];
    const seamNormalAdj = { ...baseTileAdj, masks: makeSeamMasks(false) };
    const seamInvertAdj = { ...baseTileAdj, masks: makeSeamMasks(true) };
    for (const [fname, adj] of [
      ['b2-seam-base.tiff', baseTileAdj],
      ['b2-seam-normal.tiff', seamNormalAdj],
      ['b2-seam-inverted.tiff', seamInvertAdj],
    ]) {
      await invoke('export_images', {
        paths: [tileRaw],
        outputFolderOrFile: `${exportDir}/${fname}`,
        outputFormat: 'tiff',
        baseOriginFolders: [],
        currentEditPath: tileRaw,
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

    // 2. B.3 AI Foreground (U2Net) & AI Subject (SAM ViT-B) selection + rotated/zoomed alignment
    const loadedAi = await invoke('load_image', {
      path: aiRaw,
      rawProfileOverride: { processVersion: 26 },
    });
    const aiBaseAdj = { processVersion: 26, exposure: 0.0, rotation: 4.0, orientationSteps: 0 };
    const fgParams = await invoke('generate_ai_foreground_mask', {
      jsAdjustments: aiBaseAdj,
      rotation: 4.0,
      flipHorizontal: false,
      flipVertical: false,
      orientationSteps: 0,
    });
    const boxStart = [loadedAi.width * 0.25, loadedAi.height * 0.2];
    const boxEnd = [loadedAi.width * 0.75, loadedAi.height * 0.85];
    const samParams = await invoke('generate_ai_subject_mask', {
      jsAdjustments: aiBaseAdj,
      path: aiRaw,
      startPoint: boxStart,
      endPoint: boxEnd,
      rotation: 4.0,
      flipHorizontal: false,
      flipVertical: false,
      orientationSteps: 0,
    });

    const aiSubjectAdj = {
      ...aiBaseAdj,
      masks: [
        {
          id: 'ai-sam-mask',
          name: 'SAM Subject',
          visible: true,
          invert: false,
          opacity: 100,
          adjustments: { exposure: 1.1 },
          subMasks: [
            {
              id: 'sub-ai-sam',
              type: 'ai-subject',
              visible: true,
              mode: 'additive',
              parameters: samParams,
            },
          ],
        },
      ],
    };
    const aiForegroundAdj = {
      ...aiBaseAdj,
      masks: [
        {
          id: 'ai-fg-mask',
          name: 'U2Net Foreground',
          visible: true,
          invert: false,
          opacity: 100,
          adjustments: { exposure: 1.0 },
          subMasks: [
            {
              id: 'sub-ai-fg',
              type: 'ai-foreground',
              visible: true,
              mode: 'additive',
              parameters: fgParams,
            },
          ],
        },
      ],
    };

    const aiPrevBase = await invoke('apply_adjustments', {
      jsAdjustments: aiBaseAdj,
      isInteractive: false,
      targetResolution: 1280,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    const aiPrevSam = await invoke('apply_adjustments', {
      jsAdjustments: aiSubjectAdj,
      isInteractive: false,
      targetResolution: 1280,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    const aiPrevFg = await invoke('apply_adjustments', {
      jsAdjustments: aiForegroundAdj,
      isInteractive: false,
      targetResolution: 1280,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    const aiLongEdge = Math.max(loadedAi.width, loadedAi.height);
    const aiRoiSam = await invoke('apply_adjustments', {
      jsAdjustments: aiSubjectAdj,
      isInteractive: false,
      targetResolution: aiLongEdge,
      renderTier: 'fullResolutionRoi',
      roi: [0.35, 0.35, 0.2, 0.2],
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    await uploadBlob('b3-ai-prev-base.jpg', aiPrevBase);
    await uploadBlob('b3-ai-prev-sam.jpg', aiPrevSam);
    await uploadBlob('b3-ai-prev-fg.jpg', aiPrevFg);
    await uploadBlob('b3-ai-roi-sam.jpg', aiRoiSam);

    for (const [fname, adj] of [
      ['b3-ai-base.tiff', aiBaseAdj],
      ['b3-ai-sam.tiff', aiSubjectAdj],
      ['b3-ai-fg.tiff', aiForegroundAdj],
    ]) {
      await invoke('export_images', {
        paths: [aiRaw],
        outputFolderOrFile: `${exportDir}/${fname}`,
        outputFormat: 'tiff',
        baseOriginFolders: [],
        currentEditPath: aiRaw,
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

    // 3. B.4 Spot/Line/Reflection removal & Manual Clone / Heal brush end-to-end
    await invoke('load_image', {
      path: repairRaw,
      rawProfileOverride: { processVersion: 26 },
    });
    const repairBaseAdj = { processVersion: 26, exposure: 0.1 };
    const lineDef = {
      id: 'patch-line-1',
      name: 'Remove Wire',
      visible: true,
      invert: false,
      prompt: '',
      patchData: null,
      opacity: 100,
      subMasks: [
        {
          id: 'sub-line-1',
          type: 'remove-line',
          visible: true,
          mode: 'additive',
          parameters: {
            lines: [
              {
                tool: 'brush',
                brushSize: 36,
                feather: 0.4,
                flow: 100,
                points: [
                  { x: 1800, y: 1500 },
                  { x: 2300, y: 1540 },
                ],
              },
            ],
          },
        },
      ],
    };
    const reflDef = {
      id: 'patch-refl-1',
      name: 'Reduce Glare',
      visible: true,
      invert: false,
      prompt: '',
      patchData: null,
      opacity: 100,
      subMasks: [
        {
          id: 'sub-refl-1',
          type: 'reduce-reflection',
          visible: true,
          mode: 'additive',
          parameters: {
            lines: [
              {
                tool: 'brush',
                brushSize: 120,
                feather: 0.5,
                flow: 100,
                points: [
                  { x: 3200, y: 2100 },
                  { x: 3450, y: 2220 },
                ],
              },
            ],
          },
        },
      ],
    };
    const cloneDef = {
      id: 'patch-clone-1',
      name: 'Manual Clone',
      visible: true,
      invert: false,
      prompt: '',
      patchData: null,
      opacity: 100,
      subMasks: [
        {
          id: 'sub-clone-1',
          type: 'clone',
          visible: true,
          mode: 'additive',
          parameters: {
            lines: [
              {
                tool: 'brush',
                brushSize: 96,
                feather: 0.45,
                flow: 100,
                points: [
                  { x: 2600, y: 2600 },
                  { x: 2720, y: 2650 },
                ],
              },
            ],
          },
        },
      ],
    };
    const healDef = {
      id: 'patch-heal-1',
      name: 'Manual Heal',
      visible: true,
      invert: false,
      prompt: '',
      patchData: null,
      opacity: 100,
      subMasks: [
        {
          id: 'sub-heal-1',
          type: 'heal',
          visible: true,
          mode: 'additive',
          parameters: {
            lines: [
              {
                tool: 'brush',
                brushSize: 90,
                feather: 0.5,
                flow: 100,
                points: [
                  { x: 4100, y: 1900 },
                  { x: 4200, y: 1960 },
                ],
              },
            ],
          },
        },
      ],
    };

    const linePatchJson = JSON.parse(
      await invoke('generate_line_cleanup_patch', {
        imagePath: repairRaw,
        patchDefinition: lineDef,
        currentAdjustments: repairBaseAdj,
      }),
    );
    const reflPatchJson = JSON.parse(
      await invoke('generate_reflection_cleanup_patch', {
        imagePath: repairRaw,
        patchDefinition: reflDef,
        currentAdjustments: repairBaseAdj,
      }),
    );
    const clonePatchJson = JSON.parse(
      await invoke('generate_manual_cleanup_patch', {
        patchDefinition: cloneDef,
        currentAdjustments: repairBaseAdj,
        sourcePoint: [2900.0, 2900.0],
      }),
    );
    const healPatchJson = JSON.parse(
      await invoke('generate_manual_cleanup_patch', {
        patchDefinition: healDef,
        currentAdjustments: repairBaseAdj,
        sourcePoint: [4450.0, 2100.0],
      }),
    );

    const activePatches = [];
    if (linePatchJson) activePatches.push({ ...lineDef, patchData: linePatchJson });
    if (reflPatchJson) activePatches.push({ ...reflDef, patchData: reflPatchJson });
    if (clonePatchJson) activePatches.push({ ...cloneDef, patchData: clonePatchJson });
    if (healPatchJson) activePatches.push({ ...healDef, patchData: healPatchJson });

    const repairedAdj = { ...repairBaseAdj, aiPatches: activePatches };
    const repPrevBase = await invoke('apply_adjustments', {
      jsAdjustments: repairBaseAdj,
      isInteractive: false,
      targetResolution: 1280,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    const repPrevPatched = await invoke('apply_adjustments', {
      jsAdjustments: repairedAdj,
      isInteractive: false,
      targetResolution: 1280,
      renderTier: 'halfResolutionEdit',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: false,
    });
    await uploadBlob('b4-repair-prev-base.jpg', repPrevBase);
    await uploadBlob('b4-repair-prev-patched.jpg', repPrevPatched);

    for (const [fname, adj] of [
      ['b4-repair-base.tiff', repairBaseAdj],
      ['b4-repair-patched.tiff', repairedAdj],
    ]) {
      await invoke('export_images', {
        paths: [repairRaw],
        outputFolderOrFile: `${exportDir}/${fname}`,
        outputFormat: 'tiff',
        baseOriginFolders: [],
        currentEditPath: repairRaw,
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

    await report('done', {
      phase: 'track-b-full',
      tileSize: [loadedTile.width, loadedTile.height],
      aiSize: [loadedAi.width, loadedAi.height],
      fgSourceDims: [fgParams.sourceWidth, fgParams.sourceHeight],
      samSourceDims: [samParams.sourceWidth, samParams.sourceHeight],
      hasFgMask: Boolean(fgParams.maskDataBase64),
      hasSamMask: Boolean(samParams.maskDataBase64),
      patchResults: {
        line: Boolean(linePatchJson),
        reflection: Boolean(reflPatchJson),
        clone: Boolean(clonePatchJson),
        heal: Boolean(healPatchJson),
      },
    });
    return;
  }
  if (iqUx) {
    // paths: [portraitRaw, tungstenRaw, backlitRaw, fringe60mpRaw, saturatedRaw, ...extraBatchSyncPaths]
    const [portraitRaw, tungstenRaw, backlitRaw, fringeRaw, saturatedRaw, ...syncBatch] = paths;

    const renderPrev = (jsAdjustments, res = 1280) =>
      invoke('apply_adjustments', {
        jsAdjustments,
        isInteractive: false,
        targetResolution: res,
        renderTier: 'halfResolutionEdit',
        roi: null,
        computeWaveform: false,
        activeWaveformChannel: null,
        preferNativeDisplay: false,
      });

    const exportTiff = (srcPath, fname, adj, bitDepth = 8, colorSpace = 'srgb') =>
      invoke('export_images', {
        paths: [srcPath],
        outputFolderOrFile: `${exportDir}/${fname}`,
        outputFormat: 'tiff',
        baseOriginFolders: [],
        currentEditPath: srcPath,
        currentEditAdjustments: adj,
        isExplicitFilePath: true,
        waitForCompletion: true,
        exportSettings: {
          bitDepth,
          jpegQuality: 95,
          resize: null,
          keepMetadata: false,
          stripGps: false,
          embedColorProfile: true,
          colorSpace,
          filenameTemplate: null,
        },
      });

    // IQ.1 White balance sweep & eyedropper neutral calibration
    await invoke('load_image', { path: portraitRaw, rawProfileOverride: { processVersion: 26 } });
    await uploadBlob('iq1-cool.jpg', await renderPrev({ processVersion: 26, temperature: -70, tint: -30 }));
    await uploadBlob('iq1-as-shot.jpg', await renderPrev({ processVersion: 26, temperature: 0, tint: 0 }));
    await uploadBlob(
      'iq7-prev-defringe.jpg',
      await renderPrev({ processVersion: 26, temperature: 0, tint: 0, defringePurple: 100, defringeGreen: 100 }),
    );
    await uploadBlob('iq1-warm.jpg', await renderPrev({ processVersion: 26, temperature: 70, tint: 30 }));
    const wbPick = await invoke('sample_white_balance', {
      path: portraitRaw,
      adjustments: { processVersion: 26 },
      normalizedX: 0.5,
      normalizedY: 0.5,
    });
    if (wbPick) {
      await uploadBlob(
        'iq1-picked.jpg',
        await renderPrev({ processVersion: 26, temperature: wbPick[0], tint: wbPick[1] }),
      );
    }

    // IQ.2 Warm tungsten adaptive dehaze +50 & preview vs 45MP multi-tile export parity
    await invoke('load_image', { path: tungstenRaw, rawProfileOverride: { processVersion: 26 } });
    const iq2Base = { processVersion: 26, exposure: 0.2 };
    const iq2Dehaze = { processVersion: 26, exposure: 0.2, dehaze: 50 };
    await uploadBlob('iq2-prev-base.jpg', await renderPrev(iq2Base));
    await uploadBlob('iq2-prev-dehaze50.jpg', await renderPrev(iq2Dehaze));
    await exportTiff(tungstenRaw, 'iq2-exp-dehaze50.tiff', iq2Dehaze);

    // IQ.3 & IQ.4 Backlit sky highlight -100 / shadow +100 & -2.0 EV highlight reconstruction
    await invoke('load_image', { path: backlitRaw, rawProfileOverride: { processVersion: 26 } });
    const iq3Base = { processVersion: 26, exposure: 0.8 };
    const iq3Tonal = { processVersion: 26, exposure: 0.8, highlights: -100, shadows: 100, clarity: 30 };
    const iq4Pullback = { processVersion: 26, exposure: -2.0, highlights: -60 };
    await uploadBlob('iq3-prev-base.jpg', await renderPrev(iq3Base));
    await uploadBlob('iq3-prev-tonal.jpg', await renderPrev(iq3Tonal));
    await exportTiff(backlitRaw, 'iq3-exp-tonal.tiff', iq3Tonal);
    await exportTiff(backlitRaw, 'iq4-exp-pullback.tiff', iq4Pullback);

    // IQ.5 Custom dual-illuminant .dcp profile inspection, cache invalidation & preview/export parity
    const dcpSummary = await invoke('inspect_dcp_profile', { path: dcpPath });
    await invoke('load_image', {
      path: portraitRaw,
      rawProfileOverride: { processVersion: 26, dcpProfilePath: dcpPath, dcpStyle: 'full' },
    });
    const iq5DcpAdj = { processVersion: 26, dcpProfilePath: dcpPath, dcpStyle: 'full' };
    await uploadBlob('iq5-prev-dcp.jpg', await renderPrev(iq5DcpAdj));
    await exportTiff(portraitRaw, 'iq5-exp-dcp.tiff', iq5DcpAdj);
    // Switch back to default built-in profile and verify cache invalidation refreshes output
    await invoke('load_image', {
      path: portraitRaw,
      rawProfileOverride: { processVersion: 26, dcpProfilePath: '' },
    });
    await uploadBlob('iq5-prev-default-restored.jpg', await renderPrev({ processVersion: 26, dcpProfilePath: '' }));

    // IQ.6 Saturated +60 wide-gamut Rec.2020 / Display P3 / sRGB 16-bit exports
    await invoke('load_image', { path: saturatedRaw, rawProfileOverride: { processVersion: 26 } });
    const iq6SatAdj = { processVersion: 26, saturation: 60, vibrance: 20 };
    await exportTiff(saturatedRaw, 'iq6-srgb-16.tiff', iq6SatAdj, 16, 'srgb');
    await exportTiff(saturatedRaw, 'iq6-p3-16.tiff', iq6SatAdj, 16, 'display-p3');
    await exportTiff(saturatedRaw, 'iq6-rec2020-16.tiff', iq6SatAdj, 16, 'rec2020');

    // IQ.7 Alt-drag USM edge mask preview & 8-slot Point Color (< 1 ms frame impact)
    await invoke('load_image', { path: fringeRaw, rawProfileOverride: { processVersion: 26 } });
    const iq7Base = { processVersion: 26, sharpness: 55, sharpnessThreshold: 0.25 };
    const iq7SharpMask = { ...iq7Base, showSharpnessMask: true };
    const pointSwatches = Array.from({ length: 8 }, (_, idx) => ({
      srcHue: (idx * 45) % 360,
      srcSat: 0.45,
      srcLum: 0.45,
      range: 60.0,
      hueShift: idx === 0 ? 35.0 : -15.0,
      satShift: idx === 0 ? 45.0 : -20.0,
      lumShift: 12.0,
      enabled: true,
    }));
    const iq7PointColor = { ...iq7Base, pointColor: pointSwatches, pointColorPreviewIndex: -1 };
    const iq7PointRange = { ...iq7Base, pointColor: pointSwatches, pointColorPreviewIndex: 0 };
    await uploadBlob('iq7-prev-base.jpg', await renderPrev(iq7Base));
    await uploadBlob('iq7-prev-sharpmask.jpg', await renderPrev(iq7SharpMask));
    await uploadBlob('iq7-prev-pointcolor.jpg', await renderPrev(iq7PointColor));
    await uploadBlob('iq7-prev-pointrange.jpg', await renderPrev(iq7PointRange));

    // Measure Point Color 60fps native WGPU frame impact (< 1 ms delta)
    await invoke('apply_adjustments', {
      jsAdjustments: iq7Base,
      isInteractive: true,
      targetResolution: 1280,
      renderTier: 'rapidPreview',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: true,
    });
    const noPcMs = [];
    const withPcMs = [];
    const paceFrame = () => new Promise((r) => setTimeout(r, 18));
    // Interleave baseline and 8-slot Point Color frames so both share identical CPU/VSync state.
    for (let i = 0; i < 12; i++) {
      await paceFrame();
      const a0 = { ...iq7Base, saturation: -10 + i * 2 };
      const t0 = performance.now();
      await invoke('apply_adjustments', {
        jsAdjustments: a0,
        isInteractive: true,
        targetResolution: 1280,
        renderTier: 'rapidPreview',
        roi: null,
        computeWaveform: false,
        activeWaveformChannel: null,
        preferNativeDisplay: true,
      });
      noPcMs.push(performance.now() - t0);

      await paceFrame();
      const a1 = { ...iq7PointColor, saturation: -10 + i * 2 };
      const t1 = performance.now();
      await invoke('apply_adjustments', {
        jsAdjustments: a1,
        isInteractive: true,
        targetResolution: 1280,
        renderTier: 'rapidPreview',
        roi: null,
        computeWaveform: false,
        activeWaveformChannel: null,
        preferNativeDisplay: true,
      });
      withPcMs.push(performance.now() - t1);
    }

    // UX.4 Inline Lensfun database queries & auto-detection without modal
    const makers = await invoke('get_lensfun_makers');
    const sonyLenses = await invoke('get_lensfun_lenses_for_maker', { maker: 'Sony' });
    const exifMap = await invoke('read_exif_for_paths', { paths: [portraitRaw, backlitRaw] });
    const pExif = exifMap[portraitRaw] || {};
    const detectedLens = await invoke('autodetect_lens_profile', {
      maker: pExif.make || 'Sony',
      model: pExif.lensModel || pExif.lens || sonyLenses[0] || '',
      focalLength: Number(pExif.focalLength) || 50.0,
      aperture: Number(pExif.fNumber) || 2.8,
      distance: null,
    });

    // UX.5 J clipping warning overlay, `\` original transformed preview, & rotated+cropped pixel/WB sampling
    await uploadBlob(
      'ux5-clipping.jpg',
      await renderPrev({ processVersion: 26, exposure: 2.8, blacks: -95, showClipping: true }),
    );
    const origCompare = await invoke('generate_original_transformed_preview', {
      path: fringeRaw,
      jsAdjustments: { processVersion: 26, rotation: 6.0 },
    });
    await uploadBlob('ux5-orig-compare.jpg', origCompare);
    const cropRect = { x: 600, y: 600, width: 4800, height: 3200 };
    await renderPrev({
      processVersion: 26,
      rotation: 5.0,
      crop: cropRect,
    });
    const tatSample = await invoke('sample_preview_pixel_rgb', { normalizedX: 0.45, normalizedY: 0.55 });
    const rotWbPick = await invoke('sample_white_balance', {
      path: fringeRaw,
      adjustments: { processVersion: 26, rotation: 5.0, crop: cropRect },
      normalizedX: 0.45,
      normalizedY: 0.55,
    });

    // UX.6 Snapshots persistence & batch sync_adjustments (< 500 ms)
    const snaps = [
      { id: 'snap-1', name: 'Clean Base', timestamp: Date.now(), adjustments: { processVersion: 26, exposure: 0.2 } },
      { id: 'snap-2', name: 'High Contrast B&W', timestamp: Date.now(), adjustments: { processVersion: 26, blackAndWhite: true, contrast: 35 } },
    ];
    await invoke('save_editor_snapshots', { path: portraitRaw, snapshots: snaps });
    const reloadedMeta = await invoke('load_metadata', { path: portraitRaw });
    const tSync0 = performance.now();
    await invoke('apply_adjustments_to_paths', {
      paths: syncBatch,
      adjustments: { exposure: 0.35, contrast: 12, vibrance: 15 },
      sourceProcessVersion: 26,
    });
    const syncMs = Number((performance.now() - tSync0).toFixed(2));

    await report('done', {
      phase: 'iq-ux',
      wbPick,
      dcpSummary,
      pointColorNoPcMs: noPcMs.map((v) => Number(v.toFixed(2))),
      pointColorWithPcMs: withPcMs.map((v) => Number(v.toFixed(2))),
      lensfunMakerCount: makers.length,
      sonyLensCount: sonyLenses.length,
      detectedLens,
      tatSample,
      rotWbPick,
      snapshotCount: (reloadedMeta.editorSnapshots ?? reloadedMeta.snapshots)?.length ?? 0,
      batchSyncCount: syncBatch.length,
      batchSyncMs: syncMs,
    });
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
  // Let remaining neighbor prefetches settle before interactive frame timing
  const settleDeadline = performance.now() + 30000;
  while (performance.now() < settleDeadline) {
    const restCached = await Promise.all(paths.slice(2).map((p) => invoke('is_image_cached', { path: p })));
    if (restCached.every(Boolean)) break;
    await sleep(50);
  }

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
  // Native WGPU Surface direct-out slider benchmark (UX.1 / RM.7) + UX.7 4-stage cache speedup
  let wgpuFrameEvents = 0;
  const unlistenWgpu = await listen('wgpu-frame-ready', () => {
    wgpuFrameEvents += 1;
  });

  // Verify HiDPI / sidebar-collapse / 1:1 pixelated coordinate transform updates on native Surface
  for (const tf of [
    { windowWidth: 2880, windowHeight: 1800, x: 320, y: 84, width: 1920, height: 1280, pixelated: false },
    { windowWidth: 2880, windowHeight: 1800, x: 48, y: 84, width: 2320, height: 1546, pixelated: false },
    { windowWidth: 2880, windowHeight: 1800, x: 320, y: 84, width: 1920, height: 1280, pixelated: true },
  ]) {
    await invoke('update_wgpu_transform', {
      payload: {
        ...tf,
        clipX: tf.x,
        clipY: tf.y,
        clipWidth: tf.width,
        clipHeight: tf.height,
        bgPrimary: [0.09, 0.09, 0.1, 1.0],
        bgSecondary: [0.13, 0.13, 0.14, 1.0],
      },
    });
  }

  const warmNative = await invoke('apply_adjustments', {
    jsAdjustments: baseAdj,
    isInteractive: true,
    targetResolution: 1280,
    renderTier: 'rapidPreview',
    roi: null,
    computeWaveform: false,
    activeWaveformChannel: null,
    preferNativeDisplay: true,
  });
  const nativeSurfaceActive = isWgpuRenderToken(warmNative);

  const nativeRapidMs = [];
  for (let i = 0; i < 20; i++) {
    const adj = {
      ...baseAdj,
      exposure: Number((-0.5 + i * 0.06).toFixed(2)),
      temperature: -10 + i,
    };
    const t0 = performance.now();
    const out = await invoke('apply_adjustments', {
      jsAdjustments: adj,
      isInteractive: true,
      targetResolution: 1280,
      renderTier: 'rapidPreview',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: true,
    });
    nativeRapidMs.push(Number((performance.now() - t0).toFixed(2)));
    if (nativeSurfaceActive && !isWgpuRenderToken(out)) {
      throw new Error('Expected native WGPU_RENDER token during interactive slider drag');
    }
  }

  // UX.7 Stage 2 full-chain (blurs + flare + masks) vs Stage 4 cached slider benchmark on 60MP RAW
  const heavyBase = {
    processVersion: 26,
    exposure: 0.25,
    contrast: 15,
    highlights: -35,
    shadows: 30,
    whites: 10,
    blacks: -8,
    clarity: 28,
    structure: 30,
    dehaze: 22,
    sharpness: 45,
    flareAmount: 18,
    temperature: 10,
    tint: -4,
  };
  await invoke('apply_adjustments', {
    jsAdjustments: heavyBase,
    isInteractive: true,
    targetResolution: 1920,
    renderTier: 'rapidPreview',
    roi: null,
    computeWaveform: false,
    activeWaveformChannel: null,
    preferNativeDisplay: true,
  });
  const stage2NativeMs = [];
  for (let i = 0; i < 16; i++) {
    const adj = { ...heavyBase, exposure: Number((-0.3 + i * 0.05).toFixed(2)), clarity: 20 + i };
    const t0 = performance.now();
    await invoke('apply_adjustments', {
      jsAdjustments: adj,
      isInteractive: true,
      targetResolution: 1920,
      renderTier: 'rapidPreview',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: true,
    });
    stage2NativeMs.push(Number((performance.now() - t0).toFixed(2)));
  }
  const fixedStage2 = { ...heavyBase, exposure: Number((-0.3 + 15 * 0.05).toFixed(2)), clarity: 35 };
  await sleep(60);
  const stage4NativeMs = [];
  for (let i = 0; i < 16; i++) {
    const adj = {
      ...fixedStage2,
      saturation: -15 + i * 3,
      vibrance: 10 + i,
      vignetteAmount: Number((-0.1 - i * 0.015).toFixed(3)),
      grainAmount: 10 + i,
    };
    const t0 = performance.now();
    await invoke('apply_adjustments', {
      jsAdjustments: adj,
      isInteractive: true,
      targetResolution: 1920,
      renderTier: 'rapidPreview',
      roi: null,
      computeWaveform: false,
      activeWaveformChannel: null,
      preferNativeDisplay: true,
    });
    stage4NativeMs.push(Number((performance.now() - t0).toFixed(2)));
  }
  unlistenWgpu();
  await report('slider-native-wgpu', {
    nativeSurfaceActive,
    wgpuFrameEvents,
    samplesMs: nativeRapidMs,
    stage2SamplesMs: stage2NativeMs,
    stage4CachedSamplesMs: stage4NativeMs,
  });

  // WebView JPEG fallback path benchmark (preferNativeDisplay: false)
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
