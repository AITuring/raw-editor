"""Run with the isolated macOS dev binary described in four-camera-v21.md."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import subprocess
from tempfile import TemporaryDirectory
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / 'src-tauri/target/debug/raw-editor-batch-test'
APP = 'io.github.AITuring.RawEditor.BatchTest'
PORT = 17429


def fixtures():
    for var, name, stride in [('RAW_EDITOR_FOUR_CAMERA_DIR', 'four-camera-raw', 7),
                              ('RAW_EDITOR_EXTRA_CAMERA_DIR', 'four-camera-extra-40', 1)]:
        manifest = ROOT / 'tests/acceptance' / (name + '.json')
        for item in json.loads(manifest.read_text())['samples'][::stride]:
            yield Path(os.environ[var]) / item['relativePath']


def committed(home, check_unstarted=False):
    rows = {}
    base = home / 'Library/Application Support' / APP / 'sidecars-v1'
    for path in base.glob('*/*/primary.rrdata'):
        data = path.read_bytes()
        obj = json.loads(data)
        edits = obj.get('adjustments') or {}
        if obj.get('lastAutoBatch'):
            assert edits['processVersion'] == 26
            for key in ('exposure', 'contrast', 'highlights', 'shadows', 'whites', 'blacks'):
                assert isinstance(edits[key], (float, int))
            rows[path] = (hashlib.sha256(data).hexdigest(), path.stat().st_mtime_ns, edits['exposure'], obj)
        elif check_unstarted:
            assert 'exposure' not in edits, 'Auto Sync changed an unstarted photo'
    return rows


def make_handler(ui, case, events):
    class Handler(SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(ui), **kwargs)

        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path != '/case.json':
                return super().do_GET()
            data = json.dumps(case).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Cache-Control', 'no-store')
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            if self.path != '/event' or self.headers.get('Origin') != f'http://localhost:{PORT}':
                self.send_error(403)
                return
            data = json.loads(self.rfile.read(min(int(self.headers['Content-Length']), 8000)))
            self.send_response(204)
            self.end_headers()
            events.put(data)

    return Handler


def monitor(app, home, events, case, previous):
    last = 0
    started = time.monotonic()
    ready = False
    initial = case['phase'] == 'start'
    count = len(case['paths'])
    while True:
        if app.poll() is not None:
            raise RuntimeError(f'Test app exited {app.returncode}')
        if time.monotonic() - started > (960 if ready else 200):
            raise TimeoutError(case['phase'])
        try:
            data = events.get(timeout=0.025 if initial else 0.5)
            print('UI', data, flush=True)
            action = data['event']
            if action == 'error':
                raise RuntimeError(data)
            if action == 'editor':
                assert data['autoSync']
            if action == 'cancelled':
                rows = committed(home, check_unstarted=True)
                assert len(rows) == 1 and data['remaining'] == count - 1
                if case['editor']:
                    assert next(iter(rows.values()))[2] == data['exposure']
            if action == 'offered':
                assert not initial and committed(home) == previous
                assert data['remaining'] in (count - len(previous), count - len(previous) + 1)
            if action in ('resumed', 'offered'):
                ready = True
            if action == 'done':
                assert not initial and ready
                rows = committed(home)
                assert len(rows) == count
                for path, value in previous.items():
                    if value != rows[path]:
                        current = rows[path]
                        changed = [key for key in value[3].keys() | current[3].keys()
                                   if value[3].get(key) != current[3].get(key)]
                        print('CHANGED', path.parent.name, value[:3], current[:3], changed, flush=True)
                assert all(rows[path] == value for path, value in previous.items()), 'Rewrote a committed file'
                distinct = len({row[2] for row in rows.values()})
                assert distinct > min(10, count // 2)
                print('PASS', len(rows), 'unchanged', len(previous), 'distinct EV', distinct, flush=True)
                return rows
        except queue.Empty:
            pass
        if ready:
            rows = committed(home)
            if len(rows) != last:
                last = len(rows)
                print('SAVED', last, flush=True)
            if initial and last >= 4:
                # Interrupt our own disposable child as soon as a sidecar is committed.
                app.kill()
                app.wait()
                previous = committed(home)
                print('INTERRUPTED', len(previous), flush=True)
                return previous


def run(root, ui, options):
    editor, quick = options.editor, options.quick
    sync_only = options.sync_only or options.cold_sync
    delivery = options.delivery or sync_only or options.formats_only
    events = queue.Queue()
    case = {'phase': 'start', 'paths': [], 'editor': editor}
    inputs = list(fixtures())
    assert len(inputs) == len(set(inputs)) == 50
    # Clone on APFS. The test must never touch user settings or adjacent sidecars.
    if delivery:
        import delivery_check
        case['delivery'] = delivery_check.prepare(root, options.formats_only)
        case['formatsOnly'] = options.formats_only
        case['syncOnly'] = sync_only
        case['cold'] = options.cold_sync
        case['editor'] = True
    for index, src in enumerate(inputs[:6] if quick or (editor and not delivery) else inputs):
        target = root / f'{index:02}-{src.name}'
        if delivery:
            target = delivery_check.seed(root, target, index)
        subprocess.run(['/bin/cp', '-c', src, target], check=True)
        case['paths'].append(str(target))
    home = root / 'profile'
    home.mkdir()
    env = dict(os.environ, RAYON_NUM_THREADS='5')
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)
    with ThreadingHTTPServer(('127.0.0.1', PORT), make_handler(ui, case, events)) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        previous = {}
        for phase in (['start'] if delivery else ['start', 'restart']):
            case['phase'] = phase
            with subprocess.Popen([options.exe], env=env, cwd=ROOT/'src-tauri') as app:
                try:
                    if delivery:
                        return delivery_check.monitor(app, home, events, case, APP)
                    previous = monitor(app, home, events, case, previous)
                finally:
                    if app.poll() is None:
                        app.terminate()
                        app.wait(timeout=15)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui', type=Path, help='Test-only bundle directory')
    parser.add_argument('--exe', type=Path, default=EXE, help='Isolated desktop test executable')
    parser.add_argument('--editor', action='store_true', help='Test six files with the first open in Develop')
    parser.add_argument('--formats-only', action='store_true', help='Run just the six paired format checks after sync')
    parser.add_argument('--cold-sync', action='store_true', help='Include first-use legacy migration in the sync test')
    parser.add_argument('--sync-only', action='store_true', help='Verify just the timed settings transfer')
    parser.add_argument('--delivery', action='store_true', help='Sync settings and export through the editor')
    parser.add_argument('--quick', action='store_true', help='Test the library workflow with six files')
    options = parser.parse_args()
    options.exe = options.exe.resolve()
    with TemporaryDirectory(prefix='batch-recovery-') as tmp:
        run(Path(tmp), options.ui.resolve(), options)
