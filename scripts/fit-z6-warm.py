"""Estimate the V13 Z 6 warm-light red term from an archived V12 comparison."""
import argparse
import json
from pathlib import Path
import runpy

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
z6 = runpy.run_path(str(HERE / 'four-camera-z6.py'))
reports = runpy.run_path(str(HERE / 'four-camera-report.py'))
Y = z6['Y']


def read(root, folder, sample, label):
    key = sample['id']
    receipt = json.loads((root / folder / 'tiff' / (key + '.json')).read_text())
    if receipt['source'] != sample['sha256']:
        raise ValueError('Wrong source for ' + key)
    with Image.open(root / folder / 'pairs' / f'{key}-{label}.jpg') as im:
        return reports['float_box_rgb'](im)


def observations(ref, editor):
    luma = ref @ Y
    mask = ((luma > .15) & (luma < .85) & (np.hypot(*np.gradient(luma)) < .04)
            & (editor.min(axis=2) > .08) & (editor.max(axis=2) < .84))
    if mask.sum() < 96:
        return None
    grid = np.linspace(0, 1, 4097)
    rgb = np.interp(editor[mask], z6['basic'](grid), grid)
    red, green, _ = rgb.T
    amount = np.maximum(red - green, 0) * np.clip((rgb.min(1)/rgb.max(1) - .04)/.2, 0, 1)
    direction = amount[:, None] * np.array([1., -Y[0]/Y[1], 0.])
    base = z6['ab'](z6['basic'](rgb))
    slope = (z6['ab'](z6['basic'](rgb + .001*direction)) - base) / .001
    error = z6['ab'](ref[mask]) - base
    # One vote per scene. Reduce the influence of mismatched geometry.
    weight = 1 / (1 + np.sum(error**2, axis=1)/1.25**2)
    return (len(slope), np.mean(np.sum(slope**2, axis=1)*weight),
            np.mean(np.sum(slope*error, axis=1)*weight))


def fit(root):
    report = json.loads((root / 'acr-comparison.json').read_text())
    if report['settings'][1]['processVersion'] != 12:
        raise ValueError('Expected a V12 trial')
    metadata = {row['test']['id']: row['detail'] for row in report['rows']}
    samples = json.loads(reports['MANIFEST'].read_text())['samples']
    train = next(t for model, t, _ in z6['mapping']['groups'](samples) if model == 'NIKON Z 6')
    lhs, rhs = 0., 0.
    for sample in train:
        key = sample['id']
        wb = metadata[key].get('z6BlueRed')
        if wb is None:
            raise ValueError('Missing capture white balance for ' + key)
        if wb < 1.5:
            continue
        data = observations(read(root, 'acr', sample, 'acr'), read(root, 'trial', sample, 'editor'))
        if data is not None:
            count, a, b = data
            print(key, count)
            lhs += a
            rhs += b
    if lhs <= 0:
        raise ValueError('No warm training patches with red information')
    return rhs / (lhs + 90.)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('v12_report', type=Path)
    print(f'gain={fit(parser.parse_args().v12_report):.8f}')
