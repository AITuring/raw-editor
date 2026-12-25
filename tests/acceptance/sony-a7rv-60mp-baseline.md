# Sony α7R V 60 MP real-RAW baseline

## Status

Partially established on 2026-08-04 with the user-authorized `DSC05363.ARW` fixture. This result
covers the `lossy-arw` acceptance scenario only. It is a real-camera pipeline-quality and local
performance baseline, not a complete α7R V image-quality verdict.

The source hash, authorization, sensor dimensions and expected RAW properties are authoritative in
[`raw-manifest.json`](raw-manifest.json). The source ARW remains local and Git-ignored.

## Sample and run

- Camera: Sony ILCE-7RM5 (α7R V), firmware 4.00
- Capture: ISO 125, 25 s, f/8, 20 mm, auto white balance
- RAW mode: Sony compressed RAW (lossy), 14-bit RGGB
- Source: 73,781,248 bytes; mosaic 9600 × 6376
- Output: correctly oriented 6336 × 9504 (60.2 MP)
- Run: macOS arm64, release profile, 12 logical CPUs, 20,180,369,408 available memory bytes at start

The ignored real-RAW acceptance test passed the source size and SHA-256 gate, camera identity, mosaic
dimensions, source/decoded bit depths, CFA, black/white levels, positive as-shot white balance, color
matrix availability, node-level transformations, preview/full consistency, output dimensions and ICC
profile checks.

## Node observations

The centered 512 × 512 real-mosaic probe produced distinct finite outputs for every processing node:

| Node                         |    Time | Observed result                            |
| ---------------------------- | ------: | ------------------------------------------ |
| Rescale                      | 0.48 ms | Preserved one-channel CFA mosaic           |
| Quality demosaic             | 3.99 ms | Produced three-channel camera RGB          |
| Neutral-WB color calibration | 3.12 ms | Changed output; mean absolute delta 0.0210 |
| As-shot-WB color calibration | 2.86 ms | Changed output; mean absolute delta 0.0521 |

These probe timings describe a 512-pixel crop and are node diagnostics, not full-image performance.

## Local performance observation

| Operation                                             |        Time |
| ----------------------------------------------------- | ----------: |
| Isolated RAW unpack                                   |    28.42 ms |
| Production full development, including its own decode | 1,767.48 ms |
| CPU default display transform                         |   171.04 ms |
| 1280 × 1920 preview resize                            |    11.75 ms |
| Preview JPEG encode, quality 92                       |    40.67 ms |
| 6336 × 9504 JPEG encode, quality 92                   |   889.88 ms |
| Complete fixture run                                  | 3,064.56 ms |

The preview was 869,097 bytes and the full-resolution JPEG was 16,546,655 bytes. Both carried the
expected 480-byte sRGB v4 ICC profile. Preview and full-resolution sampled channel means differed by
at most 0.00123. These are one local release run's observations; they are not pass/fail thresholds and
should be remeasured after pipeline or dependency changes.

## Scoped image-quality conclusion

- Orientation, crop and output dimensions match the camera metadata.
- The complete image and inspected 100% crops show resolved fine surface detail without an obvious
  checkerboard, channel displacement, zipper edge or large false-color defect.
- White balance and camera-to-RGB processing produce plausible color, and preview/full-resolution
  global channel means remain closely aligned.
- A manual comparison with the full embedded camera JPEG confirms matching geometry and scene
  structure. The editor's CPU-default rendering is visibly darker with deeper shadows and a different
  tone/color rendering. The embedded JPEG is camera-processed and is not an Adobe Camera Raw
  reference.
- The linear developed sample retains values above 1.0, while the current CPU display-derived JPEG
  clamps to the display range. A bright opening is visibly clipped in that baseline output. This
  finding applies to the CPU acceptance path; the GPU tone-mapped application export was not measured
  by this harness.
- Apparent local softness cannot be attributed to demosaic quality from this sample alone because it
  is a 25-second capture without a paired reference rendering or controlled focus target.

Therefore this sample is sufficient to detect major unpacking, demosaic, white-balance,
color-transform, preview and encoder regressions and to anchor local 60 MP timing. It is not sufficient
to claim absolute color accuracy, Adobe Camera Raw parity, highlight-rendering parity, noise quality
across ISO values or universal α7R V detail performance.

## 2026-12-26 60MP Native WGPU Surface & Stage 4 Cache Verification (`tests/desktop/desktop-ux.py`)

Measured on 32 GiB Apple Silicon macOS with `raw-editor-batch-test` after adding the GPU Stage 4 fast path (`stage4_display.wgsl` / `stage_cache.rs`) and V4+ RAW tonal/highlight display-scale alignment (`shader.wgsl`) against 4 real Sony α7R V 60MP ARW files (`9504×6336`: `DSC02213.ARW`, `DSC02226.ARW`, `DSC02993.ARW`, `DSC03608.ARW`):

| Operation | Measured Result | Target / Notes |
| :--- | ---: | :--- |
| Embedded preview first-display (`load_fast_embedded_preview`) | **P50 2 ms / P95 3 ms** | ≤ 50 ms (`UX.2`) |
| Cold full 60MP RAW load (`load_image`) | **3,808 ms** | Full `9504×6336` decode |
| Prefetched neighbor switch (`load_image` cache hit) | **1 ms** | ≤ 150 ms (`UX.2`) |
| Rapid interactive slider (`1280px`, **native `wgpu::Surface`**) | **P50 8 ms / P95 10 ms** | ≤ 16.6 ms (`UX.1`, `nativeSurfaceActive=true`, `wgpuFrameEvents=54`) |
| `UX.7` Stage 4 cache fast path (`1920px` native) | **29 ms → 9 ms (−69.0%)** | ≥ 50% reduction (`UX.7`) |
| 100% ROI zoom & pan (`9504×6336` native) | **P50 90 ms / P95 238 ms** | 5 pan tiles at 1:1 source resolution (`UX.3`) |
| 60MP full-resolution JPEG export (cache hit) | **941 ms** | `9504×6336` with sRGB ICC (`RM.7`) |
| Process peak RSS (`ru_maxrss`) | **2.749 GiB** (`2,951,938,048 B`) | Single desktop process across all stages (`RM.7`) |

- **`--consistency` re-verification (V21 & V26 on `DSC02213.ARW`)**: Preview (`1920×1280`), 100% ROI (`1901×1268`), and full-resolution TIFF export (`9504×6336`) remain **100% byte-identical** across cold reopen; 100% ROI vs full-resolution export RGB mean diff is **`[0.019, 0.006, 0.06]` / 255** (≤ 0.06 LSB); preview vs downscaled export RGB mean diff is **`[0.383, 0.454, 0.384]` / 255** (< 0.5 LSB).

## 2026-12-15 60MP Desktop Experience Benchmark (`tests/desktop/desktop-ux.py`)

Measured on 32 GiB Apple Silicon macOS with the isolated desktop binary (`raw-editor-batch-test`) against 4 real Sony α7R V 60MP ARW files (`9504×6336`: `DSC00046.ARW`, `DSC00387.ARW`, `DSC02213.ARW`, `DSC02226.ARW`):

| Operation | Measured Result | Target / Notes |
| :--- | ---: | :--- |
| Embedded preview first-display (`load_fast_embedded_preview`) | **P50 2 ms / P95 3 ms** (`1–3 ms`) | ≤ 50 ms (`UX.2`). Improved from `589 ms` P50 / `637 ms` P95 by reading IFD0 orientation directly and passing through screen-sized embedded JPEGs (`32 KiB–1.5 MiB`) without CPU decode/re-encode. |
| Cold full 60MP RAW load (`load_image`) | **1,656 ms** | Full `9504×6336` decode |
| Prefetched neighbor switch (`load_image` cache hit) | **2 ms** | ≤ 150 ms (`UX.2`) |
| Rapid interactive slider (`1280px`, WebView JPEG path) | **P50 17 ms / P95 19 ms** | Backend GPU P50 **7.74 ms** + JPEG encode P50 **9.05 ms** (explains gap vs 16.6 ms native-surface target) |
| Settled half-resolution edit (`1920px`) | **P50 38 ms / P95 78 ms** | Includes first-frame 1920px processor build |
| 100% ROI zoom & pan (`9504×6336` native) | **P50 77 ms / P95 187 ms** | 5 pan tiles at 1:1 source resolution |
| 60MP full-resolution JPEG export (cache hit) | **869 ms** | `9504×6336` with sRGB ICC |
| Process peak RSS (`ru_maxrss`) | **2.395 GiB** (`2,571,501,568 B`) | Single desktop process across all stages above |

### Preview / 100% ROI / Full-Resolution Export / Cold-Reopen Consistency (`desktop-ux.py --consistency`)

Verified on `DSC00046.ARW` (`9504×6336`) for both **V21** and **V26** with exposure `+0.45`, contrast `+10`, shadows `+15`, temperature `+18`, tint `-6`, auto-resolved lens distortion, and a center radial local mask (`+0.55 EV`, `+12` temperature):

- **Cold reopen parity (process restart)**: Preview (`1920×1280`), 100% ROI (`1901×1268`), and full-resolution TIFF export (`9504×6336`) are **100% byte-identical (SHA-256)** across edit and cold-reopen sessions for both V21 and V26.
- **100% ROI vs full-resolution export crop**: RGB channel mean difference is **`[0.000, 0.022, 0.038]` / 255** (≤ 0.04 LSB) for both V21 and V26.
- **Edit preview vs downscaled full-resolution export**: RGB channel mean difference is **`[0.431, 0.357, 0.324]` / 255** (< 0.5 LSB) for both V21 and V26.

## Remaining α7R V coverage

The following scenarios remain deferred: daylight, tungsten, high ISO, underexposure, saturated
colored light, lossless-L ARW and uncompressed ARW. A controlled color/detail target and paired
reference rendering are also required before making absolute color or processor-parity claims.
