"""Fit the V8 Z6 residual from the original V6 baseline and V7 training split."""
import argparse
import json
from pathlib import Path
import runpy

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
mapping = runpy.run_path(str(HERE / 'four-camera-map.py'))
Y = mapping['fit']['Y']


def ab(px):
    rgb = np.where(px < .04045, px / 12.92, ((px + .055) / 1.055)**2.4)
    xyz = rgb @ np.array([[.4124564, .3575761, .1804375], [.2126729, .7151522, .0721750],
                          [.0193339, .1191920, .9503041]]).T
    xyz /= [.95047, 1., 1.08883]
    x, y, z = np.moveaxis(np.where(xyz > (6/29)**3, np.cbrt(xyz), xyz*(29/6)**2/3+4/29), -1, 0)
    return np.stack([500*(x-y), 200*(y-z)], -1)


def basic(rgb):
    encoded = np.where(rgb < .0031308, 12.92*rgb, 1.055*rgb**(1/2.4)-.055)**(1/1.1)
    return .25*encoded + .75*encoded**2*(3-2*encoded)


def read(folder, sample, kind):
    key = sample['id']
    receipt = json.loads((folder / 'tiff' / (key + '.json')).read_text())
    if receipt['source'] != sample['sha256']:
        raise ValueError('Mismatched input ' + key)
    with Image.open(folder / 'pairs' / (key + '-' + kind + '.jpg')) as im:
        return np.asarray(im.resize((96, 96), Image.Resampling.BOX))/255


def observations(source, reference):
    # Fit perceptual color, without inheriting differences in lightness.
    # Use the local response of Basic to small changes in R and B at fixed Y.
    valid = (source.min(axis=-1) > .075) & (source.max(axis=-1) < .82)
    for image in (source, reference):
        y = image @ Y
        valid &= (y > .15) & (y < .8) & (np.hypot(*np.gradient(y)) < .025)
    if valid.sum() < 96:
        return None
    grid = np.linspace(0, 1, 4097)
    rgb = np.interp(source[valid], basic(grid), grid)
    base = ab(source[valid])
    residual = ab(reference[valid]) - base
    r, g, b = rgb.T
    u, v = r-g, b-g
    luma = rgb @ Y
    basis = np.stack([u, v, u*u/luma, u*v/luma, v*v/luma], axis=-1)
    weight = .75 * np.clip((rgb.min(axis=1)/rgb.max(axis=1)-.04)/.2, 0., 1.)
    jac = []
    for direction in ([1, -Y[0]/Y[1], 0], [0, -Y[2]/Y[1], 1]):
        step = .0001*np.array(direction)
        derivative = (ab(basic(rgb+step))-ab(basic(rgb-step)))/.0002
        jac.append(derivative[:, :, None] * (weight[:, None]*basis)[:, None, :])
    return np.concatenate(jac, axis=-1), residual


def fit(source, reference):
    samples = json.loads(mapping['fit']['MANIFEST'].read_text())['samples']
    train = next(t for model, t, _ in mapping['groups'](samples) if model == 'NIKON Z 6')
    data = []
    for s in train:
        result = observations(read(source, s, 'editor'), read(reference, s, 'acr'))
        if result is not None:
            data.append(result)
            print(s['id'], len(result[0]))
    if not data:
        raise ValueError('No qualifying Z6 patches')
    # Robust reweighting limits influence from misregistration and outliers.
    # Penalize curvature more strongly than the linear terms.
    coeff = np.zeros(10)
    for _ in range(8):
        lhs = np.diag([90., 90., 300., 300., 300.] * 2)
        rhs = np.zeros(10)
        for x, y in data:
            error = np.linalg.norm(x @ coeff - y, axis=1)
            weight = np.sqrt(1 / (1 + (error/1.25)**2) / len(x))
            a = (x*weight[:, None, None]).reshape(-1, 10)
            lhs += a.T @ a
            rhs += a.T @ (y*weight[:, None]).ravel()
        coeff = np.linalg.solve(lhs, rhs)
    return coeff.reshape(2, 5)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('v6', type=Path)
    parser.add_argument('reference', type=Path)
    args = parser.parse_args()
    print(fit(args.v6, args.reference).round(5))
