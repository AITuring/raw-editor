"""Compare built-in color, DCP calibration, LookTable and full style in V15–V21.

Export three photographed ColorChecker RAWs sequentially as 16-bit sRGB TIFF.
Match exposure using only C4, D4 and E4 of the post-2014 reference. Score
the same selected TIFF against both reference editions, retaining clipped
patches in the summary. Use --verify-only to audit a run without exporting.
"""
import argparse
import csv
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import time

import numpy as np


HERE = Path(__file__).resolve().parent
MANIFEST = HERE.parent / 'tests/acceptance/colorchecker-samples.json'
checker = runpy.run_path(str(HERE / 'raw-colorchecker.py'))
digest = runpy.run_path(str(HERE / 'four-camera-raw.py'))['digest']

# Per-capture starting EV, shared by all modes. The two Sony captures also
# informed the built-in calibration. Row 3 was held out of that fit.
CASES = [
    ('967.ARW', 'D65', 'Sony ILCE-7M2', -.88),
    ('968.ARW', 'A', 'Sony ILCE-7M2', -1.32),
    ('2238.NEF', 'outdoor', 'Nikon Coolpix A', -.8),
]
STYLES = {'builtin': 'calibration', 'calibration': 'calibration', 'look': 'look', 'style': 'full'}


def median(rows, key, absolute=False):
    values = np.array([row[key] for row in rows])
    return round(float(np.median(np.abs(values) if absolute else values)), 6)


def gray_error(rows):
    gray = rows[20:23]
    if [r['patch'] for r in gray] != ['C4', 'D4', 'E4'] or any(r['clippedFraction'] > .01 for r in gray):
        raise ValueError('Expected three unclipped mid-gray patches')
    return median(gray, 'dL')


def recipe(mode, profile, ev, version):
    return dict(processVersion=version, toneMapper='basic', cameraProfile='standard',
                dcpProfilePath='' if mode == 'builtin' else str(profile),
                dcpStyle=STYLES[mode], exposure=round(ev if version >= 21 else .8 * ev, 6))


def next_ev(attempts):
    """Bound the secant step and stop at a 0.12 L* median signed residual."""
    last = attempts[-1]
    if abs(last['grayDeltaL']) < .12 or len(attempts) >= 5:
        return None
    slope = 22.
    if len(attempts) > 1:
        prev = attempts[-2]
        slope = np.clip((last['grayDeltaL'] - prev['grayDeltaL']) / (last['EV'] - prev['EV']), 7., 43.)
    step = np.clip(last['grayDeltaL'] / slope, -.65, .65)
    ev = round(float(np.clip(last['EV'] - step, -3., 1.)), 5)
    return None if any(row['EV'] == ev for row in attempts) else ev


def export(binary, source, folder, step, settings):
    config = folder / f'{step}.json'
    config.write_text(json.dumps(settings, indent=2))
    image = folder / f'{step}.tiff'
    with tempfile.TemporaryDirectory(dir=folder) as home:
        env = dict(os.environ)
        for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                    'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
            env[key] = home
        start = time.monotonic()
        with (folder / f'{step}.log').open('wb') as log:
            subprocess.run([binary, 'export', source, '--output', image, '--format', 'tiff',
                            '--color-space', 'srgb', '--adjustments', config],
                           env=env, stdout=log, stderr=subprocess.STDOUT, timeout=180, check=True)
        elapsed = round(time.monotonic() - start, 3)
    return image, elapsed


def render_case(folder, identity, source, profile, mode, ev, corners, reference):
    """Publish only a completed run. Keep each recipe and log, plus the best TIFF."""
    with tempfile.TemporaryDirectory(dir=folder.parent) as tmp:
        stage = Path(tmp)
        local_raw = stage / source.name
        shutil.copyfile(source, local_raw)
        attempts = []
        while ev is not None:
            step = len(attempts)
            settings = recipe(mode, profile, ev, identity['processVersion'])
            image, elapsed = export(identity['binary'], local_raw, stage, step, settings)
            rows = checker['measure'](image, corners, reference, rgb16=True)
            item = dict(source=source.name, mode=mode, step=step, EV=ev, exposure=settings['exposure'],
                        grayDeltaL=gray_error(rows), grayAbsL=median(rows[20:23], 'dL', True),
                        dE00=median(rows, 'dE00'), elapsed=elapsed, sha256=digest(image))
            attempts.append(item)
            print(source.name, mode, step, 'EV', ev, 'gray error', item['grayDeltaL'],
                  'dE00', item['dE00'], flush=True)
            ev = next_ev(attempts)

        if digest(local_raw) != identity['source'] or digest(Path(identity['binary'])) != identity['binarySha256'] \
                or digest(profile) != identity['dcp']:
            raise ValueError('Changed input, executable or profile during export')
        winner = min(attempts, key=lambda row: abs(row['grayDeltaL']))
        result = stage / 'result'
        result.mkdir()
        for step in range(len(attempts)):
            for suffix in ('json', 'log'):
                (stage / f'{step}.{suffix}').rename(result / f'{step}.{suffix}')
        (stage / f"{winner['step']}.tiff").rename(result / 'chosen.tiff')
        receipt = dict(**identity, selected=winner['step'], attempts=attempts, output=winner['sha256'])
        (result / 'receipt.json').write_text(json.dumps(receipt, indent=2))
        result.rename(folder)


def verify_case(folder, identity, name, mode, initial_ev):
    receipt = json.loads((folder / 'receipt.json').read_text())
    # Original V15 receipts predate explicit version selection.
    if receipt.get('processVersion', 15) != identity['processVersion']:
        raise ValueError(f'{folder}: process version changed. Use a new output directory.')
    for key in ('source', 'binarySha256', 'dcp'):
        if receipt[key] != identity[key]:
            raise ValueError(f'{folder}: {key} changed. Use a new output directory.')
    attempts = receipt['attempts']
    ev = initial_ev
    for step, row in enumerate(attempts):
        actual = json.loads((folder / f'{step}.json').read_text())
        if (ev is None or row['source'] != name or row['mode'] != mode or row['step'] != step
                or row['EV'] != ev or actual != recipe(mode, receipt['profile'], ev, identity['processVersion'])
                or row['exposure'] != actual['exposure']):
            raise ValueError(f'{folder}: inconsistent recipe at step {step}')
        ev = next_ev(attempts[:step+1])
    if ev is not None:
        raise ValueError(f'{folder}: incomplete exposure matching')
    chosen = min(attempts, key=lambda row: abs(row['grayDeltaL']))
    if (receipt['selected'] != chosen['step'] or chosen['sha256'] != receipt['output']
            or digest(folder / 'chosen.tiff') != receipt['output']):
        raise ValueError(f'{folder}: unexpected selection or modified TIFF')
    return attempts, chosen


def evaluate(tables, folder, identity, sample, light, mode, ev, targets):
    attempts, chosen = verify_case(folder, identity, sample['file'], mode, ev)
    tables['attempts'].extend(attempts)
    for edition, target in targets.items():
        rows = checker['measure'](folder / 'chosen.tiff', sample['corners'], target, rgb16=True)
        common = dict(file=sample['file'], light=light, mode=mode, edition=edition,
                      processVersion=identity['processVersion'],
                      EV=chosen['EV'], exposure=chosen['exposure'])
        tables['patches'].extend(dict(**common, **row) for row in rows)
        result = dict(**common, grayDeltaL=gray_error(rows), grayAbsL=median(rows[20:23], 'dL', True),
                      dE00=median(rows, 'dE00'),
                      dE00P90=round(float(np.percentile([r['dE00'] for r in rows], 90)), 6),
                      dE00row3=median(rows[12:18], 'dE00'), dE76=median(rows, 'dE76'),
                      ab=median(rows, 'ab'), absL=median(rows, 'dL', True),
                      clipped=sum(r['clippedFraction'] > .01 for r in rows), steps=len(attempts))
        if edition == 'After':
            if any(result[key] != chosen[key] for key in ('grayDeltaL', 'grayAbsL', 'dE00')):
                raise ValueError(f'{folder}: scores disagree with receipt')
            print(folder.name, 'EV', chosen['EV'], 'gray error', result['grayDeltaL'],
                  'dE00', result['dE00'], 'clipped', result['clipped'])
        tables['summary'].append(result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source', required=True, type=Path,
                        help='Directory with 967.ARW, 968.ARW, 2238.NEF, After.txt and Before.txt')
    parser.add_argument('--profiles', required=True, type=Path,
                        help='Adobe Standard directory containing Sony ILCE-7M2 and Nikon Coolpix A DCPs')
    parser.add_argument('--out', required=True, type=Path, help='Output directory with verified resume support')
    parser.add_argument('--binary', required=True, type=Path, help='Desktop raw-editor executable')
    parser.add_argument('--process-version', type=int, choices=range(15, 22), default=15,
                        help='Keep the V15 study reproducible by default')
    parser.add_argument('--verify-only', action='store_true',
                        help='Recheck receipts, recipes, selected TIFFs and scores without rendering or writing')
    args = parser.parse_args()
    source, profiles, out, binary = (p.resolve() for p in (args.source, args.profiles, args.out, args.binary))
    if out in (profiles, source):
        parser.error('Keep outputs separate from the inputs')
    manifest = json.loads(MANIFEST.read_text())
    files = {r['file']: r for r in manifest['samples'] + manifest['references']}
    for name in [case[0] for case in CASES] + ['After.txt', 'Before.txt']:
        if digest(source / name) != files[name]['sha256']:
            raise ValueError('Unexpected input: ' + name)
    targets = {key: checker['reference'](source / (key+'.txt')) for key in ('After', 'Before')}
    signature = digest(binary)
    tables = dict(summary=[], patches=[], attempts=[])
    for name, light, camera, ev in CASES:
        profile = profiles / (camera + ' Adobe Standard.dcp')
        identity = dict(binary=str(binary), binarySha256=signature, source=files[name]['sha256'],
                        profile=str(profile), dcp=digest(profile), processVersion=args.process_version)
        for mode in STYLES:
            folder = out / (Path(name).stem + '-' + mode)
            if not args.verify_only and not folder.exists():
                out.mkdir(parents=True, exist_ok=True)
                render_case(folder, identity, source / name, profile, mode, ev, files[name]['corners'], targets['After'])
            evaluate(tables, folder, identity, files[name], light, mode, ev, targets)
    if not args.verify_only:
        for key, rows in tables.items():
            with (out / (key + '.csv')).open('w', encoding='utf-8-sig', newline='') as stream:
                writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
                writer.writeheader()
                writer.writerows(rows)
    print('Evaluated', len(tables['attempts']), 'attempts,', len(tables['summary']), 'chart scores,',
          len(tables['patches']), 'patch measurements')


if __name__ == '__main__':
    main()
