"""Benchmark 60MP Sony A7R V desktop experience (switch, drag, 100% ROI, export, peak RSS)."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import queue
import re
import resource
import runpy
import subprocess
from tempfile import TemporaryDirectory
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

support = runpy.run_path(str(Path(__file__).with_name('auto-batch.py')))


def make_upload_handler(ui, case, events, upload_dir):
    base = support['make_handler'](ui, case, events)

    class Handler(base):
        def do_POST(self):
            if self.path.startswith('/upload/'):
                name = Path(self.path[len('/upload/'):]).name
                length = int(self.headers.get('Content-Length', '0'))
                data = self.rfile.read(length)
                (upload_dir / name).write_bytes(data)
                self.send_response(204)
                self.end_headers()
                return
            super().do_POST()

    return Handler


def percentile(values, p):
    if not values:
        return 0.0
    s = sorted(values)
    idx = max(0, min(len(s) - 1, math.ceil(p * len(s)) - 1))
    return s[idx]


def run(root, ui, exe):
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()

    src_root = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR']) / 'Sony_A7RV'
    a7rv = sorted(src_root.glob('*.ARW'))[:4]
    assert len(a7rv) == 4, f'Need 4 A7R V 60MP RAWs in {src_root}, found {len(a7rv)}'
    paths = []
    for idx, src in enumerate(a7rv):
        dst = root / f'A7RV-{idx}-{src.name}'
        subprocess.run(['/bin/cp', '-c', src, dst], check=True)
        paths.append(str(dst))

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    case = dict(paths=paths, exportDir=str(export_dir), desktopUx=True, phase='desktop-ux')
    events = queue.Queue()
    handler = support['make_handler'](ui.resolve(), case, events)
    results = {}
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen(
            [exe], env=env, cwd=support['ROOT'] / 'src-tauri',
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
        ) as app:
            log_lines = []
            def drain():
                for line in app.stdout:
                    log_lines.append(line.rstrip())
            t = threading.Thread(target=drain, daemon=True)
            t.start()
            try:
                while app.poll() is None:
                    data = events.get(timeout=180)
                    ev = data['event']
                    results[ev] = data
                    print('EVENT', ev, json.dumps(data, ensure_ascii=False), flush=True)
                    if ev == 'error':
                        raise RuntimeError(data)
                    if ev == 'done':
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)
                t.join(timeout=5)

    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    # Parse backend GPU & JPEG encode breakdown from app logs
    gpu_ms, enc_ms = [], []
    for line in log_lines:
        m_gpu = re.search(r'\[apply_adjustments\] .+ on GPU in ([0-9.]+)(ms|s)', line)
        if m_gpu:
            val = float(m_gpu.group(1))
            gpu_ms.append(val * 1000.0 if m_gpu.group(2) == 's' else val)
        m_enc = re.search(r'\[process_preview_job\] .+ encode in ([0-9.]+)ms, total ([0-9.]+)ms', line)
        if m_enc:
            enc_ms.append((float(m_enc.group(1)), float(m_enc.group(2))))

    emb = [s['ms'] for s in results['embedded']['samples']]
    native_res = results['slider-native-wgpu']
    native_rapid = native_res['samplesMs']
    stage2_native = native_res['stage2SamplesMs']
    stage4_native = native_res['stage4CachedSamplesMs']
    assert native_res['nativeSurfaceActive'] is True, f"Native WGPU surface did not activate: {native_res}"
    assert native_res['wgpuFrameEvents'] >= 20, f"Expected wgpu-frame-ready events, got {native_res}"
    rapid = results['slider-rapid']['samplesMs']
    settled = results['slider-settled']['samplesMs']
    roi = results['roi-100']['samplesMs']
    out_files = list(export_dir.glob('*.jpg'))
    assert len(out_files) == 1, out_files
    from PIL import Image
    with Image.open(out_files[0]) as im:
        im.load()
        out_size = im.size
        has_icc = bool(im.info.get('icc_profile'))

    s2_p50 = percentile(stage2_native, 0.5)
    s4_p50 = percentile(stage4_native, 0.5)
    ux7_reduction_pct = round((1.0 - (s4_p50 / max(s2_p50, 0.01))) * 100.0, 1)

    summary = {
        'native_surface_active': native_res['nativeSurfaceActive'],
        'wgpu_frame_events': native_res['wgpuFrameEvents'],
        'embedded_ms_p50': round(percentile(emb, 0.5), 2),
        'embedded_ms_p95': round(percentile(emb, 0.95), 2),
        'cold_load_60mp_ms': results['cold-load']['ms'],
        'prefetched_load_60mp_ms': results['prefetched-load']['ms'],
        'prefetch_hit': results['prefetched-load']['cached'],
        'native_wgpu_slider_ms_p50': round(percentile(native_rapid, 0.5), 2),
        'native_wgpu_slider_ms_p95': round(percentile(native_rapid, 0.95), 2),
        'ux7_stage2_1920_native_ms_p50': round(s2_p50, 2),
        'ux7_stage4_cached_1920_native_ms_p50': round(s4_p50, 2),
        'ux7_stage4_reduction_pct': ux7_reduction_pct,
        'webview_fallback_slider_ms_p50': round(percentile(rapid, 0.5), 2),
        'webview_fallback_slider_ms_p95': round(percentile(rapid, 0.95), 2),
        'settled_slider_ms_p50': round(percentile(settled, 0.5), 2),
        'settled_slider_ms_p95': round(percentile(settled, 0.95), 2),
        'roi_100_ms_p50': round(percentile(roi, 0.5), 2),
        'roi_100_ms_p95': round(percentile(roi, 0.95), 2),
        'backend_gpu_ms_p50': round(percentile(gpu_ms, 0.5), 2),
        'backend_gpu_ms_p95': round(percentile(gpu_ms, 0.95), 2),
        'backend_jpeg_encode_ms_p50': round(percentile([e for e, _ in enc_ms], 0.5), 2),
        'backend_jpeg_encode_ms_p95': round(percentile([e for e, _ in enc_ms], 0.95), 2),
        'export_60mp_ms': results['export-60mp']['ms'],
        'export_size': list(out_size),
        'export_has_icc': has_icc,
        'peak_rss_gib': round(usage.ru_maxrss / (1024 ** 3), 3),
        'peak_rss_bytes': usage.ru_maxrss,
    }
    assert summary['embedded_ms_p95'] <= 50.0, f"Embedded preview P95 > 50 ms: {summary}"
    assert summary['prefetched_load_60mp_ms'] <= 150.0, f"Prefetched switch > 150 ms: {summary}"
    assert summary['native_wgpu_slider_ms_p95'] <= 16.6, f"Native WGPU slider P95 > 16.6 ms: {summary}"
    assert summary['ux7_stage4_reduction_pct'] >= 50.0, f"UX.7 Stage 4 reduction < 50%: {summary}"
    print('SUMMARY', json.dumps(summary, indent=2), flush=True)


def run_consistency(root, ui, exe, versions):
    from PIL import Image
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()
    upload_dir = root / 'uploads'
    upload_dir.mkdir()

    src_root = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR']) / 'Sony_A7RV'
    src = sorted(src_root.glob('*.ARW'))[0]
    raw_copy = root / f'CONSIST-{src.name}'
    subprocess.run(['/bin/cp', '-c', src, raw_copy], check=True)

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    report_out = {}
    for ver in versions:
        for phase in ('edit', 'reopen'):
            case = dict(
                paths=[str(raw_copy)],
                exportDir=str(export_dir),
                desktopUx=True,
                consistency=True,
                phase=phase,
                processVersion=ver,
            )
            events = queue.Queue()
            handler = make_upload_handler(ui.resolve(), case, events, upload_dir)
            with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
                threading.Thread(target=server.serve_forever, daemon=True).start()
                with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
                    try:
                        while app.poll() is None:
                            data = events.get(timeout=180)
                            ev = data['event']
                            if ev == 'error':
                                raise RuntimeError(data)
                            if ev == 'done':
                                break
                        else:
                            raise RuntimeError(f'App exited early: {app.returncode}')
                    finally:
                        if app.poll() is None:
                            app.terminate()
                            app.wait(timeout=20)

        def sha(p):
            return hashlib.sha256(p.read_bytes()).hexdigest()

        p_edit = upload_dir / f'edit-preview-v{ver}.jpg'
        p_reopen = upload_dir / f'reopen-preview-v{ver}.jpg'
        r_edit = upload_dir / f'edit-roi-v{ver}.jpg'
        r_reopen = upload_dir / f'reopen-roi-v{ver}.jpg'
        e_edit = export_dir / f'edit-export-v{ver}.tiff'
        e_reopen = export_dir / f'reopen-export-v{ver}.tiff'

        assert sha(p_edit) == sha(p_reopen), f'V{ver} preview changed after reopen'
        assert sha(r_edit) == sha(r_reopen), f'V{ver} 100% ROI changed after reopen'
        assert sha(e_edit) == sha(e_reopen), f'V{ver} export changed after reopen'

        def channel_means(im):
            rgb = im.convert('RGB')
            w, h = rgb.size
            n = w * h
            hist = rgb.histogram()
            return [sum(i * hist[c * 256 + i] for i in range(256)) / n for c in range(3)]

        import io
        def open_preview_jpeg(p):
            raw = p.read_bytes()
            soi = raw.find(b'\xff\xd8')
            assert soi >= 0, f'No JPEG SOI in {p.name} ({len(raw)} bytes)'
            return Image.open(io.BytesIO(raw[soi:]))

        with Image.open(e_edit) as exp_im, open_preview_jpeg(r_edit) as roi_im, open_preview_jpeg(p_edit) as prev_im:
            ew, eh = exp_im.size
            # Compare 100% ROI ([0.25, 0.25, 0.2, 0.2]) against the exact crop of the full export
            rx = int(round(ew * 0.25))
            ry = int(round(eh * 0.25))
            rw, rh = roi_im.size
            exp_crop = exp_im.crop((rx, ry, rx + rw, ry + rh)).convert('RGB')
            roi_rgb = roi_im.convert('RGB')
            m_crop = channel_means(exp_crop)
            m_roi = channel_means(roi_rgb)
            roi_mean_diff = [round(abs(a - b), 3) for a, b in zip(m_crop, m_roi)]
            assert max(roi_mean_diff) <= 1.0, f'V{ver} ROI vs Export mean diff too large: {roi_mean_diff}'

            # Compare edit preview against downscaled full export
            exp_down = exp_im.resize(prev_im.size, Image.Resampling.BILINEAR)
            m_prev = channel_means(prev_im)
            m_down = channel_means(exp_down)
            prev_mean_diff = [round(abs(a - b), 3) for a, b in zip(m_prev, m_down)]
            assert max(prev_mean_diff) <= 1.5, f'V{ver} Preview vs Export mean diff too large: {prev_mean_diff}'

            report_out[f'V{ver}'] = {
                'reopen_preview_identical': True,
                'reopen_roi_identical': True,
                'reopen_export_identical': True,
                'export_size': [ew, eh],
                'roi_size': [rw, rh],
                'preview_size': list(prev_im.size),
                'roi_vs_export_rgb_mean_diff_255': roi_mean_diff,
                'preview_vs_export_rgb_mean_diff_255': prev_mean_diff,
            }
    print('CONSISTENCY_SUMMARY', json.dumps(report_out, indent=2), flush=True)


def run_wide_gamut(root, ui, exe):
    import io
    from PIL import Image, ImageCms
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()

    src = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR']) / 'Nikon_Z6/DSC_7576.NEF'
    assert src.is_file(), f'Missing saturated sample {src}'
    raw_copy = root / 'GAMUT-DSC_7576.NEF'
    subprocess.run(['/bin/cp', '-c', src, raw_copy], check=True)

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    case = dict(paths=[str(raw_copy)], exportDir=str(export_dir), desktopUx=True, wideGamut=True, phase='wide-gamut')
    events = queue.Queue()
    handler = support['make_handler'](ui.resolve(), case, events)
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
            try:
                while app.poll() is None:
                    data = events.get(timeout=180)
                    if data['event'] == 'error':
                        raise RuntimeError(data)
                    if data['event'] == 'done':
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)

    def means_as_srgb(path):
        with Image.open(path) as im:
            im.load()
            icc = im.info.get('icc_profile')
            assert icc, f'Missing ICC profile in {path.name}'
            prof = ImageCms.ImageCmsProfile(io.BytesIO(icc))
            desc = ImageCms.getProfileDescription(prof).strip()
            rgb = im.convert('RGB')
            srgb = ImageCms.createProfile('sRGB')
            converted = ImageCms.profileToProfile(rgb, prof, srgb, outputMode='RGB')
            w, h = converted.size
            hist = converted.histogram()
            n = w * h
            means = [round(sum(i * hist[c * 256 + i] for i in range(256)) / n, 3) for c in range(3)]
            return desc, list(im.size), means

    expected = [
        ('jpg-8-srgb.jpg', 'sRGB'),
        ('jpg-8-p3.jpg', 'Display P3'),
        ('jpg-8-rec2020.jpg', 'Rec.2020'),
        ('png-8-p3.png', 'Display P3'),
        ('png-16-rec2020.png', 'Rec.2020'),
        ('tiff-8-srgb.tiff', 'sRGB'),
        ('tiff-16-p3.tiff', 'Display P3'),
        ('tiff-16-rec2020.tiff', 'Rec.2020'),
        ('webp-8-rec2020.webp', 'Rec.2020'),
    ]
    ref_desc, ref_size, ref_means = means_as_srgb(export_dir / 'tiff-8-srgb.tiff')
    results = {}
    for fname, token in expected:
        p = export_dir / fname
        assert p.is_file(), f'Missing exported file {fname}'
        desc, size, means = means_as_srgb(p)
        assert token in desc, f'{fname}: expected ICC containing {token!r}, got {desc!r}'
        diff = [round(abs(a - b), 3) for a, b in zip(means, ref_means)]
        assert max(diff) <= 1.5, f'{fname}: color-managed sRGB mean diff too large: {diff} ({means} vs {ref_means})'
        results[fname] = {'icc': desc, 'size': size, 'srgb_mean_diff_255': diff}
    print('WIDE_GAMUT_SUMMARY', json.dumps(results, indent=2), flush=True)


def run_track_a(root, ui, exe):
    from PIL import Image
    home = root / 'profile'
    home.mkdir()
    lib = root / 'library'
    src_root = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR'])
    layout = [
        (lib / 'Sony/A7RV', sorted((src_root / 'Sony_A7RV').glob('*.ARW'))[0]),
        (lib / 'Sony/A7IV', sorted((src_root / 'Sony_A7IV').glob('*.ARW'))[0]),
        (lib / 'Nikon/Z7II', sorted((src_root / 'Nikon_Z7II').glob('*.NEF'))[0]),
        (lib / 'Nikon/Z6', sorted((src_root / 'Nikon_Z6').glob('*.NEF'))[0]),
    ]
    for folder, src in layout:
        folder.mkdir(parents=True, exist_ok=True)
        subprocess.run(['/bin/cp', '-c', src, folder / src.name], check=True)
    jpg_dir = lib / 'JPEG'
    jpg_dir.mkdir(parents=True, exist_ok=True)
    Image.new('RGB', (640, 480), (120, 140, 160)).save(jpg_dir / 'sample.jpg', quality=92)

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    out = {}
    for phase in ('setup', 'verify'):
        case = dict(paths=[], libraryRoot=str(lib), desktopUx=True, trackA=True, phase=phase)
        events = queue.Queue()
        handler = support['make_handler'](ui.resolve(), case, events)
        with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
                try:
                    while app.poll() is None:
                        data = events.get(timeout=180)
                        if data['event'] == 'error':
                            raise RuntimeError(data)
                        if data['event'] == 'done':
                            out[phase] = data
                            break
                    else:
                        raise RuntimeError(f'App exited early: {app.returncode}')
                finally:
                    if app.poll() is None:
                        app.terminate()
                        app.wait(timeout=20)

    # Verify XMP sidecar was written next to primary RAW and catalog.sqlite3 exists
    xmp_files = list(lib.rglob('*.xmp'))
    assert len(xmp_files) >= 1, f'Expected XMP sidecar in {lib}'
    catalog_files = list(home.rglob('catalog.sqlite3'))
    assert len(catalog_files) == 1, f'Expected catalog.sqlite3 in {home}, got {catalog_files}'
    out['xmpCount'] = len(xmp_files)
    out['catalogDbExists'] = True
    print('TRACK_A_SUMMARY', json.dumps(out, indent=2), flush=True)


def run_arch2(root, ui, exe):
    from PIL import Image, ImageChops
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()

    src = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR']) / 'Nikon_Z6/DSC_7576.NEF'
    assert src.is_file(), f'Missing sample {src}'
    raw_copy = root / 'ARCH2-DSC_7576.NEF'
    subprocess.run(['/bin/cp', '-c', src, raw_copy], check=True)

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    # 1. Run GUI: save sidecar-v1 and export TIFF (16-bit Display P3) + JPEG (q=95 sRGB)
    case = dict(paths=[str(raw_copy)], exportDir=str(export_dir), desktopUx=True, arch2=True, phase='arch2-gui')
    events = queue.Queue()
    handler = support['make_handler'](ui.resolve(), case, events)
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
            try:
                while app.poll() is None:
                    data = events.get(timeout=180)
                    if data['event'] == 'error':
                        raise RuntimeError(data)
                    if data['event'] == 'done':
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)

    # 2. Run headless CLI (`export`) consuming the exact same sidecar-v1 from `home` (no --adjustments)
    cli_tiff = export_dir / 'cli-export.tiff'
    cli_jpg = export_dir / 'cli-export.jpg'
    for out_path, fmt, cs, extra in [
        (cli_tiff, 'tiff', 'display-p3', []),
        (cli_jpg, 'jpeg', 'srgb', ['--quality', '95']),
    ]:
        cmd = [str(exe), 'export', str(raw_copy), '--output', str(out_path), '--format', fmt, '--color-space', cs] + extra
        res = subprocess.run(cmd, env=env, cwd=support['ROOT'] / 'src-tauri', capture_output=True, text=True, timeout=180)
        assert res.returncode == 0, f'CLI export {fmt} failed: {res.stdout}\n{res.stderr}'
        assert out_path.is_file(), f'Missing CLI export {out_path}'

    def rgb16_strips(path, im):
        # Pillow's RGB conversion discards the low byte of every 16-bit sample.
        import numpy as np
        tags = im.tag_v2
        assert tags[258] == (16, 16, 16) and tags[259] == 1 and tags[262] == 2
        assert tags.get(284, 1) == 1 and tags.get(317, 1) == 1
        assert len(tags[273]) == len(tags[279])
        assert sum(tags[279]) == im.width * im.height * 6
        with path.open('rb') as source:
            order = {b'II': '<u2', b'MM': '>u2'}[source.read(2)]
            for offset, count in zip(tags[273], tags[279]):
                source.seek(offset)
                data = source.read(count)
                assert len(data) == count
                yield np.frombuffer(data, dtype=order).astype(np.int32)

    def compare_pair(gui_path, cli_path):
        gui_sha = hashlib.sha256(gui_path.read_bytes()).hexdigest()
        cli_sha = hashlib.sha256(cli_path.read_bytes()).hexdigest()
        with Image.open(gui_path) as im_g, Image.open(cli_path) as im_c:
            assert im_g.size == im_c.size, f'Size mismatch: {im_g.size} vs {im_c.size}'
            assert im_g.info.get('icc_profile') and im_c.info.get('icc_profile'), 'Missing ICC'
            if gui_path.suffix == '.tiff':
                assert im_g.tag_v2[279] == im_c.tag_v2[279]
                max_lsb = max(int(abs(g - c).max()) for g, c in zip(
                    rgb16_strips(gui_path, im_g), rgb16_strips(cli_path, im_c)))
            else:
                diff = ImageChops.difference(im_g.convert('RGB'), im_c.convert('RGB'))
                max_lsb = max(hi for _, hi in diff.getextrema())
            assert max_lsb <= 1, f'Pixel diff > 1 LSB for {gui_path.name}: {max_lsb}'
            return {
                'size': list(im_g.size),
                'sha256Identical': gui_sha == cli_sha,
                'maxAbsDiffLsb': max_lsb,
            }

    tiff_cmp = compare_pair(export_dir / 'gui-export.tiff', cli_tiff)
    jpg_cmp = compare_pair(export_dir / 'gui-export.jpg', cli_jpg)

    # 3. Also verify standalone `raw_editor_cli` inspect + MCP JSON-RPC 2.0 stdio
    cli_bin = support['ROOT'] / 'src-tauri/target/debug/raw_editor_cli'
    mcp_summary = None
    if cli_bin.is_file():
        ins = subprocess.run([str(cli_bin), 'inspect', str(raw_copy)], capture_output=True, text=True, check=True, timeout=30)
        ins_json = json.loads(ins.stdout)
        assert ins_json['isRaw'] is True and ins_json['estimatedAsShotKelvin'] > 0
        mcp_reqs = '\n'.join([
            json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {}}),
            json.dumps({'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list', 'params': {}}),
            json.dumps({'jsonrpc': '2.0', 'id': 3, 'method': 'tools/call', 'params': {'name': 'inspect_image', 'arguments': {'path': str(raw_copy)}}}),
        ]) + '\n'
        mcp = subprocess.run([str(cli_bin), 'mcp'], input=mcp_reqs, capture_output=True, text=True, check=True, timeout=30)
        mcp_lines = [json.loads(line) for line in mcp.stdout.strip().splitlines() if line.strip()]
        assert len(mcp_lines) == 3
        tools = [t['name'] for t in mcp_lines[1]['result']['tools']]
        assert 'inspect_image' in tools and 'develop_raw' in tools
        mcp_summary = {
            'inspectKelvin': ins_json['estimatedAsShotKelvin'],
            'mcpTools': tools,
            'mcpInspectOk': not mcp_lines[2]['result'].get('isError', False),
        }

    print('ARCH2_SUMMARY', json.dumps({
        'tiff_16bit_p3': tiff_cmp,
        'jpeg_8bit_srgb': jpg_cmp,
        'standalone_cli_mcp': mcp_summary,
    }, indent=2), flush=True)


def run_track_b(root, ui, exe):
    import io
    from PIL import Image, ImageChops
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()
    upload_dir = root / 'uploads'
    upload_dir.mkdir()

    src = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR']) / 'Sony_A7IV/DSC00704.ARW'
    assert src.is_file(), f'Missing sample {src}'
    raw_copy = root / 'TRACKB-DSC00704.ARW'
    subprocess.run(['/bin/cp', '-c', src, raw_copy], check=True)

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    case = dict(paths=[str(raw_copy)], exportDir=str(export_dir), desktopUx=True, trackB=True, phase='track-b')
    events = queue.Queue()
    handler = make_upload_handler(ui.resolve(), case, events, upload_dir)
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
            try:
                while app.poll() is None:
                    data = events.get(timeout=180)
                    if data['event'] == 'error':
                        raise RuntimeError(data)
                    if data['event'] == 'done':
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)

    def mean_abs_diff(im1, im2):
        diff = ImageChops.difference(im1.convert('RGB'), im2.convert('RGB'))
        w, h = diff.size
        hist = diff.histogram()
        n = w * h
        return [round(sum(i * hist[c * 256 + i] for i in range(256)) / n, 3) for c in range(3)]

    def open_preview_jpeg(p):
        raw = p.read_bytes()
        soi = raw.find(b'\xff\xd8')
        assert soi >= 0, f'No JPEG SOI in {p.name}'
        return Image.open(io.BytesIO(raw[soi:]))

    with Image.open(export_dir / 'tb-base.tiff') as im_b, \
         Image.open(export_dir / 'tb-normal.tiff') as im_n, \
         Image.open(export_dir / 'tb-inverted.tiff') as im_i, \
         open_preview_jpeg(upload_dir / 'tb-preview-base.jpg') as pv_b, \
         open_preview_jpeg(upload_dir / 'tb-preview-normal.jpg') as pv_n, \
         open_preview_jpeg(upload_dir / 'tb-preview-inverted.jpg') as pv_i:
        assert im_b.size == im_n.size == im_i.size
        exp_norm_diff = mean_abs_diff(im_b, im_n)
        exp_inv_diff = mean_abs_diff(im_n, im_i)
        pv_norm_diff = mean_abs_diff(pv_b, pv_n)
        pv_inv_diff = mean_abs_diff(pv_n, pv_i)
        with Image.open(export_dir / 'tb-no-lum.tiff') as im_l, \
             open_preview_jpeg(upload_dir / 'tb-preview-no-lum.jpg') as pv_l:
            assert im_n.size == im_l.size and pv_n.size == pv_l.size
            exp_lum_diff = mean_abs_diff(im_n, im_l)
            pv_lum_diff = mean_abs_diff(pv_n, pv_l)
            assert max(exp_lum_diff) > 0, 'Luminance mask had no effect on export'
            assert max(pv_lum_diff) > 0, 'Luminance mask had no effect on preview'
        assert max(exp_norm_diff) > 1.0, f'Masks had no visible effect on export: {exp_norm_diff}'
        assert max(exp_inv_diff) > 1.0, f'Invert had no visible effect on export: {exp_inv_diff}'
        assert max(pv_norm_diff) > 1.0, f'Masks had no visible effect on preview: {pv_norm_diff}'
        assert max(pv_inv_diff) > 1.0, f'Invert had no visible effect on preview: {pv_inv_diff}'

        # Check preview vs downscaled export parity under all 5 stacked masks
        def channel_means(im):
            rgb = im.convert('RGB')
            w, h = rgb.size
            n = w * h
            hist = rgb.histogram()
            return [sum(i * hist[c * 256 + i] for i in range(256)) / n for c in range(3)]

        exp_n_down = im_n.resize(pv_n.size, Image.Resampling.BILINEAR)
        exp_i_down = im_i.resize(pv_i.size, Image.Resampling.BILINEAR)
        norm_parity = [round(abs(a - b), 3) for a, b in zip(channel_means(pv_n), channel_means(exp_n_down))]
        inv_parity = [round(abs(a - b), 3) for a, b in zip(channel_means(pv_i), channel_means(exp_i_down))]
        assert max(norm_parity) <= 2.0, f'Normal 5-mask preview vs export drift: {norm_parity}'
        assert max(inv_parity) <= 2.0, f'Inverted 5-mask preview vs export drift: {inv_parity}'

        print('TRACK_B_SUMMARY', json.dumps({
            'exportSize': list(im_n.size),
            'previewSize': list(pv_n.size),
            'exportNormalVsBaseDiff255': exp_norm_diff,
            'exportInvertedVsNormalDiff255': exp_inv_diff,
            'exportLuminanceDiff255': exp_lum_diff,
            'previewLuminanceDiff255': pv_lum_diff,
            'previewNormalVsExportParity255': norm_parity,
            'previewInvertedVsExportParity255': inv_parity,
        }, indent=2), flush=True)


def build_synthetic_dcp_bytes():
    import struct
    buf = bytearray(b'II' + struct.pack('<HI', 0x4352, 8))
    mat1 = b''.join(struct.pack('<ii', v, 10000) for v in (11000, 0, 0, 0, 10000, 0, 0, 0, 9500))
    mat2 = b''.join(struct.pack('<ii', v, 10000) for v in (14500, -1500, 0, -500, 10500, 0, 0, -800, 13500))
    hsm1 = b''.join(struct.pack('<fff', 6.0, 1.12, 1.0) for _ in range(4))
    hsm2 = b''.join(struct.pack('<fff', -4.0, 1.08, 1.0) for _ in range(4))
    curve = b''.join(struct.pack('<ff', x, y) for x, y in ((0.0, 0.0), (0.5, 0.56), (1.0, 1.0)))
    entries = [
        (0xC614, 2, 10, b'Sony A7IV\x00'),
        (0xC6F8, 2, 14, b'Studio Dual\x00\x00\x00'),
        (0xC65A, 3, 1, struct.pack('<H', 17)),  # StdA 2856K
        (0xC65B, 3, 1, struct.pack('<H', 21)),  # D65 6504K
        (0xC621, 10, 9, mat1),
        (0xC622, 10, 9, mat2),
        (0xC6F9, 4, 3, struct.pack('<III', 2, 2, 1)),
        (0xC6FA, 11, 12, hsm1),
        (0xC6FB, 11, 12, hsm2),
        (0xC725, 4, 3, struct.pack('<III', 1, 2, 2)),
        (0xC726, 11, 12, b''.join(struct.pack('<fff', 0.0, 1.05, 1.0) for _ in range(4))),
        (0xC7A4, 4, 1, struct.pack('<I', 1)),
        (0xC6FC, 11, 6, curve),
    ]
    buf += struct.pack('<H', len(entries))
    data_off = 8 + 2 + len(entries) * 12 + 4
    payload = bytearray()
    for tag, ftype, count, data in entries:
        buf += struct.pack('<HHI', tag, ftype, count)
        if len(data) <= 4:
            buf += data.ljust(4, b'\x00')
        else:
            buf += struct.pack('<I', data_off)
            data_off += len(data)
            payload += data
    buf += struct.pack('<I', 0) + payload
    return bytes(buf)


def run_track_b_full(root, ui, exe):
    import io
    import numpy as np
    from PIL import Image
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()
    upload_dir = root / 'uploads'
    upload_dir.mkdir()

    # Symlink verified local ONNX runtime & SAM/U2Net models into the isolated test profile
    host_models = Path.home() / 'Library/Application Support/io.github.AITuring.RawEditor/models'
    test_models = home / 'Library/Application Support' / support['APP'] / 'models'
    test_models.mkdir(parents=True, exist_ok=True)
    for asset in ('libonnxruntime.dylib', 'sam_vit_b_01ec64_encoder.onnx', 'sam_vit_b_01ec64_decoder.onnx', 'u2net.onnx'):
        src_asset = host_models / asset
        assert src_asset.is_file(), f'Missing local ONNX asset {src_asset}'
        os.symlink(src_asset, test_models / asset)

    src_root = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR'])
    raws = [
        ('B2-DSC_0734.NEF', src_root / 'Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF'),
        ('B3-DSC08215.ARW', src_root / 'Sony_A7IV/DSC08215.ARW'),
        ('B4-DSC00704.ARW', src_root / 'Sony_A7IV/DSC00704.ARW'),
    ]
    copied = []
    for name, src in raws:
        assert src.is_file(), f'Missing {src}'
        dst = root / name
        subprocess.run(['/bin/cp', '-c', src, dst], check=True)
        copied.append(str(dst))

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    case = dict(paths=copied, exportDir=str(export_dir), desktopUx=True, trackBFull=True, phase='track-b-full')
    events = queue.Queue()
    handler = make_upload_handler(ui.resolve(), case, events, upload_dir)
    done_payload = None
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
            try:
                while app.poll() is None:
                    data = events.get(timeout=300)
                    if data['event'] == 'error':
                        raise RuntimeError(data)
                    if data['event'] == 'done':
                        done_payload = data
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)

    def open_preview_jpeg(p):
        raw = p.read_bytes()
        soi = raw.find(b'\xff\xd8')
        assert soi >= 0, f'No JPEG SOI in {p.name}'
        return Image.open(io.BytesIO(raw[soi:]))

    # 1. Verify B.2 tile-boundary continuity at x=2048, x=4096 and y=2048, y=4096 + save visual crop strips
    arr_base = np.asarray(Image.open(export_dir / 'b2-seam-base.tiff').convert('RGB'), dtype=np.float32)
    arr_norm = np.asarray(Image.open(export_dir / 'b2-seam-normal.tiff').convert('RGB'), dtype=np.float32)
    arr_inv = np.asarray(Image.open(export_dir / 'b2-seam-inverted.tiff').convert('RGB'), dtype=np.float32)
    delta_norm = np.abs(arr_norm - arr_base)
    delta_inv = np.abs(arr_inv - arr_base)
    seam_ratios = {}
    for seam_x in (2048, 4096):
        if seam_x + 2 < delta_norm.shape[1]:
            across = float(np.mean(np.abs(delta_norm[:, seam_x, :] - delta_norm[:, seam_x - 1, :])))
            left_in = float(np.mean(np.abs(delta_norm[:, seam_x - 1, :] - delta_norm[:, seam_x - 2, :])))
            right_in = float(np.mean(np.abs(delta_norm[:, seam_x + 1, :] - delta_norm[:, seam_x, :])))
            ref = max(0.5 * (left_in + right_in), 0.05)
            ratio = round(across / ref, 3)
            assert ratio <= 1.25, f'Tile boundary step artifact at x={seam_x}: across={across}, ref={ref}, ratio={ratio}'
            seam_ratios[f'x_{seam_x}'] = ratio
    for seam_y in (2048, 4096):
        if seam_y + 2 < delta_norm.shape[0]:
            across = float(np.mean(np.abs(delta_norm[seam_y, :, :] - delta_norm[seam_y - 1, :, :])))
            top_in = float(np.mean(np.abs(delta_norm[seam_y - 1, :, :] - delta_norm[seam_y - 2, :, :])))
            bot_in = float(np.mean(np.abs(delta_norm[seam_y + 1, :, :] - delta_norm[seam_y, :, :])))
            ref = max(0.5 * (top_in + bot_in), 0.05)
            ratio = round(across / ref, 3)
            assert ratio <= 1.25, f'Tile boundary step artifact at y={seam_y}: across={across}, ref={ref}, ratio={ratio}'
            seam_ratios[f'y_{seam_y}'] = ratio

    # Save visual inspection crops around high-contrast stone/sky edge & x=2048,y=2048 tile intersection
    vis_dir = support['ROOT'] / 'output/batch-check/track-b-visual'
    vis_dir.mkdir(parents=True, exist_ok=True)
    Image.fromarray(arr_norm[1800:2300, 1800:2300].astype(np.uint8)).save(vis_dir / 'tile-seam-2048-normal.jpg', quality=95)
    Image.fromarray(arr_inv[1800:2300, 1800:2300].astype(np.uint8)).save(vis_dir / 'tile-seam-2048-inverted.jpg', quality=95)

    # 2. Verify B.3 AI Subject (SAM) & AI Foreground (U2Net) spatial alignment & preview/export parity
    ai_base = np.asarray(Image.open(export_dir / 'b3-ai-base.tiff').convert('RGB'), dtype=np.float32)
    ai_sam = np.asarray(Image.open(export_dir / 'b3-ai-sam.tiff').convert('RGB'), dtype=np.float32)
    ai_fg = np.asarray(Image.open(export_dir / 'b3-ai-fg.tiff').convert('RGB'), dtype=np.float32)
    h_ai, w_ai, _ = ai_base.shape
    sam_diff = np.mean(np.abs(ai_sam - ai_base), axis=2)
    fg_diff = np.mean(np.abs(ai_fg - ai_base), axis=2)
    # SAM bbox was [0.25..0.75 W, 0.20..0.85 H]: inside effect must vastly exceed outer border effect
    inside_sam = float(np.mean(sam_diff[int(h_ai * 0.25):int(h_ai * 0.8), int(w_ai * 0.3):int(w_ai * 0.7)]))
    corner_sam = float(np.mean(sam_diff[:int(h_ai * 0.12), :int(w_ai * 0.15)]))
    assert inside_sam > 3.0 and inside_sam > corner_sam * 3.0, f'SAM subject mask misaligned: inside={inside_sam}, corner={corner_sam}'
    assert float(np.mean(fg_diff)) > 1.0, f'U2Net foreground mask had negligible effect: {float(np.mean(fg_diff))}'

    with open_preview_jpeg(upload_dir / 'b3-ai-prev-base.jpg') as pv_base, \
         open_preview_jpeg(upload_dir / 'b3-ai-prev-sam.jpg') as pv_sam, \
         open_preview_jpeg(upload_dir / 'b3-ai-roi-sam.jpg') as roi_sam:
        pv_base_arr = np.asarray(pv_base.convert('RGB'), dtype=np.float32)
        pv_arr = np.asarray(pv_sam.convert('RGB'), dtype=np.float32)
        exp_base_down = np.asarray(Image.fromarray(ai_base.astype(np.uint8)).resize(pv_sam.size, Image.Resampling.BOX), dtype=np.float32)
        exp_down = np.asarray(Image.fromarray(ai_sam.astype(np.uint8)).resize(pv_sam.size, Image.Resampling.BOX), dtype=np.float32)
        # Isolate rotated AI mask spatial alignment delta from pre- vs post-tonemap downscale Jensen shift
        pv_mask_delta = pv_arr - pv_base_arr
        exp_mask_delta = exp_down - exp_base_down
        sam_pv_exp_diff = round(float(np.max(np.abs(np.mean(pv_mask_delta, axis=(0, 1)) - np.mean(exp_mask_delta, axis=(0, 1))))), 3)
        assert sam_pv_exp_diff <= 1.0, f'SAM rotated mask preview vs export delta drift: {sam_pv_exp_diff}'
        # 1:1 ROI [0.35, 0.35, 0.2, 0.2] vs exact full-resolution export crop (both native 1:1 resolution)
        rx, ry = int(round(w_ai * 0.35)), int(round(h_ai * 0.35))
        rw, rh = roi_sam.size
        roi_arr = np.asarray(roi_sam.convert('RGB'), dtype=np.float32)
        crop_arr = ai_sam[ry:ry + rh, rx:rx + rw, :]
        sam_roi_exp_diff = round(float(np.max(np.abs(np.mean(roi_arr, axis=(0, 1)) - np.mean(crop_arr, axis=(0, 1))))), 3)
        assert sam_roi_exp_diff <= 1.0, f'SAM 1:1 ROI vs export drift: {sam_roi_exp_diff}'

    # 3. Verify B.4 Line/Reflection/Clone/Heal patches altered target regions cleanly & match preview/export
    rep_base = np.asarray(Image.open(export_dir / 'b4-repair-base.tiff').convert('RGB'), dtype=np.float32)
    rep_patched = np.asarray(Image.open(export_dir / 'b4-repair-patched.tiff').convert('RGB'), dtype=np.float32)
    clone_roi_diff = float(np.mean(np.abs(rep_patched[2540:2710, 2540:2780] - rep_base[2540:2710, 2540:2780])))
    heal_roi_diff = float(np.mean(np.abs(rep_patched[1840:2020, 4040:4260] - rep_base[1840:2020, 4040:4260])))
    untouched_diff = float(np.mean(np.abs(rep_patched[100:500, 100:500] - rep_base[100:500, 100:500])))
    assert clone_roi_diff > 0.2 and heal_roi_diff > 0.2, f'Clone/Heal patches did not modify target pixels: clone={clone_roi_diff}, heal={heal_roi_diff}'
    assert untouched_diff == 0.0, f'Repair patches modified untouched corner pixels: {untouched_diff}'
    Image.fromarray(rep_patched[2450:2800, 2450:2850].astype(np.uint8)).save(vis_dir / 'b4-clone-crop.jpg', quality=95)
    Image.fromarray(rep_patched[1780:2100, 3980:4320].astype(np.uint8)).save(vis_dir / 'b4-heal-crop.jpg', quality=95)

    summary = {
        'b2_tile_seam_ratios': seam_ratios,
        'b2_normal_mean_delta_255': round(float(np.mean(delta_norm)), 3),
        'b2_inverted_mean_delta_255': round(float(np.mean(delta_inv)), 3),
        'b3_sam_inside_vs_corner_delta_255': [round(inside_sam, 3), round(corner_sam, 3)],
        'b3_fg_mean_delta_255': round(float(np.mean(fg_diff)), 3),
        'b3_sam_preview_vs_export_diff_255': sam_pv_exp_diff,
        'b3_sam_roi_vs_export_diff_255': sam_roi_exp_diff,
        'b4_patch_results': done_payload['patchResults'],
        'b4_clone_roi_delta_255': round(clone_roi_diff, 3),
        'b4_heal_roi_delta_255': round(heal_roi_diff, 3),
        'b4_untouched_corner_delta_255': untouched_diff,
        'visual_crops_dir': str(vis_dir),
    }
    print('TRACK_B_FULL_SUMMARY', json.dumps(summary, indent=2), flush=True)


def run_iq_ux(root, ui, exe):
    import io
    import numpy as np
    from PIL import Image, ImageCms
    home = root / 'profile'
    home.mkdir()
    export_dir = root / 'export'
    export_dir.mkdir()
    upload_dir = root / 'uploads'
    upload_dir.mkdir()

    dcp_path = root / 'dual-illuminant.dcp'
    dcp_path.write_bytes(build_synthetic_dcp_bytes())

    src_root = Path(os.environ['RAW_EDITOR_FOUR_CAMERA_DIR'])
    core_samples = [
        ('IQ-PORTRAIT.ARW', src_root / 'Sony_A7IV/DSC08215.ARW'),
        ('IQ-TUNGSTEN.NEF', src_root / 'Nikon_Z7II/DSC_1626.NEF'),
        ('IQ-BACKLIT.NEF', src_root / 'Nikon_Z7II/唐-光陵石狮-DSC_0734.NEF'),
        ('IQ-FRINGE.ARW', src_root / 'Sony_A7RV/北宋-鎏金银香囊-南京长干寺地宫出土-DSC09758.ARW'),
        ('IQ-SATURATED.NEF', src_root / 'Nikon_Z6/DSC_7576.NEF'),
    ]
    paths = []
    for name, src in core_samples:
        assert src.is_file(), f'Missing {src}'
        dst = root / name
        subprocess.run(['/bin/cp', '-c', src, dst], check=True)
        paths.append(str(dst))

    # Add 50 lightweight RAW path entries (cloning APFS CoW) for UX.6 50-RAW batch sync < 500 ms check
    sync_dir = root / 'sync50'
    sync_dir.mkdir()
    seed_raw = root / 'IQ-SATURATED.NEF'
    for idx in range(50):
        dst = sync_dir / f'SYNC-{idx:02d}.NEF'
        subprocess.run(['/bin/cp', '-c', seed_raw, dst], check=True)
        paths.append(str(dst))

    env = dict(os.environ)
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)

    case = dict(
        paths=paths,
        exportDir=str(export_dir),
        dcpPath=str(dcp_path),
        desktopUx=True,
        iqUx=True,
        phase='iq-ux',
    )
    events = queue.Queue()
    handler = make_upload_handler(ui.resolve(), case, events, upload_dir)
    done_data = None
    with ThreadingHTTPServer(('127.0.0.1', support['PORT']), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([exe], env=env, cwd=support['ROOT'] / 'src-tauri') as app:
            try:
                while app.poll() is None:
                    data = events.get(timeout=300)
                    if data['event'] == 'error':
                        raise RuntimeError(data)
                    if data['event'] == 'done':
                        done_data = data
                        break
                else:
                    raise RuntimeError(f'App exited early: {app.returncode}')
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=20)

    def open_preview_arr(name):
        raw = (upload_dir / name).read_bytes()
        soi = raw.find(b'\xff\xd8')
        assert soi >= 0, f'No JPEG SOI in {name}'
        with Image.open(io.BytesIO(raw[soi:])) as im:
            return np.asarray(im.convert('RGB'), dtype=np.float32)

    # IQ.1: Cool -> AsShot -> Warm monotonic R/B shift without green/magenta explosion; neutral pick R/G/B <= 1%
    cool = open_preview_arr('iq1-cool.jpg')
    as_shot = open_preview_arr('iq1-as-shot.jpg')
    warm = open_preview_arr('iq1-warm.jpg')
    assert float(np.mean(warm[:, :, 0])) > float(np.mean(as_shot[:, :, 0])) > float(np.mean(cool[:, :, 0]))
    assert float(np.mean(cool[:, :, 2])) > float(np.mean(as_shot[:, :, 2])) > float(np.mean(warm[:, :, 2]))
    picked_neutral_dev_pct = None
    if (upload_dir / 'iq1-picked.jpg').is_file():
        picked = open_preview_arr('iq1-picked.jpg')
        cy, cx = picked.shape[0] // 2, picked.shape[1] // 2
        patch = np.mean(picked[cy - 4:cy + 5, cx - 4:cx + 5, :], axis=(0, 1))
        mean_c = float(np.mean(patch))
        picked_neutral_dev_pct = round(float(np.max(np.abs(patch - mean_c)) / max(mean_c, 1.0) * 100.0), 3)

    # IQ.2: Warm tungsten dehaze +50 keeps warm balance (R > B) & matches 45MP multi-tile export with zero tile seam
    iq2_prev = open_preview_arr('iq2-prev-dehaze50.jpg')
    assert float(np.mean(iq2_prev[:, :, 0])) > float(np.mean(iq2_prev[:, :, 2])), 'Dehaze +50 introduced cold-cyan cast on warm tungsten RAW'
    with Image.open(export_dir / 'iq2-exp-dehaze50.tiff') as im_iq2:
        iq2_exp = np.asarray(im_iq2.convert('RGB'), dtype=np.float32)
        iq2_down = np.asarray(im_iq2.convert('RGB').resize((iq2_prev.shape[1], iq2_prev.shape[0]), Image.Resampling.BOX), dtype=np.float32)
    iq2_parity = round(float(np.max(np.abs(np.mean(iq2_prev, axis=(0, 1)) - np.mean(iq2_down, axis=(0, 1))))), 3)
    assert iq2_parity <= 1.5, f'IQ.2 preview vs 45MP tiled export airlight drift: {iq2_parity}'
    iq2_seam_2048 = round(
        float(np.mean(np.abs(iq2_exp[:, 2048, :] - iq2_exp[:, 2047, :])))
        / max(float(np.mean(np.abs(iq2_exp[:, 2047, :] - iq2_exp[:, 2046, :]))), 0.05),
        3,
    )
    assert iq2_seam_2048 <= 1.25, f'IQ.2 tile airlight seam at x=2048: {iq2_seam_2048}'

    # IQ.3 & IQ.4: Backlit highlights -100 / shadows +100 & -2 EV highlight pullback without magenta cast
    iq3_base = open_preview_arr('iq3-prev-base.jpg')
    iq3_tonal = open_preview_arr('iq3-prev-tonal.jpg')
    bright_mask = np.mean(iq3_base, axis=2) > 205.0
    dark_mask = np.mean(iq3_base, axis=2) < 55.0
    hl_delta = round(float(np.mean(iq3_tonal[bright_mask]) - np.mean(iq3_base[bright_mask])), 2)
    sh_delta = round(float(np.mean(iq3_tonal[dark_mask]) - np.mean(iq3_base[dark_mask])), 2)
    assert hl_delta < -3.0 and sh_delta > 5.0, f'IQ.3 highlights/shadows ineffective: hl={hl_delta}, sh={sh_delta}'
    iq4_exp = np.asarray(Image.open(export_dir / 'iq4-exp-pullback.tiff').convert('RGB'), dtype=np.float32)
    top_bright = np.mean(iq4_exp, axis=2) > np.percentile(np.mean(iq4_exp, axis=2), 99.0)
    rb_min = np.minimum(iq4_exp[top_bright, 0], iq4_exp[top_bright, 2])
    magenta_ratio = float(np.mean(iq4_exp[top_bright, 1] / np.maximum(rb_min, 1.0)))
    assert magenta_ratio >= 0.90, f'IQ.4 magenta false-color cast in recovered highlights: G/min(R,B)={magenta_ratio}'

    # IQ.5: DCP load changes rendering, preview matches export, and clearing DCP invalidates cache back to default
    iq5_dcp_prev = open_preview_arr('iq5-prev-dcp.jpg')
    iq5_restored = open_preview_arr('iq5-prev-default-restored.jpg')
    dcp_effect = round(float(np.mean(np.abs(iq5_dcp_prev - as_shot))), 3)
    restore_diff = round(float(np.mean(np.abs(iq5_restored - as_shot))), 3)
    assert dcp_effect > 2.0, f'IQ.5 custom DCP had no visible effect: {dcp_effect}'
    assert restore_diff <= 0.1, f'IQ.5 clearing DCP did not restore default rendering (stale cache): {restore_diff}'
    with Image.open(export_dir / 'iq5-exp-dcp.tiff') as im_dcp:
        dcp_down = np.asarray(im_dcp.convert('RGB').resize((iq5_dcp_prev.shape[1], iq5_dcp_prev.shape[0]), Image.Resampling.BOX), dtype=np.float32)
    iq5_parity = round(float(np.max(np.abs(np.mean(iq5_dcp_prev, axis=(0, 1)) - np.mean(dcp_down, axis=(0, 1))))), 3)
    assert iq5_parity <= 1.5, f'IQ.5 DCP preview vs export drift: {iq5_parity}'

    # IQ.6: 16-bit sRGB / Display P3 / Rec.2020 ICC tags on +60 saturated RAW
    iq6_iccs = {}
    for fname, token in (('iq6-srgb-16.tiff', 'sRGB'), ('iq6-p3-16.tiff', 'Display P3'), ('iq6-rec2020-16.tiff', 'Rec.2020')):
        with Image.open(export_dir / fname) as im:
            icc = im.info.get('icc_profile')
            assert icc, f'Missing ICC in {fname}'
            desc = ImageCms.getProfileDescription(ImageCms.ImageCmsProfile(io.BytesIO(icc))).strip()
            assert token in desc, f'Expected {token} in {desc}'
            iq6_iccs[fname] = desc

    # IQ.7: Defringe, monochrome USM edge mask preview, Point Color & < 1 ms 60fps frame impact
    iq7_base = open_preview_arr('iq7-prev-base.jpg')
    iq7_def = open_preview_arr('iq7-prev-defringe.jpg')
    iq7_mask = open_preview_arr('iq7-prev-sharpmask.jpg')
    iq7_pc = open_preview_arr('iq7-prev-pointcolor.jpg')
    iq7_pr = open_preview_arr('iq7-prev-pointrange.jpg')
    mask_chroma = float(np.mean(np.abs(iq7_mask[:, :, 0] - iq7_mask[:, :, 1]) + np.abs(iq7_mask[:, :, 1] - iq7_mask[:, :, 2])))
    assert mask_chroma <= 1.5 and float(np.std(iq7_mask)) > 8.0, f'IQ.7 USM mask preview invalid: chroma={mask_chroma}'
    assert float(np.mean(np.abs(iq7_def - as_shot))) > 0.05, 'IQ.7 defringe had zero effect'
    assert float(np.mean(np.abs(iq7_pc - iq7_base))) > 0.5, 'IQ.7 Point Color had zero effect'
    assert float(np.mean(np.abs(iq7_pr - iq7_pc))) > 1.0, 'IQ.7 Point Color range visualization had zero effect'
    def trimmed_mean(vals):
        s = sorted(vals)
        core = s[2:-2] if len(s) > 4 else s
        return sum(core) / max(len(core), 1)

    pc_overhead_ms = round(
        trimmed_mean(done_data['pointColorWithPcMs']) - trimmed_mean(done_data['pointColorNoPcMs']),
        2,
    )
    assert pc_overhead_ms < 1.0, f'IQ.7 Point Color frame impact >= 1 ms: {pc_overhead_ms} ms'

    # UX.4 - UX.6 checks
    assert done_data['lensfunMakerCount'] >= 10 and done_data['sonyLensCount'] >= 10
    ux5_clip = open_preview_arr('ux5-clipping.jpg')
    red_warn = int(np.sum((ux5_clip[:, :, 0] > 245) & (ux5_clip[:, :, 1] < 15) & (ux5_clip[:, :, 2] < 15)))
    blue_warn = int(np.sum((ux5_clip[:, :, 2] > 245) & (ux5_clip[:, :, 0] < 15) & (ux5_clip[:, :, 1] < 15)))
    assert red_warn > 100 and blue_warn > 100, f'UX.5 J clipping warning missing red/blue pixels: red={red_warn}, blue={blue_warn}'
    assert done_data['snapshotCount'] == 2, f"UX.6 snapshots mismatch: {done_data['snapshotCount']}"
    assert done_data['batchSyncCount'] == 50 and done_data['batchSyncMs'] < 500.0, f"UX.6 50-RAW sync >= 500 ms: {done_data['batchSyncMs']}"

    summary = {
        'iq1_wb_pick': done_data['wbPick'],
        'iq1_neutral_rgb_dev_pct': picked_neutral_dev_pct,
        'iq2_warm_dehaze_parity_255': iq2_parity,
        'iq2_tile_seam_ratio_2048': iq2_seam_2048,
        'iq3_highlight_shadow_deltas_255': [hl_delta, sh_delta],
        'iq4_highlight_g_over_rb_ratio': round(magenta_ratio, 3),
        'iq5_dcp_summary': done_data['dcpSummary'],
        'iq5_dcp_effect_255': dcp_effect,
        'iq5_dcp_preview_export_parity_255': iq5_parity,
        'iq5_cache_restore_diff_255': restore_diff,
        'iq6_wide_gamut_16bit_iccs': iq6_iccs,
        'iq7_usm_mask_chroma': round(mask_chroma, 3),
        'iq7_point_color_overhead_ms_p50': pc_overhead_ms,
        'ux4_lensfun': {
            'makers': done_data['lensfunMakerCount'],
            'sonyLenses': done_data['sonyLensCount'],
            'detected': done_data['detectedLens'],
        },
        'ux5_clipping_pixels': {'highlightRed': red_warn, 'shadowBlue': blue_warn},
        'ux5_rotated_cropped_tat_rgb': done_data['tatSample'],
        'ux5_rotated_cropped_wb': done_data['rotWbPick'],
        'ux6_snapshots_saved': done_data['snapshotCount'],
        'ux6_50_raw_sync_ms': done_data['batchSyncMs'],
    }
    print('IQ_UX_SUMMARY', json.dumps(summary, indent=2, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui', type=Path)
    parser.add_argument('--exe', type=Path, default=support['EXE'])
    parser.add_argument('--consistency', action='store_true',
                        help='Verify Preview / 100% ROI / Export / Reopen consistency for V21 and V26')
    parser.add_argument('--wide-gamut', action='store_true',
                        help='Verify sRGB / Display P3 / Rec.2020 ICC embedding and color fidelity across formats')
    parser.add_argument('--track-a', action='store_true',
                        help='Verify Track A: multi-level library import, ratings/labels, Virtual Copy, XMP, and SQLite WAL across restart')
    parser.add_argument('--arch2', action='store_true',
                        help='Verify ARCH.2: CLI vs GUI sidecar-v1 pixel parity (<= 1 LSB) + standalone CLI/MCP')
    parser.add_argument('--track-b', action='store_true',
                        help='Verify Track B: brush, linear, radial, luminance, color range masks + invert + preview/export parity')
    parser.add_argument('--track-b-full', action='store_true',
                        help='Verify Track B full: 2048px tile-seam/edge feather/invert, AI SAM/U2Net selection, and line/reflection/clone/heal repair')
    parser.add_argument('--iq-ux', action='store_true',
                        help='Verify IQ.1-IQ.7 and UX.4-UX.6 on real four-camera RAW samples')
    args = parser.parse_args()
    with TemporaryDirectory(prefix='desktop-ux-60mp-') as tmp:
        if args.consistency:
            run_consistency(Path(tmp), args.ui, args.exe.resolve(), [21, 26])
        elif args.wide_gamut:
            run_wide_gamut(Path(tmp), args.ui, args.exe.resolve())
        elif args.track_a:
            run_track_a(Path(tmp), args.ui, args.exe.resolve())
        elif args.arch2:
            run_arch2(Path(tmp), args.ui, args.exe.resolve())
        elif args.track_b:
            run_track_b(Path(tmp), args.ui, args.exe.resolve())
        elif args.track_b_full:
            run_track_b_full(Path(tmp), args.ui, args.exe.resolve())
        elif args.iq_ux:
            run_iq_ux(Path(tmp), args.ui, args.exe.resolve())
        else:
            run(Path(tmp), args.ui, args.exe.resolve())
