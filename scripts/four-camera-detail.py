"""Summarize the aligned editor crops in the V4/V5 comparison without re-rendering."""
import argparse
import csv
import json
from pathlib import Path
from statistics import median

import numpy as np
from PIL import Image

MANIFEST = Path(__file__).resolve().parents[1] / 'tests/acceptance/four-camera-raw.json'


def crop_stats(folder, key):
    with Image.open(folder / 'pairs' / (key + '-editor-detail.png')) as im:
        if im.mode != 'RGB' or im.size != (640, 640):
            raise ValueError('Expected a 640 × 640 RGB crop for ' + key)
        rgb = np.asarray(im, dtype=np.float32)
    # Do not move the region between versions. Include both red and blue
    # chroma residuals as well as a longer baseline for broad color mottling.
    r, g, b = rgb.transpose(2, 0, 1)
    y = .2126 * r + .7152 * g + .0722 * b
    def p90(channel, stride=1):
        return float(np.percentile(abs(channel[:, stride:] - channel[:, :-stride]), 90))
    return dict(rg=p90(r-g), bg=p90(b-g), rg8=p90(r-g, 8), bg8=p90(b-g, 8), y=p90(y))


def lightbox(path):
    with Image.open(path) as im:
        rgb = np.asarray(im)
        w, h = im.size
        roi = rgb[round(h*.885):round(h*.915), round(w*.755):round(w*.785)]
        return np.median(roi, axis=(0, 1)).tolist()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    a, b = args.out, args.out / 'trial'
    samples = json.loads(MANIFEST.read_text(encoding='utf8'))['samples']
    results = []
    for s in samples:
        key = s['id']
        for folder in (a, b):
            receipt = json.loads((folder / 'tiff' / (key + '.json')).read_text())
            if receipt['source'] != s['sha256']:
                raise ValueError('Different RAW input for ' + key)
        before, after = crop_stats(a, key), crop_stats(b, key)
        row = dict(id=key, iso=s['iso'])
        for metric in before:
            row[metric + 'Base'] = round(before[metric], 4)
            row[metric + 'Trial'] = round(after[metric], 4)
        results.append(row)

    with (a / 'detail.csv').open('w', encoding='utf-8-sig', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=list(results[0]))
        writer.writeheader()
        writer.writerows(results)
    (a / 'detail.json').write_text(json.dumps(results, indent=2), encoding='utf-8')
    group = [r for r in results if r['iso'] >= 2500]
    print('ISO >= 2500:', len(group))
    for metric in ('rg', 'bg', 'rg8', 'bg8', 'y'):
        old = [r[metric + 'Base'] for r in group]
        new = [r[metric + 'Trial'] for r in group]
        print(metric, median(old), '->', median(new), 'lower:', sum(x < y for x, y in zip(new, old)))
    print('DSC_3758 RGB medians (camera, baseline, trial):')
    for folder, kind in [(a, 'camera'), (a, 'editor'), (b, 'editor')]:
        print(lightbox(folder / 'pairs' / ('Nikon_Z6-DSC_3758-' + kind + '.jpg')))


if __name__ == '__main__':
    main()
