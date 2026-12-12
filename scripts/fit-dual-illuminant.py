"""Fit the ILCE-7M2 residual pair from V9 Basic SDR bracket renders.

Separate per-capture exposure from the camera correction. The only inputs for
the fit are the grey ramp and the first two rows of the ColorChecker. Reserve
the third row for diagnostics, even when the fitter is run repeatedly.
"""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
checker = runpy.run_path(str(ROOT / 'scripts/raw-colorchecker.py'))
BRACKET_EV = -1.5  # adjustments.exposure = -1.2, scale 0.8
Y = np.array([.2126, .7152, .0722])


def smooth(x):
    t = np.clip(x, 0, 1)
    return t*t*(3-2*t)


def basic(rgb):
    """Match the Basic V9 SDR curve in shader.wgsl for positive RGB."""
    peak = np.max(rgb, axis=1, keepdims=True)
    rgb = rgb * (1 - .22*smooth((peak-.0005)/.0035)*(1-smooth((peak-.007)/.019)))
    rgb *= 1.32 + .68*smooth(np.sqrt(np.maximum(0, rgb @ Y[:, None]))/.32)
    peak = np.max(rgb, axis=1, keepdims=True)
    excess = np.maximum(0, peak-.38)
    rgb *= 1 - (excess - excess/(1+excess/.60))/np.maximum(peak, 1e-8)
    rgb = np.clip(rgb, 0, 1)
    srgb = np.where(rgb <= .0031308, 12.92*rgb, 1.055*rgb**(1/2.4)-.055)**(1/1.1)
    return .25*srgb + .75*smooth(srgb)


def invert_basic(srgb):
    # The last curve is per channel. The earlier toe and shoulder scale
    # all three channels equally, so the second inversion is one-dimensional.
    t = np.linspace(0, 1, 65537)
    coded = np.interp(srgb, .25*t+.75*smooth(t), t)**1.1
    rgb = np.where(coded <= .04045, coded/12.92, ((coded+.055)/1.055)**2.4)
    lo, hi = np.zeros((len(rgb), 1)), np.full((len(rgb), 1), 8.)
    for _ in range(24):
        mid = (lo+hi)*.5
        dim = basic(rgb*mid).max(axis=1, keepdims=True) < srgb.max(axis=1, keepdims=True)
        lo, hi = np.where(dim, mid, lo), np.where(dim, hi, mid)
    return rgb * ((lo+hi)*.5)


def fit(srgb, target, good):
    linear = invert_basic(srgb)
    # C4,D4,E4 are below the white shoulder and clear of the black floor.
    grey = np.array([20, 21, 22])
    if not good[grey].all() or np.any(np.diff(srgb[grey] @ Y) >= 0):
        raise ValueError('Need three clean, ordered mid-grey patches')
    ratios = np.linspace(-2, 2, 801)
    samples = linear[grey, None] * 2**ratios[None, :, None]
    lightness = checker['lab_d50'](basic(samples.reshape(-1, 3)))[:, 0].reshape(3, -1)
    offsets = ratios[np.argmin(abs(lightness-target[grey, 0, None]), axis=1)]
    if np.max(abs(offsets)) >= 2 or np.ptp(offsets) > .8:
        raise ValueError('Unreliable exposure estimate')
    offset = float(np.median(offsets))
    aligned = linear * 2**offset
    chosen = good & (np.arange(24) < 12)
    x = aligned[chosen]
    if len(x) < 8:
        raise ValueError('Insufficient clean training patches')
    chroma = x[:, [0, 2]]-x[:, [1]]
    if np.linalg.cond(chroma) > 10:
        raise ValueError('Insufficient color diversity')

    def residual(params):
        rgb = x + chroma @ params.reshape(3, 2).T
        return checker['lab_d50'](basic(rgb)) - target[chosen]

    # Damped Gauss-Newton with one robust weight per patch, regularized
    # towards identity to avoid fitting sensor noise and lighting gradients.
    params = np.zeros(6)
    for _ in range(10):
        error = residual(params)
        weights = np.repeat(np.minimum(1., 6/np.maximum(np.linalg.norm(error, axis=1), 1e-8)), 3)
        jac = np.stack([((residual(params+d)-error)/.0001).ravel()
                        for d in .0001*np.eye(6)], axis=1)
        lhs = jac.T * weights
        step = np.linalg.solve(lhs @ jac + 1600*np.eye(6), lhs @ error.ravel() + 1600*params)
        params = np.clip(params-step, -.16, .16)
    return round(BRACKET_EV+offset, 5), params.reshape(3, 2).round(6)


def export(binary, base, name, variant, recipe):
    # Use a clean desktop configuration, with explicit adjustment overrides.
    settings = base/f'{variant}.json'
    output = base/f'{variant}.tiff'
    if output.exists():
        raise FileExistsError(output)
    settings.write_text(json.dumps(recipe)+'\n')
    with tempfile.TemporaryDirectory(dir=base) as home:
        env = dict(os.environ)
        for key in ('HOME', 'CFFIXED_USER_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                    'XDG_CACHE_HOME', 'APPDATA', 'LOCALAPPDATA'):
            env[key] = home
        subprocess.run([binary, 'export', base/name, '--output', output, '--format', 'tiff',
                        '--color-space', 'srgb', '--adjustments', settings],
                       check=True, env=env, timeout=180)
    return output


def score(base, files, name, variant, path):
    for edition in ('After', 'Before'):
        reference = checker['reference'](base/(edition+'.txt'))
        rows = checker['measure'](path, files[name]['corners'], reference)
        with (base/f'{name}-{variant}-{edition}.csv').open('w', newline='') as f:
            writer = csv.DictWriter(f, list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)

        def med(key, subset=rows):
            return round(float(np.median([abs(r[key]) for r in subset])), 3)

        print(name, edition, variant,
              *[med(k) for k in ('dE76', 'ab', 'dL')],
              *[med(k, rows[12:18]) for k in ('dE76', 'ab', 'dL')],
              sum(r['clippedFraction'] > .01 for r in rows))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--binary', type=Path, help='Use the desktop binary to render and score all charts in a fresh directory')
    args = parser.parse_args()
    base = args.directory.resolve()
    manifest = json.loads((ROOT / 'tests/acceptance/colorchecker-samples.json').read_text())
    files = {s['file']: s for s in manifest['samples']+manifest['references']}
    required = ['967.ARW', '968.ARW', 'After.txt']
    if args.binary:
        required += ['2238.NEF', 'Before.txt']
    for name in required:
        if hashlib.sha256((base/name).read_bytes()).hexdigest() != files[name]['sha256']:
            raise ValueError('Wrong calibration input: '+name)
    target = checker['reference'](base/'After.txt')
    if args.binary:
        binary = args.binary.resolve()
        print('Binary SHA-256', hashlib.sha256(binary.read_bytes()).hexdigest())
        print('Median |dE76| / ab / |dL| for all patches, third row, clipped patch count')
    for key in ('967', '968'):
        if args.binary:
            export(binary, base, key+'.ARW', key+'-bracket',
                   {'processVersion': 9, 'exposure': round(.8*BRACKET_EV, 6)})
        sample = checker['sample'](base/(key+'-bracket.tiff'), files[key+'.ARW']['corners'])
        rows = checker['metrics'](*sample, target)
        rgb = sample[3]
        good = np.array([r['clippedFraction'] <= .01 and r['spreadP90'] < 20 for r in rows])
        ev, coeff = fit(rgb, target, good)
        print(key, 'capture EV', ev, 'residual', coeff.tolist())
        for v in (9, 10):
            recipe = {'processVersion': v, 'exposure': round(.8*ev, 6)}
            if args.binary:
                path = export(binary, base, key+'.ARW', f'{key}-matched-v{v}', recipe)
                score(base, files, key+'.ARW', f'matched-v{v}', path)
            else:
                (base/f'{key}-matched-v{v}.json').write_text(json.dumps(recipe)+'\n')
    if args.binary:
        for name in ('967.ARW', '968.ARW', '2238.NEF'):
            for v in (9, 10):
                path = export(binary, base, name, f'{Path(name).stem}-v{v}', {'processVersion': v})
                score(base, files, name, f'v{v}', path)


if __name__ == '__main__':
    main()
