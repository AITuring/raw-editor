"""Prepare isolated raw copies or compare real Camera Raw TIFFs with two editor runs."""
import argparse
import csv
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
from statistics import median

import numpy as np
from PIL import Image, ImageCms

HERE = Path(__file__).resolve().parent
raw = runpy.run_path(str(HERE / 'four-camera-raw.py'))
reports = runpy.run_path(str(HERE / 'four-camera-report.py'))
# Historical empty recipes predate V12. Explicit process versions take precedence.
ARCHIVED_DEFAULTS = {
    'a1de1366e3e897944fa9de94fe5ce22983965bc9eb024dae5ed6a9ebe671a7c9': 11,
    '330893c7f59838e5efed66adf8bf803a153a291aacfe06bd534e620a70c12dfb': 10,
    '999a60074388622fab0776bf5772e5ad93753690c390ca954821306803d16eea': 9,
    '3b8a018b36ecf00b452d9ec6c5d1b8f042758924c572c555de3d7c7b130cafbc': 8,
    '82032b8353e2380ce2cc04b17df79761fd6df450f0cf7063918a6b7a6de803ff': 7,
    '822e7f8b046e52471fe7c4bd226502da63d16880af015d880f5212a8c8d57e72': 5,
    'a0e74d86f297ca700e49122a6b13a24f3e8f36807ed55b90a404ab0b16c3867d': 6,
}
Y = np.array([.2126, .7152, .0722], dtype=np.float32)


def save_csv(path, rows):
    with path.open('w', encoding='utf-8-sig', newline='') as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


def prepare(folder, samples, root):
    (folder / 'raw').mkdir(parents=True)
    (folder / 'tiff').mkdir()
    for s in samples:
        source = root / s['relativePath']
        shutil.copyfile(source, folder / 'raw' / (s['id'] + source.suffix))
    shutil.copyfile(HERE / 'four-camera-acr.jsx', folder / 'compare.jsx')
    print('In Photoshop select File > Scripts > Browse:', folder / 'compare.jsx')


def export_reference(folder, s):
    key = s['id']
    source = folder / 'raw' / (key + Path(s['relativePath']).suffix)
    if raw['digest'](source) != s['sha256']:
        raise ValueError('Unexpected RAW copy ' + key)
    dest = folder / 'tiff' / (key + '.tif')
    tags = ('Version ProcessVersion WhiteBalance Exposure2012 Shadows2012 Highlights2012 '
            'Sharpness LuminanceSmoothing ColorNoiseReduction CameraProfile LookName LensProfileEnable')
    meta = json.loads(subprocess.check_output([
        'exiftool', '-j', '-Model', '-ISO', '-Software',
        *['-XMP-crs:' + tag for tag in tags.split()], str(dest)
    ]))[0]
    del meta['SourceFile']
    if not (meta.get('Version') and meta.get('ProcessVersion') and meta.get('LookName')
            and meta.get('Model') == s['model'] and meta.get('ISO') == s['iso']):
        raise ValueError(f'{key}: missing or inconsistent Camera Raw metadata {meta}')
    with Image.open(dest) as im:
        profile = ImageCms.getProfileDescription(ImageCms.getOpenProfile(io.BytesIO(im.info['icc_profile'])))
        if (im.mode != 'RGB' or im.tag_v2[258] != (16, 16, 16)
                or im.tag_v2.get(274, 1) != 1 or 'srgb' not in profile.lower()):
            raise ValueError('Expected upright 16-bit sRGB TIFF: ' + key)
        w, h = im.size
        base = folder / 'pairs' / (key + '-acr')
        im.crop((w//2-320, h//2-320, w//2+320, h//2+320)).save(str(base) + '-detail.png')
        im.thumbnail((1200, 1200), Image.Resampling.LANCZOS)
        im.save(str(base) + '.jpg', quality=95, subsampling=0)
    return dict(id=key, width=w, height=h, source=s['sha256'], output=raw['digest'](dest), **meta)


def reference(folder, samples):
    (folder / 'pairs').mkdir(exist_ok=True)
    logs = {l.split('\t')[0].rsplit('.', 1)[0] for l in (folder / 'acr.tsv').read_text().splitlines()
            if l.endswith('sRGB IEC61966-2.1')}
    missing = [s['id'] for s in samples if s['id'] not in logs]
    if missing:
        raise ValueError(f'Incomplete Photoshop run: missing {missing}')
    for s in samples:
        key = s['id']
        receipt = folder / 'tiff' / (key + '.json')
        if not receipt.exists():
            meta = export_reference(folder, s)
            receipt.write_text(json.dumps(meta, indent=2))
            print(key, meta['LookName'], flush=True)


def blocks(y):
    # One 16x16 block per cell, averaged onto a 4x4 grid for structural contrast.
    tiles = y.reshape(40, 16, 40, 16).transpose(0, 2, 1, 3)
    low = tiles.reshape(40, 40, 4, 4, 4, 4).mean(axis=(3, 5))
    return tiles, low.std(axis=(2, 3))


def read_crop(stem):
    with Image.open(str(stem) + '-detail.png') as im:
        rgb = np.asarray(im, dtype=np.float32)
    if rgb.shape != (640, 640, 3):
        raise ValueError('Unexpected crop shape for ' + str(stem))
    return rgb


def average(image, scale):
    return image.reshape(640//scale, scale, 640//scale, scale, -1).mean(axis=(1, 3))


def detail(rgb, guide):
    y = rgb @ Y
    tiles, structure = blocks(y)
    flat = tiles[structure <= np.percentile(structure, 25)]
    def p90(a):
        return round(float(np.percentile(abs(np.diff(a, axis=-1)), 90)), 3)
    stats = dict(rg=p90(rgb[..., 0]-rgb[..., 1]), bg=p90(rgb[..., 2]-rgb[..., 1]),
                 y=p90(y), flat=p90(flat), edge=round(float(np.percentile(structure, 95)), 3))
    # Diagnostic for magenta fringes in bright metallic reflections.
    # Real pink light can satisfy this test as well. Inspect the crops.
    red, green, blue = np.moveaxis(rgb, -1, 0)
    stats['pink'] = int(np.count_nonzero((red >= 240) & (blue >= 200)
                                       & (blue - green >= 10) & (red - green >= 15)))
    # Relative grain scale in fixed flat tiles. Only take differences
    # inside a tile so we never measure the jump between unrelated tiles.
    _, guide_structure = blocks(guide)
    patch = tiles[guide_structure <= np.percentile(guide_structure, 25)].astype(np.float64)
    # Remove each tile's DC component. Pool horizontal and vertical pairs
    # within the same tile and normalize by their joint RMS energy.
    centered = patch - patch.mean(axis=(1, 2), keepdims=True)
    for lag in (1, 4):
        pairs = [(centered[:, lag:], centered[:, :-lag]),
                 (centered[:, :, lag:], centered[:, :, :-lag])]
        energy = sum(np.sum(a*a) + np.sum(b*b) for a, b in pairs)
        cross = sum(np.sum(a*b) for a, b in pairs)
        stats['corr' + str(lag)] = round(float(2 * cross / energy), 5) if energy else None

    def rms_difference(pixels, lag):
        dx = pixels[:, :, lag:] - pixels[:, :, :-lag]
        dy = pixels[:, lag:] - pixels[:, :-lag]
        return round(float(np.sqrt((np.mean(dx*dx) + np.mean(dy*dy)) / 2)), 5)

    for lag in (1, 2, 4, 8):
        stats['rms' + str(lag)] = rms_difference(patch, lag)
    # Average 4x4 first to remove single-site grain. No differences
    # between unrelated 16px tiles are included.
    reduced = patch.reshape(-1, 4, 4, 4, 4).mean(axis=(2, 4))
    stats['coarse'] = rms_difference(reduced, 1)
    stats['coarse8'] = rms_difference(reduced, 2)
    for lag in (1, 2):
        denom = stats['rms4']
        stats['grain' + str(lag)] = round(stats['rms' + str(lag)] / denom, 5) if denom else None
    # Same baseline luminance mask for all three renders. Measure broad
    # chroma variation independently of the adjacent-pixel noise metric.
    chroma = rgb[..., [0, 2]] - rgb[..., [1]]
    for scale in (4, 8, 16, 32):
        dy = abs(np.diff(average(guide, scale)[..., 0], axis=1))
        dc = np.linalg.norm(np.diff(average(chroma, scale), axis=1), axis=2)
        stats['color' + str(scale)] = round(float(np.percentile(dc[dy <= np.median(dy)], 90)), 3)
    # Downsample by two to attenuate single-pixel noise. Use consistent,
    # strongly directional structure in the baseline to locate strokes.
    gy, gx = np.gradient(average(guide, 2)[..., 0])
    def pool(values):
        return values.reshape(40, 8, 40, 8).mean(axis=(1, 3))
    energy = pool(gx*gx + gy*gy)
    coherence = np.hypot(pool(gx*gx - gy*gy), 2*pool(gx*gy)) / (energy + 1e-6)
    region = (energy >= np.median(energy)) & (coherence >= np.percentile(coherence, 75))
    small = average(y, 2)[..., 0]
    g = np.hypot(*np.gradient(small))
    selected = g.reshape(40, 8, 40, 8).transpose(0, 2, 1, 3)[region]
    stats['stroke'] = round(float(np.percentile(selected, 75)), 3) if selected.size else None
    # Changing the exposure also scales gradients. Normalize by each
    # selected tile's mean, with a floor to avoid amplifying deep black.
    relative = selected / np.maximum(16., pool(small)[region, None, None])
    stats['localContrast'] = round(float(np.percentile(relative, 75)), 5) if selected.size else None
    return stats


def lab(im):
    px = np.asarray(im.resize((96, 96), Image.Resampling.BOX), dtype=np.float32)/255
    rgb = np.where(px < .04045, px/12.92, ((px+.055)/1.055)**2.4)
    xyz = rgb @ np.array([[.4124564, .3575761, .1804375], [.2126729, .7151522, .0721750],
                          [.0193339, .1191920, .9503041]]).T
    xyz /= [.95047, 1., 1.08883]
    x, y, z = np.where(xyz > (6/29)**3, np.cbrt(xyz), xyz*(29/6)**2/3+4/29).transpose(2, 0, 1)
    return px @ Y, np.stack([500*(x-y), 200*(y-z)], -1)


def compare(ref, editor):
    metrics = reports['compare'](ref, editor)
    a, ab = lab(ref)
    b, other = lab(editor)
    mid = (a > .15) & (a < .85) & (np.hypot(*np.gradient(a)) < .04)
    shadow = (a > .02) & (a < .15)
    def measure(values):
        return round(float(np.median(values)), 3) if values.size >= 96 else None
    metrics['ab'] = measure(np.linalg.norm(ab[mid]-other[mid], axis=1))
    metrics['shadow'] = measure((b-a)[shadow]*255)
    metrics['shadowAbs'] = measure(abs(b-a)[shadow]*255)
    # Compare the same coarse transitions inside the reference shadows.
    # Reject flat cells and large edges that can move with lens correction.
    transitions = []
    for x, y, mask in [(a, b, shadow), (a.T, b.T, shadow.T)]:
        step = abs(np.diff(x, axis=1))*255
        use = mask[:, 1:] & mask[:, :-1] & (step >= 2) & (step <= 16)
        transitions.append((abs(np.diff(y, axis=1))*255 / np.maximum(step, 2))[use])
    metrics['shadowContrastRatio'] = measure(np.concatenate(transitions))
    return metrics


def z6_white_balance(samples, directory):
    """Optional capture metadata. Archived comparisons may lack the RAWs."""
    if not directory or not shutil.which('exiftool'):
        return {}
    selected = [(s, (directory/s['relativePath']).resolve()) for s in samples
                if s['model'] == 'NIKON Z 6']
    if not selected or not all(path.is_file() for _, path in selected):
        return {}
    ids = {}
    for s, path in selected:
        if raw['digest'](path) != s['sha256']:
            raise ValueError('Wrong source for white balance: ' + s['id'])
        ids[path] = s['id']
    entries = json.loads(subprocess.check_output(['exiftool', '-j', '-n', '-WB_RBLevels', *ids]))
    result = {}
    for entry in entries:
        gains = str(entry.get('WB_RBLevels', '')).split()
        if len(gains) >= 2:
            r, b = map(float, gains[:2])
            if r > 0 and b > 0 and np.isfinite(b/r):
                result[ids[Path(entry['SourceFile'])]] = round(b/r, 6)
    return result


def report(root, baseline, samples, directory=None):
    versions = (baseline, root / 'trial')
    if baseline.resolve() in {root.resolve(), versions[1].resolve()}:
        raise ValueError('Pass a separate baseline directory')
    process = []
    for folder in versions:
        run = json.loads((folder / 'run.json').read_text())
        opts = run['settings']
        process.append(opts.get('processVersion', ARCHIVED_DEFAULTS.get(run['binarySha256'], 12)))
        if (run['depth'] != 16 or run['space'] != 'srgb'
                or opts.get('toneMapper', 'basic') != 'basic' or opts.get('cameraProfile', 'standard') != 'standard'
                or set(opts) - {'processVersion', 'toneMapper', 'cameraProfile'}):
            raise ValueError('Expected a default sRGB Basic run: ' + str(folder))
    if process not in ([5, 6], [6, 7], [7, 8], [8, 9], [9, 10], [10, 11], [11, 12]):
        raise ValueError(f'Expected sequential process versions between V5 and V12 runs, got {process}')
    wb = z6_white_balance(samples, directory) if process[1] >= 10 else {}
    groups = runpy.run_path(str(HERE / 'four-camera-map.py'))['groups']
    held_out = {s['id'] for _, _, subset in groups(samples) for s in subset}
    metrics = [{m['id']: m for m in json.loads((p / 'metrics.json').read_text())} for p in versions]
    (root / 'pairs').mkdir(exist_ok=True)
    rows, settings, details = [], [], []
    for s in samples:
        key = s['id']
        meta = json.loads((root / 'acr' / 'tiff' / (key + '.json')).read_text())
        settings.append(meta)
        if meta['source'] != s['sha256'] or meta['id'] != key:
            raise ValueError('Mismatched reference ' + key)
        for run in versions:
            receipt = json.loads((run / 'tiff' / (key + '.json')).read_text())
            if receipt['source'] != meta['source']:
                raise ValueError('Mismatched source ' + key)
        if any((m[key]['width'], m[key]['height']) != (meta['width'], meta['height']) for m in metrics):
            raise ValueError('Different output dimensions: ' + key)
        for ext in ['.jpg', '-detail.png']:
            shutil.copyfile(baseline / 'pairs' / (key + '-editor' + ext), root / 'pairs' / (key + '-editor' + ext))
        stems = [root / 'acr' / 'pairs' / (key + '-acr')] + [p / 'pairs' / (key + '-editor') for p in versions]
        stats = dict(id=key, iso=s['iso'])
        if wb:
            stats['z6BlueRed'] = wb.get(key)
        if process[1] >= 7:
            stats['split'] = 'holdout' if key in held_out else 'fit'
        crops = [read_crop(stem) for stem in stems]
        guide = crops[1] @ Y.astype(np.float64)
        for name, crop in zip(('Acr', 'Base', 'Trial'), crops):
            stats.update({k+name: v for k, v in detail(crop, guide).items()})
        with Image.open(stems[0].with_suffix('.jpg')) as ref:
            for stem, group in zip(stems[1:], metrics):
                with Image.open(stem.with_suffix('.jpg')) as im:
                    group[key].update(compare(ref, im))
        details.append(stats)
        rows.append(dict(base=metrics[0][key], test=metrics[1][key], detail=stats))
    consistency = ('Version', 'LookName', 'ProcessVersion', 'WhiteBalance', 'Exposure2012', 'Sharpness',
                   'LuminanceSmoothing', 'ColorNoiseReduction', 'Highlights2012', 'Shadows2012')
    if len({tuple(s[k] for k in consistency) for s in settings}) != 1:
        raise ValueError('Mixed Camera Raw settings')
    save_csv(root / 'detail.csv', details)
    save_csv(root / 'acr' / 'settings.csv', settings)
    for name, group in zip(['metrics', f'v{process[1]}'], metrics):
        save_csv(root / (name+'.csv'), list(group.values()))
    data = dict(rows=rows, settings=[dict(processVersion=v) for v in process],
                reference='Camera Raw ' + str(settings[0]['Version']) + ' · ' + settings[0]['LookName'])
    (root / 'acr-comparison.json').write_text(json.dumps(data, ensure_ascii=False, indent=2))
    template = (HERE / 'four-camera-viewer.html').read_text()
    (root / 'report.html').write_text(template.replace('/*REPORT_DATA*/ null', json.dumps(data).replace('<', r'\u003c')))
    for k in ['midEV', 'ab', 'shadow', 'shadowAbs', 'shadowContrastRatio']:
        pairs = [(r['base'][k], r['test'][k]) for r in rows if None not in (r['base'][k], r['test'][k])]
        print(k, len(pairs), [median(v) for v in zip(*pairs)], [median(map(abs,v)) for v in zip(*pairs)])
    for k in ['flat', 'edge', 'y', 'rg', 'bg', 'color4', 'color8', 'color16', 'color32', 'stroke', 'localContrast', 'rms1', 'rms2', 'rms4', 'grain1', 'grain2', 'coarse', 'coarse8', 'corr1', 'corr4']:
        high = [r for r in details if r['iso'] >= 2500 and all(r[k+v] is not None for v in ('Acr', 'Base', 'Trial'))]
        if high:
            gaps = [(abs(r[k+'Base'] - r[k+'Acr']), abs(r[k+'Trial'] - r[k+'Acr'])) for r in high]
            print(k, [median(r[k+v] for r in high) for v in ('Acr', 'Base', 'Trial')],
                  'median absolute gap', [median(g) for g in zip(*gaps)],
                  'closer', sum(new < old for old, new in gaps), '/', len(gaps))
    if process[1] >= 7:
        for split in ('fit', 'holdout'):
            valid = [r for r in rows if r['detail']['split'] == split and r['base']['ab'] is not None]
            if valid:
                print(split, len(valid), [median(r[v]['ab'] for r in valid) for v in ('base', 'test')])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--root', type=Path, default=Path(os.getenv('RAW_EDITOR_FOUR_CAMERA_DIR', raw['DEFAULT_DIR'])))
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument('--prepare', action='store_true')
    action.add_argument('--inspect', action='store_true')
    action.add_argument('--baseline', type=Path)
    args = parser.parse_args()
    folder = args.out.resolve() / 'acr'
    samples = json.loads(raw['MANIFEST'].read_text())['samples']
    if args.prepare:
        prepare(folder, raw['verify'](args.root.resolve()), args.root)
    elif args.inspect:
        reference(folder, samples)
    else:
        report(args.out, args.baseline, samples, args.root)
