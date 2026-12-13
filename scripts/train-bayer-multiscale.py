"""Train the optional V20 Bayer network from the embedded V17 checkpoint.

NumPy only. No photographs enter training. Spatial correlation here is a
stress distribution, not a measured property of a particular sensor.
"""
import argparse
import hashlib
import json
from pathlib import Path
import runpy

import numpy as np

HERE = Path(__file__).resolve().parent
LEGACY = runpy.run_path(str(HERE / 'train-bayer-denoise.py'))
CHECKPOINT = HERE.parent / 'src-tauri/src/raw_processing/bayer/neural/v17.json'
BASE_SHA = 'beaf7958c4df5badd6d895a804688ee03845d64b848992f4daf59144f94c607a'
SEED = 207031
STEPS = 4800
BATCH = 768
X, Y = (a.reshape(1, -1) for a in np.meshgrid(np.arange(-4, 5), np.arange(-4, 5)))
DETAIL = (np.maximum(abs(X[0]), abs(Y[0])) <= 2) & (np.arange(81) != 40)
LABELS = ('flat', 'slope', 'edge', 'line', 'periodic', 'mixture', 'corner', 'faint')


def features(patch, shot, read):
    """Match Rust and Metal row-major order, all coordinates on one CFA phase."""
    pooled = patch.reshape(-1, 3, 3, 3, 3).mean(axis=(2, 4)).reshape(-1, 9)
    scale = np.sqrt(read + shot * pooled[:, 4:5])
    context = np.concatenate((patch[:, DETAIL], pooled[:, :4], pooled[:, 5:]), axis=1)
    return ((context - patch[:, 40:41]) / scale).clip(-6., 6.).astype('f'), scale


def examples(rng, n, correlation=None):
    def draw(lo, hi):
        return rng.uniform(lo, hi, (n, 1))

    def axis():
        a = draw(0., np.pi)
        return X * np.cos(a) + Y * np.sin(a)

    gain = np.exp(draw(np.log(.25), np.log(2.)))
    shot = draw(.00075, .0023) * gain
    read = draw(.00000055, .0000025) * gain
    dc = np.exp(draw(np.log(.001), np.log(.65)))
    amp = np.sqrt(read + shot * dc) * np.exp(draw(-1.35, 3.4))
    d = axis()
    a = d + draw(-1.8, 1.8)
    width = draw(.12, 1.1)
    edge = np.tanh(a / width)
    wave = np.sin(d * draw(.32, 3.15) + draw(-np.pi, np.pi))
    mixture = wave + .6 * np.sin(axis() * draw(.31, 2.9) + draw(-np.pi, np.pi))
    group = rng.integers(0, len(LABELS), size=(n, 1))
    shapes = [np.zeros_like(d), .16 * d, edge, np.exp(-.5 * (a / width)**2),
              wave, mixture, edge * np.tanh((axis() + draw(-2., 2.)) / width)]
    surface = np.select([group == i for i in range(len(shapes))], shapes, default=.18 * mixture)
    clean = (dc + amp * surface * rng.choice([-1., 1.], (n, 1))).clip(0., 1.)
    actual = shot * draw(.7, 1.3)
    noisy = rng.poisson(clean / actual) * actual + rng.standard_normal(clean.shape) * np.sqrt(read)
    # A 3x3 moving sum of an independent unit-normal field has std. dev. 3.
    # Use both independent and correlated patches during fitting.
    field = rng.standard_normal((n, 11, 11))
    rows = field[:, 2:] + field[:, 1:-1] + field[:, :-2]
    corr = (rows[:, :, 2:] + rows[:, :, 1:-1] + rows[:, :, :-2]).reshape(n, 81) / 3.
    strength = draw(-.22, .52).clip(0.) if correlation is None else correlation
    noisy = (noisy + corr * strength * np.sqrt(actual * clean + read)).clip(0., 1.)
    x, std = features(noisy, shot, read)
    y = (clean[:, 40:41] - noisy[:, 40:41]) / std
    return x, y.astype('f'), group[:, 0]


def load(path, width):
    data = json.loads(path.read_text())
    params = np.asarray(data['weights'], dtype='<f4')
    if (data['schema'] != 1 or data['layers'] != [width, 16, 8, 1]
            or params.shape != (width * 16 + 136,) or not np.isfinite(params).all()):
        raise ValueError('Invalid model')
    digest = hashlib.sha256(params.tobytes()).hexdigest()
    if width == 24 and digest != BASE_SHA:
        raise ValueError('Unexpected V17 checkpoint')
    return [params[:width*16].reshape(width, 16), params[-136:-8].reshape(16, 8), params[-8:, None]]


def train():
    rng = np.random.default_rng(SEED)
    weights = load(CHECKPOINT, 24)
    weights[0] = np.pad(weights[0], ((0, 8), (0, 0)))
    return LEGACY['train'](rng, weights, examples, STEPS, BATCH, peak=.0011)


def validate(weights):
    old = load(CHECKPOINT, 24)
    for corr in (0., .35):
        rng = np.random.default_rng(SEED + 1)
        totals = np.zeros((len(LABELS), 4))
        for _ in range(16):
            x, y, groups = examples(rng, 4096, corr)
            errs = [y]
            for inputs, model in [(x[:, :24], old), (x, weights)]:
                errs.append(LEGACY['forward'](inputs, model)[0].clip(-2.5, 2.5) - y)
            totals[:, 0] += np.bincount(groups, minlength=len(LABELS))
            for i, e in enumerate(errs):
                totals[:, i + 1] += np.bincount(groups, e[:, 0]**2, minlength=len(LABELS))
        for label, row in zip((*LABELS, 'all'), [*totals, totals.sum(axis=0)]):
            raw, base, trial = np.sqrt(row[1:] / row[0])
            print(corr, label, int(row[0]), 'normalized RMSE input / V17 / V20', raw, base, trial)
            if not (0 < trial < raw) or (label == 'all' and corr > 0 and trial >= base):
                raise ValueError('Failed validation on ' + label)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument('--out', type=Path)
    action.add_argument('--verify', type=Path)
    args = parser.parse_args()
    weights = load(args.verify, 32) if args.verify else train()
    validate(weights)
    params = np.concatenate([w.flatten() for w in weights]).astype('<f4')
    print('SHA-256 of float32 LE parameters', hashlib.sha256(params.tobytes()).hexdigest())
    if args.out:
        with args.out.open('x') as f:
            json.dump(dict(schema=1, layers=[32, 16, 8, 1], seed=SEED, steps=STEPS, base=BASE_SHA,
                           weights=[float(f'{v:.9g}') for v in params]), f, indent=2, allow_nan=False)
            f.write('\n')


if __name__ == '__main__':
    main()
