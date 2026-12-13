"""Train the embedded V17 same-phase RAW residual network. Requires NumPy only.

The synthetic signal and noise model are specified here, with no external
photos, model downloads, or other dependencies. Use a new path for --out.
"""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np


SEED = 174103
STEPS = 5600
BATCH = 1024
# Coordinates in one CFA phase (a two-pixel stride on the full sensor).
X, Y = (a.reshape(1, -1) for a in np.meshgrid(np.arange(-2, 3), np.arange(-2, 3)))
INNER = (abs(X[0]) <= 1) & (abs(Y[0]) <= 1)
NEIGHBORS = np.arange(25) != 12


def examples(rng, n):
    """Generate flat, slanted, narrow and textured surfaces in linear light."""
    def uniform(low=0., high=1.):
        return rng.uniform(low, high, (n, 1))

    def axis():
        angle = uniform(0., np.pi)
        return X * np.cos(angle) + Y * np.sin(angle)

    # Expose very dark regions and vary both gain and the camera noise slope.
    gain = np.exp(uniform(np.log(.25), np.log(2.)))
    shot = uniform(.0008, .0022) * gain
    read = .000002 * gain
    dc = np.exp(uniform(np.log(.001), np.log(.65)))
    sigma = np.sqrt(read + shot * dc)
    amplitude = sigma * np.exp(uniform(-1.2, 3.45))
    d = axis()
    phase = uniform(-np.pi, np.pi)
    group = rng.integers(0, 6, size=(n, 1))
    a = d + uniform(-1.4, 1.4)
    scale = uniform(.08, 1.1)
    texture = np.sin(d * uniform(.4, 3.2) + phase)
    irregular = (texture + .55 * np.sin(axis() * uniform(.4, 2.9) + uniform(-np.pi, np.pi))
                 + .32 * np.cos(axis() * uniform(.4, 3.1) + phase))
    signal = np.select([group == i for i in range(5)], [
        np.zeros_like(d), d * .25, np.tanh(a / scale),
        np.exp(-.5 * (a / scale)**2), texture], default=irregular)
    clean = np.clip(dc + amplitude * signal * rng.choice([-1., 1.], (n, 1)), 0., 1.)
    # Sample Poisson photoelectrons and independent read noise before clipping.
    # The real variance estimate can be imperfect even on a calibrated camera.
    actual = shot * uniform(.7, 1.3)
    noisy = rng.poisson(clean / actual) * actual
    noisy = (noisy + rng.standard_normal(clean.shape) * np.sqrt(read)).clip(0., 1.)
    std = np.sqrt(read + shot * noisy[:, INNER].mean(axis=1, keepdims=True))
    diff = (noisy[:, NEIGHBORS] - noisy[:, 12:13]) / std
    target = (clean[:, 12:13] - noisy[:, 12:13]) / std
    return diff.clip(-6., 6.).astype('f'), target.astype('f'), group[:, 0]


def activate(z):
    # Bounded odd nonlinearity shared by CPU and Metal. With no biases a
    # uniform patch always produces zero residual, regardless of exposure.
    p = z.clip(-3., 3.)
    t = p * p
    return p * (27. + t) / (27. + 9. * t), ((9. - t) / (9. + 3. * t))**2


def forward(x, weights):
    h, dh = activate(x @ weights[0])
    g, dg = activate(h @ weights[1])
    return g @ weights[2], h, dh, g, dg


def train(rng=None, weights=None, sample=examples, steps=STEPS, batch=BATCH, peak=.0023):
    if rng is None:
        rng = np.random.default_rng(SEED)
    if weights is None:
        weights = [(rng.standard_normal((n, m)) * (.55 / np.sqrt(n))).astype('f')
                   for n, m in [(24, 16), (16, 8), (8, 1)]]
    first, second = [[np.zeros_like(w) for w in weights] for _ in range(2)]
    for step in range(1, steps + 1):
        x, target, _ = sample(rng, batch)
        pred, h, dh, g, dg = forward(x, weights)
        error = pred - target
        # Huber loss limits the influence of rare saturated or isolated sites.
        dy = error.clip(-1.8, 1.8) / batch
        dz = (dy @ weights[2].T) * dg
        du = (dz @ weights[1].T) * dh
        grads = [x.T @ du, h.T @ dz, g.T @ dy]
        rate = .00018 + peak * (1. + np.cos(step / steps * np.pi))
        for w, grad, m, v in zip(weights, grads, first, second):
            m[:] = .9 * m + .1 * grad
            v[:] = .999 * v + .001 * grad * grad
            w -= rate * (m / (1. - .9**step)) / (np.sqrt(v / (1. - .999**step)) + 1e-8)
        if step % 800 == 0:
            print(step, 'batch loss', np.mean(error**2), flush=True)
    return weights


def validate(weights):
    x, y, groups = examples(np.random.default_rng(SEED + 1), 65536)
    pred = forward(x, weights)[0].clip(-2.5, 2.5)
    for i, label in enumerate(('flat', 'slope', 'edge', 'line', 'periodic', 'mixture')):
        keep = groups == i
        before = np.mean(y[keep]**2)**.5
        after = np.mean((pred[keep] - y[keep])**2)**.5
        print(label, keep.sum(), 'normalized RMSE', before, '->', after)
        if not np.isfinite(after) or after >= before:
            raise ValueError('Unusable residual prediction on ' + label)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--out', type=Path, help='Train and write a new model')
    group.add_argument('--verify', type=Path, help='Score an existing model')
    args = parser.parse_args()
    if args.verify:
        data = json.loads(args.verify.read_text())
        if data['schema'] != 1 or data['layers'] != [24, 16, 8, 1]:
            raise ValueError('Unexpected network')
        params = np.asarray(data['weights'], dtype='<f4')
        weights = [a.reshape(n, m) for a, n, m in zip(
            np.split(params, [384, 512]), [24, 16, 8], [16, 8, 1])]
    else:
        weights = train()
        params = np.concatenate([w.flatten() for w in weights]).astype('<f4')
    validate(weights)
    print('SHA-256 of float32 LE parameters', hashlib.sha256(params.tobytes()).hexdigest())
    if args.out:
        data = dict(schema=1, layers=[24, 16, 8, 1], seed=SEED, steps=STEPS,
                    weights=[float(f'{v:.9g}') for v in params])
        with args.out.open('x') as f:
            json.dump(data, f, indent=2, allow_nan=False)
            f.write('\n')


if __name__ == '__main__':
    main()
