"""Fit a small, neutral and luminance preserving residual to paired V5 and in-camera previews."""
from pathlib import Path
import argparse
import json

import numpy as np
from PIL import Image

MANIFEST = Path(__file__).resolve().parents[1] / 'tests/acceptance/four-camera-raw.json'
Y = np.array([.2126, .7152, .0722])


def patches(path):
    with Image.open(path) as img:
        px = np.asarray(img.resize((96, 96), Image.Resampling.BOX)) / 255
    # Approximate inverse of Basic's contrast mix, brightness gamma and sRGB.
    grid = np.linspace(0, 1, 1025)
    gamma = np.interp(px, .25 * grid + .75 * grid**2 * (3 - 2*grid), grid)**1.1
    rgb = np.where(gamma < .04045, gamma / 12.92, ((gamma + .055)/1.055)**2.4)
    y = rgb @ Y
    mask = (px.min(axis=2) > .06) & (px.max(axis=2) < .87) & (y > .035)
    mask &= np.hypot(*np.gradient(y)) < .035
    return rgb / np.maximum(y[..., None], .001), mask


def fit(pairs, keys):
    inputs, outputs = [], []
    for key in keys:
        raw, valid = patches(pairs / (key + '-editor.jpg'))
        ref, matched = patches(pairs / (key + '-camera.jpg'))
        keep = valid & matched & (abs(ref - raw).max(axis=2) < .35)
        if keep.sum() < 60:
            continue
        # Each eligible photo gets the same total weight.
        inputs.append((raw[keep, :][:, [0, 2]] - raw[keep, :][:, [1]]) / np.sqrt(keep.sum()))
        outputs.append((ref - raw)[keep, :] / np.sqrt(keep.sum()))
    x, y = np.vstack(inputs), np.vstack(outputs)
    # Ridge regression towards identity. Express the correction as a
    # combination of R-G and B-G, so all neutral grays are unchanged.
    weights = np.linalg.solve(x.T @ x + .25 * np.eye(2), x.T @ y)
    return weights.T


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path)
    args = parser.parse_args()
    samples = json.loads(MANIFEST.read_text())['samples']
    for model in sorted(set(s['model'] for s in samples)):
        ids = [s['id'] for s in samples if s['model'] == model]
        print(model, fit(args.baseline / 'pairs', ids).round(5))
