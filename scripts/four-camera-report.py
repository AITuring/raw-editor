"""Audit desktop TIFF samples and build paired evidence against the embedded JPEG."""
import argparse
import csv
import io
import json
import os
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image, ImageCms


def float_box_rgb(image):
    """Downsample each channel before rounding, preserving fractional codes."""
    channels = [np.asarray(c.convert('F').resize((96, 96), Image.Resampling.BOX))
                for c in image.split()]
    return np.stack(channels, axis=2) / 255

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / 'tests/acceptance/four-camera-raw.json'
DEFAULT_DIR = ROOT / 'src/assets/test/four-camera'


def read_rgb16(path):
    # Pillow presents RGB16 as RGB8. Read the actual unsigned samples from strips.
    with path.open('rb') as src:
        order = '<' if src.read(2) == b'II' else '>'
    with Image.open(path) as image:
        tags = image.tag_v2
        w, h = image.size
        if (tags[258] != (16, 16, 16) or tags[259] != 1 or tags[262] != 2
                or tags.get(284, 1) != 1 or tags.get(317, 1) != 1 or tags.get(274, 1) != 1):
            raise ValueError(f'{path}: expected upright, uncompressed interleaved RGB16')
        profile = ImageCms.getProfileDescription(ImageCms.getOpenProfile(io.BytesIO(tags[34675]))).strip()
        if 'srgb' not in profile.lower():
            raise ValueError(f'{path}: unexpected ICC {profile}')
        offsets, counts = tags[273], tags[279]
        if (sum(counts) != w * h * 6 or len(offsets) != len(counts)
                or any(a + b != c for a, b, c in zip(offsets, counts, offsets[1:]))):
            raise ValueError(f'{path}: incomplete or discontiguous TIFF')
    data = np.memmap(path, mode='r', dtype=order + 'u2', offset=offsets[0], shape=(h, w, 3))
    return data, profile


def inspect_tiff(path):
    data, profile = read_rgb16(path)
    h, w, _ = data.shape
    hist = np.zeros(65536, dtype=np.int64)
    black = white = high = zero = 0
    for start in range(0, h, 128):
        r, g, b = data[start:start + 128].transpose(2, 0, 1)
        hist += np.bincount(r.ravel(), minlength=65536)
        black += np.count_nonzero((r | g | b) == 0)
        white += np.count_nonzero((r & g & b) == 65535)
        high += np.count_nonzero((r == 65535) | (g == 65535) | (b == 65535))
        zero += np.count_nonzero((r == 0) | (g == 0) | (b == 0))
    levels = int(np.count_nonzero(hist))
    if levels <= 256 or int(hist[::257].sum()) == w * h:
        raise ValueError(f'{path}: no red-channel precision beyond 8 bits')
    metrics = dict(width=w, height=h, icc=profile, levels=levels)
    for key, n in [('black', black), ('white', white), ('high', high), ('zero', zero)]:
        metrics[key] = round(n * 100 / (w * h), 6)
    return metrics


def compare(camera, editor):
    # Paired summaries use small matched images. Lens corrections can shift edges.
    result = {}
    luma = []
    linear = []
    for name, image in [('camera', camera), ('editor', editor)]:
        px = np.asarray(image.resize((192, 192), Image.Resampling.BOX), dtype=np.float32) / 255
        y = px @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        luma.append(y)
        linear.append(np.where(px < .04045, px / 12.92, ((px + .055) / 1.055) ** 2.4)
                      @ np.array([.2126, .7152, .0722], dtype=np.float32))
        result[name + 'Mean'] = round(float(y.mean() * 255), 2)
        result[name + 'Chroma'] = round(float(np.ptp(px, axis=2).mean() * 255), 2)
        result[name + 'P99'] = round(float(np.percentile(y, 99) * 255), 2)
    a, b = luma
    result['corr'] = round(float(np.corrcoef(a.ravel(), b.ravel())[0, 1]), 4)
    mid = (a > .15) & (a < .85)
    result['midCoverage'] = round(float(mid.mean() * 100), 2)
    result['midEV'] = (round(float(np.median(np.log2((linear[1][mid] + 1e-5) /
                                                    (linear[0][mid] + 1e-5)))), 3)
                       if mid.mean() > .01 else None)
    return result


def inspect(sample, root, out):
    key = sample['id']
    raw = root / sample['relativePath']
    path = out / 'tiff' / (key + '.tiff')
    info = json.loads(path.with_suffix('.json').read_text())
    if info['source'] != sample['sha256']:
        raise ValueError(f'{key}: unexpected source')
    metrics = inspect_tiff(path)
    embedded = subprocess.check_output(['exiftool', '-b', '-JpgFromRaw', str(raw)])
    with Image.open(io.BytesIO(embedded)) as original, Image.open(path) as developed:
        rotation = {1: None, 6: Image.Transpose.ROTATE_270, 8: Image.Transpose.ROTATE_90}[sample['orientation']]
        camera = original.transpose(rotation) if rotation is not None else original
        if camera.size != developed.size:
            raise ValueError(f'{key}: {camera.size} in camera vs {developed.size} exported')
        width, height = camera.size
        box = (width//2-320, height//2-320, width//2+320, height//2+320)
        for name, img in [('camera', camera), ('editor', developed)]:
            img.crop(box).save(out / 'pairs' / f'{key}-{name}-detail.png')
            img.thumbnail((1200, 1200), Image.Resampling.LANCZOS)
            img.save(out / 'pairs' / f'{key}-{name}.jpg', quality=95, subsampling=0)
        metrics.update(compare(camera, developed))
    return dict(id=key, camera=key.split('-')[0], scene=sample['scene'], iso=sample['iso'],
                seconds=info['seconds'], **metrics)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--extra', action='store_true', help='Use the 40 independent samples under --root')
    parser.add_argument('--root', type=Path, default=Path(os.getenv('RAW_EDITOR_FOUR_CAMERA_DIR', DEFAULT_DIR)))
    parser.add_argument('--only', nargs='+')
    args = parser.parse_args()
    out = args.out.resolve()
    (out / 'pairs').mkdir(exist_ok=True)
    manifest = MANIFEST.with_name('four-camera-extra-40.json') if args.extra else MANIFEST
    samples = json.loads(manifest.read_text(encoding='utf-8'))['samples']
    if args.only:
        samples = [s for s in samples if s['id'] in args.only]
        if len(samples) != len(set(args.only)):
            raise ValueError('Unknown ID')
    results = []
    for s in samples:
        result = inspect(s, args.root.resolve(), out)
        results.append(result)
        print(result['id'], result['levels'], result['midEV'], result['corr'], flush=True)
    with (out / 'metrics.csv').open('w', encoding='utf-8-sig', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=list(results[0]))
        writer.writeheader()
        writer.writerows(results)
    (out / 'metrics.json').write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding='utf-8')


if __name__ == '__main__':
    main()
