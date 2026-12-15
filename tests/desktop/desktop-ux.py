"""Benchmark 60MP Sony A7R V desktop experience (switch, drag, 100% ROI, export, peak RSS)."""
import argparse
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
from http.server import ThreadingHTTPServer

support = runpy.run_path(str(Path(__file__).with_name('auto-batch.py')))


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


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui', type=Path)
    parser.add_argument('--exe', type=Path, default=support['EXE'])
    args = parser.parse_args()
    with TemporaryDirectory(prefix='desktop-ux-60mp-') as tmp:
        run(Path(tmp), args.ui, args.exe.resolve())
