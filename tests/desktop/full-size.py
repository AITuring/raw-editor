"""Run on macOS with the isolated desktop binary and test bundle from batch-delivery.md."""
import argparse
from contextlib import nullcontext
from export_volume import ExportVolume
import hashlib
import json
import os
from pathlib import Path
import queue
import resource
import runpy
import subprocess
from tempfile import TemporaryDirectory
import threading
import time
from http.server import ThreadingHTTPServer

support = runpy.run_path(str(Path(__file__).with_name('auto-batch.py')))


def snapshot(out):
    return {p.name: (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest())
            for p in out.glob('*.jpg') if p.is_file()}


def run(root, ui, options, disk):
    home = root / 'profile'
    home.mkdir()
    out = (disk.mount if disk else root) / '成片'
    out.mkdir()
    if options.disk_full:
        disk.fill()
    paths = []
    inputs = list(support['fixtures']())
    indices = [4, 9, 40, 42] if options.low_iso else [2, 3, 4, 10]
    if options.high_iso or options.high_repeat:
        indices = [8, 6, 10, 32]
    if options.high_repeat:
        indices *= 3
    for ordinal, index in enumerate(range(50) if options.all else indices):
        src = inputs[index]
        repeat = f'-round{1 + ordinal // 4}' if options.high_repeat else ''
        dest = root / f'RAW-{index}{repeat}{src.suffix}'
        subprocess.run(['/bin/cp', '-c', src, dest], check=True)
        edits = dict(processVersion=options.process_version, exposure=0.35, shadows=14, contrast=9, temperature=5)
        if options.masked:
            edits['masks'] = [
                {
                    'id': 'mask-lum',
                    'name': 'Shadows Lift',
                    'visible': True,
                    'invert': False,
                    'opacity': 100.0,
                    'adjustments': {'exposure': 0.45, 'shadows': 22, 'temperature': 8},
                    'subMasks': [{
                        'id': 'sub-lum',
                        'type': 'luminance',
                        'visible': True,
                        'mode': 'additive',
                        'parameters': {
                            'targetX': -10000,
                            'targetY': -10000,
                            'targetLum': 35,
                            'tolerance': 30,
                            'feather': 40,
                        },
                    }],
                },
                {
                    'id': 'mask-radial',
                    'name': 'Center Accent',
                    'visible': True,
                    'invert': False,
                    'opacity': 85.0,
                    'adjustments': {'contrast': 12, 'highlights': -18},
                    'subMasks': [{
                        'id': 'sub-radial',
                        'type': 'radial',
                        'visible': True,
                        'mode': 'additive',
                        'parameters': {
                            'centerX': 2500.0,
                            'centerY': 1800.0,
                            'radiusX': 1800.0,
                            'radiusY': 1200.0,
                            'rotation': 12.0,
                            'feather': 0.5,
                        },
                    }],
                },
            ]
        Path(str(dest)+'.rrdata').write_text(json.dumps(dict(version=1,adjustments=edits)))
        paths.append(str(dest))
    env = dict(os.environ)
    if options.cpu_rgb:
        env['RAW_EDITOR_CPU_RGB'] = '1'
    else:
        env.pop('RAW_EDITOR_CPU_RGB', None)
    if options.system_threads:
        env.pop('RAYON_NUM_THREADS', None)
    else:
        env['RAYON_NUM_THREADS'] = '5'
    for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home)
    case = dict(paths=paths, fullSize=str(out), phase='full-size',
                format=options.format, bitDepth=options.bit_depth)
    events = queue.Queue()
    handler = support['make_handler'](ui.resolve(), case, events)
    previous = {}
    blockers = [out / '3-RAW-4.jpg', out / '4-RAW-10.jpg']
    with ThreadingHTTPServer(('127.0.0.1',support['PORT']),handler) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        phases = ['full-size']
        if options.recovery:
            phases = ['interrupt','resume']
        elif options.cancel:
            phases = ['cancel']
        elif options.disk_full:
            phases = ['full-disk','restored']
        elif options.disconnect:
            phases = ['interrupt','offline','restored']
        for phase in phases:
            case['phase'] = phase
            with subprocess.Popen([options.exe],env=env,cwd=support['ROOT']/'src-tauri') as app:
                try:
                    start = time.monotonic()
                    while app.poll() is None:
                        data = events.get(timeout=360)
                        action = data['event']
                        if action == 'begin':
                            start = time.monotonic()
                        print('UI',round(time.monotonic()-start,2),data,flush=True)
                        if action == 'error':
                            raise RuntimeError(data)
                        if phase == 'interrupt' and action == 'progress':
                            app.kill()
                            app.wait(timeout=20)
                            previous = snapshot(out)
                            assert list(previous) == ['1-RAW-2.jpg'], previous
                            if options.disconnect:
                                # Exercise the backup plan and put a different directory
                                # at the exact same path while the real volume is offline.
                                plans = list(home.rglob('export-jobs-v1/*/plan.json'))
                                assert len(plans) == 1 and plans[0].with_name('plan.backup.json').exists()
                                plans[0].write_text('{')
                                disk.detach()
                                out.mkdir()
                                break
                            for path in blockers:
                                path.mkdir()
                            # Later edits must not alter the ongoing export recipe.
                            for path in home.rglob('primary.rrdata'):
                                obj = json.loads(path.read_text())
                                obj['adjustments']['exposure'] = -3
                                path.write_text(json.dumps(obj))
                            break
                        if action == 'blocked':
                            assert options.disconnect and not any(out.iterdir())
                            app.terminate()
                            app.wait(timeout=20)
                            out.rmdir()
                            disk.attach()
                            assert snapshot(out) == previous
                            break
                        if action == 'paused':
                            assert options.disk_full and not any(out.iterdir())
                            disk.filler.unlink()
                            break
                        if action == 'restored':
                            assert data['completed'] == len(previous)
                        if action in ('fix','retried','done'):
                            current = snapshot(out)
                            assert previous.items() <= current.items(), 'Completed image changed'
                            previous = current
                            if action == 'fix':
                                assert len(current)==2
                                for path in blockers:
                                    path.rmdir()
                                case['ready'] = True
                            elif action == 'retried':
                                assert len(current)==3 and blockers[0].is_file() and not blockers[1].exists()
                            else:
                                break
                    else:
                        raise RuntimeError(app.returncode)
                finally:
                    if app.poll() is None:
                        app.terminate()
                        app.wait(timeout=20)
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    print('STATS',dict(ms=data['ms'],maxRssBytes=usage.ru_maxrss,
                       cpu=round(usage.ru_utime+usage.ru_stime,3)),flush=True)
    from PIL import Image
    files = sorted(out.iterdir())
    assert len(files)==(1 if options.cancel else len(paths)), files
    assert not list(home.rglob('export-jobs-v1/*/plan*.json'))
    expected_pil_format = {'jpg': 'JPEG', 'png': 'PNG', 'tiff': 'TIFF', 'webp': 'WEBP'}
    for path in files:
        if options.format == 'jxl':
            raw_bytes = path.read_bytes()
            assert len(raw_bytes) > 100_000, f'Unexpectedly small JXL: {path.name} ({len(raw_bytes)} bytes)'
            assert raw_bytes.startswith(b'\xff\x0a') or raw_bytes.startswith(b'\x00\x00\x00\x0cJXL '), f'Bad JXL header: {path.name}'
            print('IMAGE', path.name, f'jxl({len(raw_bytes)}B)', hashlib.sha256(raw_bytes).hexdigest(), flush=True)
        else:
            with Image.open(path) as im:
                im.load()
                assert im.format == expected_pil_format[options.format] and max(im.size) >= 5000 and im.info.get('icc_profile'), (
                    path.name, im.format, im.size, bool(im.info.get('icc_profile')))
                print('IMAGE', path.name, im.size, hashlib.sha256(path.read_bytes()).hexdigest(), flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui',type=Path)
    parser.add_argument('--exe', type=Path, default=support['EXE'])
    parser.add_argument('--cpu-rgb', action='store_true', help='Keep Bayer backend but force CPU RGB filters')
    parser.add_argument('--system-threads', action='store_true',
                        help='Use the app default Rayon pool instead of the five-thread reference setup')
    parser.add_argument('--process-version', type=int, default=26,
                        help='RAW processVersion written into test sidecars (default: 26)')
    parser.add_argument('--masked', action='store_true',
                        help='Attach luminance range and radial gradient local masks to every photo')
    parser.add_argument('--format', choices=('jpg', 'png', 'tiff', 'webp', 'jxl'), default='jpg',
                        help='Output format (default: jpg)')
    parser.add_argument('--bit-depth', type=int, choices=(8, 16), default=8,
                        help='Output bit depth (default: 8)')
    mode=parser.add_mutually_exclusive_group()
    mode.add_argument('--recovery',action='store_true')
    mode.add_argument('--disk-full',action='store_true')
    mode.add_argument('--disconnect',action='store_true')
    mode.add_argument('--all',action='store_true')
    mode.add_argument('--high-repeat', action='store_true', help='Three rounds of the same four high-ISO photographs')
    mode.add_argument('--high-iso',action='store_true')
    mode.add_argument('--low-iso',action='store_true')
    mode.add_argument('--cancel',action='store_true')
    args=parser.parse_args()
    args.exe=args.exe.resolve()
    with TemporaryDirectory(prefix='export-full-') as tmp:
        with (ExportVolume() if args.disk_full or args.disconnect else nullcontext()) as disk:
            run(Path(tmp),args.ui,args,disk)
