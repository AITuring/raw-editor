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

    summary = {
        'embedded_ms_p50': round(percentile(emb, 0.5), 2),
        'embedded_ms_p95': round(percentile(emb, 0.95), 2),
        'cold_load_60mp_ms': results['cold-load']['ms'],
        'prefetched_load_60mp_ms': results['prefetched-load']['ms'],
        'prefetch_hit': results['prefetched-load']['cached'],
        'rapid_slider_ms_p50': round(percentile(rapid, 0.5), 2),
        'rapid_slider_ms_p95': round(percentile(rapid, 0.95), 2),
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


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui', type=Path)
    parser.add_argument('--exe', type=Path, default=support['EXE'])
    parser.add_argument('--consistency', action='store_true',
                        help='Verify Preview / 100% ROI / Export / Reopen consistency for V21 and V26')
    args = parser.parse_args()
    with TemporaryDirectory(prefix='desktop-ux-60mp-') as tmp:
        if args.consistency:
            run_consistency(Path(tmp), args.ui, args.exe.resolve(), [21, 26])
        else:
            run(Path(tmp), args.ui, args.exe.resolve())
