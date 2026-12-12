"""Fit V7 hue corrections to alternating ISO-ranked V6/Adobe Color sample pairs."""
import argparse
import json
from pathlib import Path
import runpy

import numpy as np

HERE = Path(__file__).resolve().parent
fit = runpy.run_path(str(HERE / 'four-camera-fit.py'))


def groups(samples):
    for model in sorted(set(s['model'] for s in samples)):
        ordered = sorted((s for s in samples if s['model'] == model), key=lambda s: (s['iso'], s['id']))
        yield model, ordered[::2], ordered[1::2]


def coefficients(base, reference, training):
    inputs, errors = [], []
    for s in training:
        key = s['id']
        for folder in (base, reference):
            receipt = json.loads((folder / 'tiff' / (key + '.json')).read_text())
            if receipt['source'] != s['sha256']:
                raise ValueError('Mismatched RAW for ' + key)
        rgb, valid = fit['patches'](base / 'pairs' / (key + '-editor.jpg'))
        ref, matched = fit['patches'](reference / 'pairs' / (key + '-acr.jpg'))
        use = valid & matched & (abs(rgb - ref).max(axis=2) < .25)
        if use.sum() < 60:
            continue
        # First-order and hue-dependent terms in normalized linear RGB.
        # All vanish on the neutral axis. Give each photo equal total influence.
        r, g, b = rgb[use].T
        u, v = r-g, b-g
        inputs.append(np.stack([u, v, u*u, u*v, v*v], axis=1) / np.sqrt(use.sum()))
        errors.append((ref-rgb)[use][:, [0, 2]] / np.sqrt(use.sum()))
    if not inputs:
        raise ValueError('No qualifying calibration patches')
    x, y = np.vstack(inputs), np.vstack(errors)
    ridge = np.diag([.12, .12, .4, .4, .4])
    return np.linalg.solve(x.T @ x + ridge, x.T @ y).T


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path)
    parser.add_argument('reference', type=Path)
    args = parser.parse_args()
    samples = json.loads(fit['MANIFEST'].read_text())['samples']
    for model, training, holdout in groups(samples):
        print(model, coefficients(args.baseline, args.reference, training).round(5))
        print('held out:', [s['id'] for s in holdout])
