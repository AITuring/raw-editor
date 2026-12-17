"""Run on macOS with the isolated desktop binary and test bundle from batch-delivery.md."""
import argparse
import ctypes
from contextlib import ExitStack, contextmanager, nullcontext
from export_volume import ExportVolume
import hashlib
import json
import os
from pathlib import Path
import queue
import resource
import runpy
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
import time
from http.server import ThreadingHTTPServer

support = runpy.run_path(str(Path(__file__).with_name('auto-batch.py')))
verify_recovery = runpy.run_path(str(Path(__file__).with_name('compare-full-size.py')))['verify_recovery']


class ResidentSampler:
    """Sample only the isolated Tauri process between UI events on macOS."""
    def __init__(self, pid):
        self.pid = pid
        self.proc_pidinfo = ctypes.CDLL('/usr/lib/libproc.dylib', use_errno=True).proc_pidinfo
        self.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64,
                                      ctypes.c_void_p, ctypes.c_int]
        # sys/proc_info.h: proc_taskinfo starts with six uint64 and twelve int32.
        self.buffer = (ctypes.c_uint64 * 12)()

    def read(self):
        size = ctypes.sizeof(self.buffer)
        if self.proc_pidinfo(self.pid, 4, 0, self.buffer, size) != size:  # PROC_PIDTASKINFO
            raise OSError(ctypes.get_errno(), 'Cannot sample desktop process RSS')
        return self.buffer[1]  # pti_resident_size

    def next_event(self, events, phase):
        start = time.monotonic()
        peak, at = 0, start
        while True:
            rss = self.read()
            if rss > peak:
                peak = rss
                at = time.monotonic()
            try:
                data = events.get(timeout=0.025)
            except queue.Empty:
                if time.monotonic() - start > 360:
                    raise
                continue
            print('RSS', dict(phase=phase, event=data['event'], index=data.get('index'),
                              peakBytes=peak, beforeEventMs=round((time.monotonic()-at)*1000),
                              lastBytes=rss), flush=True)
            return data


@contextmanager
def cpu_load():
    # Two bounded CPU jobs, no memory balloon. EOF stops them even if the
    # harness exits unexpectedly. Reap after STATS to exclude their CPU/RSS.
    worker = """
import hashlib, select, sys, time
data = bytes(1024 * 1024)
deadline = time.monotonic() + 1200
while time.monotonic() < deadline and not select.select([sys.stdin], [], [], 0)[0]:
    hashlib.sha256(data).digest()
print(time.process_time())
"""
    with ExitStack() as stack:
        jobs = [stack.enter_context(subprocess.Popen(
            [sys.executable, '-c', worker], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True)) for _ in range(2)]
        start = time.monotonic()
        yield
        assert all(job.poll() is None for job in jobs), 'Background load stopped early'
        seconds = time.monotonic() - start
        cpu = [round(float(job.communicate(timeout=10)[0]), 3) for job in jobs]
        print('LOAD', dict(seconds=round(seconds, 3), cpuSeconds=cpu), flush=True)


def snapshot(out):
    return file_snapshot(p for p in out.glob('*.jpg') if p.is_file())


def file_snapshot(paths):
    return {p.name: (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest())
            for p in map(Path, paths)}


def run(root, ui, options, disk):
    home = root / 'profile'
    home.mkdir()
    out = (disk.mount if disk and not options.checkpoint_full else root) / '成片'
    out.mkdir()
    if options.checkpoint_full:
        jobs = disk.mount / 'jobs'
        jobs.mkdir()
        assert jobs.stat().st_dev != out.stat().st_dev
        profile = home / 'Library/Application Support' / support['APP']
        profile.mkdir(parents=True)
        (profile / 'export-jobs-v1').symlink_to(jobs, target_is_directory=True)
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
        if options.masked or options.legacy_masked or options.radial_only:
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
                            'targetX': 2500,
                            'targetY': 1800,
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
            if options.radial_only:
                edits['masks'] = [mask for mask in edits['masks'] if mask['id'] == 'mask-radial']
            elif options.legacy_masked:
                # Historical fixture: no picked pixel, so only the radial layer
                # affects output. Keep the old hashes reproducible.
                edits['masks'][0]['subMasks'][0]['parameters'].update(
                    targetX=-10000, targetY=-10000, targetLum=35)
        Path(str(dest)+'.rrdata').write_text(json.dumps(dict(version=1,adjustments=edits)))
        paths.append(str(dest))
    originals = file_snapshot(paths) if options.pressure or options.recovery or options.checkpoint_full else None
    env = dict(os.environ)
    env.pop('RAW_EDITOR_TEST_EXPORT_RECHECK_MIB', None)
    if options.pressure:
        env['RAW_EDITOR_TEST_EXPORT_RECHECK_MIB'] = '6144'
        env['RUST_LOG'] = 'info'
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
    names = [f'{i:0{len(str(len(paths)))}}-{Path(p).stem}.jpg' for i, p in enumerate(paths, 1)]
    blockers = [out / name for name in names[-2:]]
    interrupt_after = 10 if options.all and options.recovery else 1
    case['interruptAfter'] = interrupt_after
    progress = []
    with ThreadingHTTPServer(('127.0.0.1',support['PORT']),handler) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        phases = ['full-size']
        if options.recovery:
            phases = ['interrupt','resume']
        elif options.cancel:
            phases = ['cancel']
        elif options.disk_full:
            phases = ['full-disk','restored']
        elif options.checkpoint_full:
            phases = ['interrupt', 'checkpoint-full', 'restored']
        elif options.disconnect:
            phases = ['interrupt','offline','restored']
        for phase in phases:
            case['phase'] = phase
            phase_start = len(progress)
            with subprocess.Popen([options.exe],env=env,cwd=support['ROOT']/'src-tauri') as app:
                try:
                    sampler = ResidentSampler(app.pid) if options.sample_rss else None
                    start = time.monotonic()
                    while app.poll() is None:
                        data = sampler.next_event(events, phase) if sampler else events.get(timeout=360)
                        action = data['event']
                        if action == 'begin':
                            start = time.monotonic()
                        print('UI',round(time.monotonic()-start,2),data,flush=True)
                        if action == 'error':
                            raise RuntimeError(data)
                        if action == 'progress':
                            progress.append(data)
                        if phase == 'interrupt' and action == 'progress' and data['current'] == interrupt_after:
                            app.kill()
                            app.wait(timeout=20)
                            previous = snapshot(out)
                            assert set(previous) == set(names[:interrupt_after]), previous
                            if options.checkpoint_full:
                                plan, = jobs.glob('*/plan.json')
                                record_paths = [plan, plan.with_name('plan.backup.json'), plan.with_name('0.json')]
                                records = file_snapshot(record_paths)
                                disk.fill(exhaust=True)
                                break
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
                            if options.checkpoint_full:
                                assert phase == 'checkpoint-full' and snapshot(out) == previous
                                assert {p.name for p in out.iterdir()} == set(previous)
                                assert file_snapshot(record_paths) == records
                                assert data['completed'] == 1 and data['failed'] == 0
                            else:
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
                                assert set(current) == set(names[:-2])
                                for path in blockers:
                                    path.rmdir()
                                case['ready'] = True
                            elif action == 'retried':
                                assert set(current) == set(names[:-1]) and not blockers[1].exists()
                            else:
                                break
                    else:
                        raise RuntimeError(app.returncode)
                finally:
                    if app.poll() is None:
                        app.terminate()
                        app.wait(timeout=20)
            if options.pressure:
                log = (home / 'Library/Logs' / support['APP'] / 'app.log').read_text()
                assert 'Reducing batch concurrency with' in log, 'Expected a drop from two workers to one'
                batch = [e for e in progress[phase_start:] if e['total'] > 1]
                assert len({e['worker'] for e in batch}) == 1, 'Overlapping workers after memory drop'
                assert all(e['profile']['overlapUs'] == 0 for e in batch)
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    print('STATS',dict(ms=data['ms'],maxRssBytes=usage.ru_maxrss,
                       cpu=round(usage.ru_utime+usage.ru_stime,3)),flush=True)
    if options.recovery:
        verify_recovery(progress, len(paths), interrupt_after)
    if options.checkpoint_full:
        assert not any(jobs.iterdir()), 'Completed checkpoint job still present'
        attempts = [(e['index'], e['success'], e['total']) for e in progress]
        assert attempts == [(0, True, 4), (1, False, 3), (1, True, 3),
                            (2, True, 3), (3, True, 3)], attempts
    if originals is not None:
        assert file_snapshot(paths) == originals, 'A source RAW changed during export'
        print('UNCHANGED RAW', len(originals), flush=True)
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
                if options.pixel_hashes:
                    assert im.mode == 'RGB'
                    # Hash decoded samples separately so an EXIF-only change
                    # cannot make an inactive mask look effective.
                    pixels = hashlib.sha256()
                    for y in range(0, im.height, 128):
                        pixels.update(im.crop((0, y, im.width, min(y + 128, im.height))).tobytes())
                    print('RGB', path.name, pixels.hexdigest(), flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('ui',type=Path)
    parser.add_argument('--exe', type=Path, default=support['EXE'])
    parser.add_argument('--cpu-rgb', action='store_true', help='Keep Bayer backend but force CPU RGB filters')
    parser.add_argument('--system-threads', action='store_true',
                        help='Use the app default Rayon pool instead of the five-thread reference setup')
    parser.add_argument('--process-version', type=int, default=26,
                        help='RAW processVersion written into test sidecars (default: 26)')
    masks = parser.add_mutually_exclusive_group()
    masks.add_argument('--masked', action='store_true',
                       help='Attach luminance range and radial gradient local masks to every photo')
    masks.add_argument('--radial-only', action='store_true',
                       help='Exercise masks that need no source pixels after upload')
    masks.add_argument('--legacy-masked', action='store_true',
                       help='Replay the old radial and unpicked luminance fixture')
    parser.add_argument('--pressure', action='store_true',
                        help='Run two CPU jobs and simulate 6 GiB available after the first admission (debug build)')
    parser.add_argument('--sample-rss', action='store_true',
                        help='Sample desktop RSS every 25 ms and log the peak between UI events')
    parser.add_argument('--pixel-hashes', action='store_true',
                        help='Hash decoded JPEG pixels for mask on/off comparisons')
    parser.add_argument('--format', choices=('jpg', 'png', 'tiff', 'webp', 'jxl'), default='jpg',
                        help='Output format (default: jpg)')
    parser.add_argument('--bit-depth', type=int, choices=(8, 16), default=8,
                        help='Output bit depth (default: 8)')
    mode=parser.add_mutually_exclusive_group()
    mode.add_argument('--recovery',action='store_true')
    mode.add_argument('--disk-full',action='store_true')
    mode.add_argument('--checkpoint-full', action='store_true',
                      help='Exhaust only the recovery volume after the first published JPEG')
    mode.add_argument('--disconnect',action='store_true')
    parser.add_argument('--all',action='store_true')
    mode.add_argument('--high-repeat', action='store_true', help='Three rounds of the same four high-ISO photographs')
    mode.add_argument('--high-iso',action='store_true')
    mode.add_argument('--low-iso',action='store_true')
    mode.add_argument('--cancel',action='store_true')
    args=parser.parse_args()
    volume_test = args.disk_full or args.checkpoint_full or args.disconnect
    if args.all and any((args.low_iso, args.high_iso, args.high_repeat, volume_test, args.cancel)):
        parser.error('--all may only be combined with --recovery or a normal export')
    if (args.recovery or args.checkpoint_full) and args.format != 'jpg':
        parser.error('Recovery tests expect JPEG output')
    if args.pixel_hashes and args.format != 'jpg':
        parser.error('--pixel-hashes expects JPEG output')
    if args.pressure and (volume_test or args.cancel or args.format != 'jpg'):
        parser.error('--pressure requires a JPEG export or recovery run')
    args.exe=args.exe.resolve()
    with TemporaryDirectory(prefix='export-full-') as tmp:
        with (ExportVolume() if volume_test else nullcontext()) as disk:
            with cpu_load() if args.pressure else nullcontext():
                run(Path(tmp),args.ui,args,disk)
