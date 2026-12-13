"""Independent checks on the private sidecars and actual encoded files."""
import hashlib
import io
import json
import math
from pathlib import Path
import queue
import subprocess
import time


def prepare(root, formats_only):
    output = root / '批量导出 Test'
    jobs = ['png8', 'png16', 'tiff8', 'tiff16', 'webp8', 'jxl8']
    if not formats_only:
        jobs.extend(['all', 'cancel', 'readonly', 'retry'])
    for name in jobs:
        (output/name).mkdir(parents=True)
    if not formats_only:
        (output/'readonly').chmod(0o555)
    return str(output)


def seed(root, target, index):
    if index < 2:
        target = root / str(index) / '00-同名.NEF'
        target.parent.mkdir()
    data = {'version': 1, 'fixtureId': index, 'rating': index % 6, 'tags': [f'keep-{index}'],
            'adjustments': {'processVersion': 19 if index % 2 else 21, 'saturation': index % 9}}
    Path(str(target) + '.rrdata').write_text(json.dumps(data))
    return target


def verify_edits(home, app_id, count, active):
    base = home / 'Library/Application Support' / app_id / 'sidecars-v1'
    rows = {}
    times = []
    for path in base.glob('*/*/primary.rrdata'):
        data = path.read_bytes()
        times.append(path.stat().st_mtime_ns)
        obj = json.loads(data)
        i = obj['fixtureId']
        assert obj['rating'] == i % 6 and obj['tags'] == [f'keep-{i}'], (i, obj.keys())
        edits = obj['adjustments']
        legacy = i % 2 and i != active
        expected = {'processVersion': 19 if legacy else 21, 'saturation': i % 9,
                    'exposure': 0.6 if legacy else 0.75, 'contrast': 14, 'tint': 6, 'shadows': 17,
                    'temperature': 8 * (153.75154 - 40) / 220 if legacy else 8}
        for key, value in expected.items():
            assert math.isclose(edits[key], value, abs_tol=1e-6), (i, key, edits[key], value)
        if i != active:
            previous = json.loads(Path(str(path) + '.bak').read_bytes())
            assert previous['fixtureId'] == i and 'exposure' not in previous['adjustments'], (
                i, previous['adjustments'].get('exposure'), bool(previous.get('exif')), bool(obj.get('exif')))
        rows[i] = hashlib.sha256(data).hexdigest()
    assert set(rows) == set(range(count)), rows.keys()
    print('SIDECARS', len(rows), 'write spread ms', (max(times)-min(times)) // 1000000, flush=True)
    return rows


def verify_files(folder, job, paths):
    from PIL import Image, ImageCms
    files = sorted(folder.iterdir())
    if job['name'] == 'readonly':
        assert not files
        return
    if job['name'] == 'cancel':
        assert 0 < len(files) < len(paths), len(files)
    else:
        assert len(files) == job['count'], (folder, len(files))
    if job['name'] == 'all':
        expected = [Path(p).stem for p in paths]
        expected[1] += '_2'
        assert sorted(expected) == [p.stem for p in files], files
    info = json.loads(subprocess.check_output([
        'exiftool', '-j', '-BitsPerSample', '-BitDepth', '-FileType', *files,
    ]))
    assert len(info) == len(files)
    hashes = set()
    for path, meta in zip(files, info):
        hashes.add(hashlib.sha256(path.read_bytes()).digest())
        fmt = job['fileFormat']
        # ExifTool labels a VP8X container with an ICC chunk as Extended WEBP.
        kind = meta['FileType'].lower()
        canonical = {'extended webp': 'webp', 'jxl codestream': 'jxl'}
        assert canonical.get(kind, kind) == fmt, meta
        if fmt in ('png', 'tiff', 'jpeg'):
            depth = meta.get('BitDepth', meta.get('BitsPerSample'))
            assert set(map(int, str(depth).split())) == {job['bitDepth']}, meta
        if fmt == 'jxl':
            decoded = folder.parent / 'decode.png'
            original_icc = folder.parent / (path.stem + '.icc')
            subprocess.run(['djxl', path, decoded, f'--orig_icc_out={original_icc}'],
                           check=True, capture_output=True)
            path = decoded
        with Image.open(path) as im:
            im.load()
            assert max(im.size) == 1280 and min(im.size) > 0, im.size
            assert any(hi > lo for lo, hi in im.convert('RGB').getextrema()), path
            icc = original_icc.read_bytes() if fmt == 'jxl' else im.info.get('icc_profile')
            assert icc, (fmt, 'no ICC', meta)
            profile = ImageCms.getProfileDescription(ImageCms.ImageCmsProfile(io.BytesIO(icc))).strip()
            assert {'srgb': 'srgb', 'rec2020': '2020', 'display-p3': 'p3'}[job['colorSpace']] in profile.lower(), profile
    assert len(hashes) == len(files), 'Repeated output content'
    print('DECODED', len(files), fmt, job['bitDepth'], profile, flush=True)


def monitor(app, home, events, case, app_id):
    count = len(case['paths'])
    output = Path(case['delivery'])

    def originals():
        return [(s.st_size, s.st_mtime_ns) for s in (Path(p).stat() for p in case['paths'])]

    before = originals()
    finished = set()
    deadline = time.monotonic() + 240
    while True:
        if app.poll() is not None or time.monotonic() > deadline:
            raise RuntimeError(f'App exit {app.poll()} or delivery timeout')
        try:
            data = events.get(timeout=0.5)
        except queue.Empty:
            continue
        print('UI', data, flush=True)
        deadline = time.monotonic() + 240
        event = data['event']
        if event == 'error':
            raise RuntimeError(data)
        if event == 'reference':
            active = data['index']
        if event == 'synced':
            latency = data['ms']
            baseline = verify_edits(home, app_id, count, active)
        if event == 'exporting':
            job = data
        if event == 'exported':
            assert job['name'] == data['name']
            if job['name'] == 'readonly':
                assert '2 of 2' in data['errorMessage'] and 'Permission denied' in data['errorMessage']
            verify_files(output/job['name'], job, case['paths'])
            finished.add(job['name'])
            assert verify_edits(home, app_id, count, active) == baseline, 'Sidecar modified'
        if event == 'done':
            assert originals() == before, 'Input changed'
            if not case['syncOnly']:
                assert finished == {d.name for d in output.iterdir() if d.is_dir()}
            assert latency < 500, latency
            print('PASS', count, 'synced in', latency, 'ms, checked jobs', sorted(finished), flush=True)
            return
