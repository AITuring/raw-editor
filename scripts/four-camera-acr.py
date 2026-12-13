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
color = runpy.run_path(str(HERE / 'color-difference.py'))
# Pin archived empty recipes to their build. Explicit process versions take precedence.
ARCHIVED_DEFAULTS = {
    '51028ac7fad39ea099dec925e103c561d5e8e2585325db5c4b3b559b809aed87': 21,
    '6a920e8649998df981595372d1f06ed18ec9b48f626fe157c744aa8678fb7c5f': 21,
    '0da27217ef19c75e59bc32527e8b17d99e5fe02a001fc8793a9c0f1438ac51b5': 21,
    'f5d9e3ad7fe958ef67a2d7cbf883bfdb96c0f868386c5db1cc9f980a6285607f': 21,
    '2b3fa63e4ab5e2e9c85dcb5935cba879ea0bb3ab46e728069b709f2977fa9338': 21,
    '340d038efece210392a37c63961aaf9a9ff3f567d716526b25ce5b61c73607a8': 21,
    'b7321afa1a036b7e52eba89f5d2d7bfec976fcaa4518ef28e8d20807434d506c': 21,
    'fc496413406a2b1aa89d6ffb6cce99c3791514e58606909332d9884c2615615f': 19,
    '79629b5641b26cf5aedc680a0fdba9120be9af15e8a0d218a287d005622f05f2': 19,
    'fac20da44a4743372f9d051b129ebf16f8e767add0aa3ef63685edcec142636e': 19,
    'c5939f22c368ef4639990278a40f2b06aaeb359e40164fe9d494f19ad4afc675': 19,
    'c9a82533ba59f36b30077d1c12b94293e264954931997ed798236acea17b2691': 18,
    '699ec1539505534372a1e360935eb0893943453c189ab4dc6633b0951dd79d87': 17,
    '55787025cb9a21f4a985dc54e7fdea4ba15c7fec960db5650d19ba28b6ea6afb': 17,
    'c5891e5f83ee111402b807f606851e3ad8277d7291350a39127bed37ca7352e9': 17,
    '2e38bf3756501437482300bdf4610557c7997a7115ff1ed52d07f1a648fb58ca': 16,
    '1b4c122dd993d82928e8ba816b1ce7c4cc8297a50c81e11f01036c52b484c3a6': 16,
    '4ba86d52a3609bf486be19b7c383649133383d66cb7cc5f0335fb68980516e39': 15,
    'dae8d184e4e73402e59f378f432fb2b3f6bc026fdea203c457259311d8b8ade6': 15,
    '5bd4a5f497a8c8f8f12cae3ac071afa417fb541d378a967f067cf0acfd7d1fd5': 15,
    '9463d4e0726585f41bd99adf201cc9aa14d089b96a6190adeed75dd2d9b356f2': 14,
    '1fb033f68dc363902ff1a692a7af19841fae4b9169aae021221ce8481d12a2c3': 14,
    '740d2a3526cbf689dfeef436d30321f5f57427062a888f90def1ec6d60ee1ea4': 14,
    '985ad6314987be990ef703972d1f8f78229a2900788e71448eb12c63cd61a5ea': 13,
    '05fb8728b6daade2c311abcad34e788870ff4ca795b97c227aa85aadfff785c7': 12,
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
    # A full-depth audit can be available for just one of the two batches.
    fields = list(dict.fromkeys(k for row in rows for k in row))
    with path.open('w', encoding='utf-8-sig', newline='') as f:
        writer = csv.DictWriter(f, fieldnames=fields)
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


TRANSITION_METRICS = ('edgeDetail', 'edgeChroma', 'edgeColor', 'highlightStep', 'highlightChroma')
SHADOW_METRICS = ('shadowFine', 'shadowCoarse', 'shadowChroma', 'shadowTexture')
GRAIN_METRICS = ('shadowCluster', 'shadowCoarseShare')
DISTRIBUTION_METRICS = ('shadowClusterW1', 'shadowClusterTail75')


def grain_distribution(fine_energy, coarse):
    """Spatial concentration and coarse share in each fixed 16x16 shadow tile.

    Coarse is a 4x4 field of luminance residuals at 4 px spacing. Test all nine
    8x8 windows within a tile so clusters crossing its center count too. Use
    mean energy across each scale for the share, not the sum across different
    numbers of samples. An absent band scores zero and never changes coverage.
    """
    power = coarse.astype(np.float64)**2
    windows = (power[..., :-1, :-1] + power[..., 1:, :-1] +
               power[..., :-1, 1:] + power[..., 1:, 1:])
    total = power.sum(axis=(-2, -1))
    coarse_energy = total / 16.
    combined = fine_energy + coarse_energy
    zero = np.zeros_like(total)
    cluster = np.divide(100. * windows.max(axis=(-2, -1)), total, out=zero.copy(), where=total > 0.)
    share = np.divide(100. * coarse_energy, combined, out=zero, where=combined > 0.)
    return cluster, share


def cluster_distribution(samples):
    """Distances to ACR for equal-mass empirical distributions on one shared mask."""
    if samples is None:
        return {metric + suffix: None for metric in DISTRIBUTION_METRICS
                for suffix in ('Acr', 'Base', 'Trial', 'GapBase', 'GapTrial')}
    ordered = np.sort(samples, axis=1)
    distances = np.abs(ordered - ordered[0]).mean(axis=1)
    tails = 100. * (samples > 75.).mean(axis=1)
    stats = {}
    for metric, values in zip(DISTRIBUTION_METRICS, (distances, tails)):
        for i, suffix in enumerate(('Acr', 'Base', 'Trial')):
            stats[metric + suffix] = round(float(values[i]), 5)
            if i:
                stats[metric + 'Gap' + suffix] = round(float(abs(values[i] - values[0])), 5)
    return stats


def transitions(acr, base, trial, *, shadows=False, grain=False, distribution=False,
                weak_edges=False, peak_noise=False):
    """Compare 16 px tiles with shared structure. Trial never determines inclusion.

    Integer sRGB codes in floating point, matching the center PNGs. We compare
    distributions within a tile, not full-resolution pixels across renderers.
    A local gradient check rejects many lens shifts, but is not registration.
    """
    def tiles(rgb):
        return rgb.reshape(40, 16, 40, 16, 3).transpose(0, 2, 1, 3, 4)

    def reduce2(rgb):
        return (rgb[..., ::2, ::2, :] + rgb[..., ::2, 1::2, :] +
                rgb[..., 1::2, ::2, :] + rgb[..., 1::2, 1::2, :]) * .25

    def central(y):
        return ((y[..., 1:-1, 2:] - y[..., 1:-1, :-2]) * .5,
                (y[..., 2:, 1:-1] - y[..., :-2, 1:-1]) * .5)

    def mean(z):
        return z.mean(axis=(-2, -1))

    def chroma(rgb):
        return rgb[..., ::2] - rgb[..., 1:2]

    grain = grain or distribution or peak_noise
    images = [tiles(rgb.astype(np.float32, copy=False)) for rgb in (acr, base, trial)]
    # Avoid cross-tile differences and attenuate pixel noise before selection.
    guide = np.stack([reduce2(image) @ Y for image in images[:2]])
    gx, gy = central(guide)
    xx, yy, xy = mean(gx*gx), mean(gy*gy), mean(gx*gy)
    energy = xx + yy
    coherence = np.hypot(xx - yy, 2*xy) / (energy + 1e-7)
    # Positive, similarly oriented gradients occurring in the same area.
    corr = mean(gx[0]*gx[1] + gy[0]*gy[1]) / np.sqrt(energy[0]*energy[1] + 1e-7)
    shared = (corr >= .60) & (energy >= 16).all(axis=0)
    edge = shared & (coherence >= .60).all(axis=0)
    hi = shared & ((guide.max(axis=(-2, -1)) >= 190) &
                   (np.ptp(guide, axis=(-2, -1)) >= 24)).all(axis=0)
    stats = dict(directionTiles=int(edge.sum()), highlightTiles=int(hi.sum()))

    def save(key, values=None):
        for i, name in enumerate(('Acr', 'Base', 'Trial')):
            stats[key+name] = None if values is None else round(float(values[i].mean()), 5)
            if i:
                # Take absolute gaps before averaging so under/over-shoots
                # on different edges cannot cancel.
                stats[key+'Gap'+name] = (None if values is None else
                                        round(float(np.abs(values[i] - values[0]).mean()), 5))

    if weak_edges:
        # Include faint contours below the regular edge threshold. Use only
        # ACR to set the contrast range, and never select on the trial.
        weak = ((corr >= .60) & (coherence >= .60).all(axis=0)
                & (energy[0] >= 4.) & (energy[0] < 36.))
        stats['weakEdgeTiles'] = int(weak.sum())
        if stats['weakEdgeTiles']:
            # Signed projection rejects unrelated noise and reversed edges.
            dx, dy = central(np.stack([reduce2(image[weak]) @ Y for image in images]))
            response = 100. * mean(dx * dx[0] + dy * dy[0]) / energy[0, weak]
            save('weakEdge', response if stats['weakEdgeTiles'] >= 4 else None)
            # Fix both tails using the baseline alone. A global contrast
            # increase helps one tail while pushing the other farther away.
            for key, mask in (('attenuatedEdge', response[1] < 90.),
                              ('amplifiedEdge', response[1] > 110.)):
                count = int(mask.sum())
                stats[key+'Tiles'] = count
                save(key, response[:, mask] if count >= 4 else None)
        else:
            for key in ('weakEdge', 'attenuatedEdge', 'amplifiedEdge'):
                stats[key+'Tiles'] = 0
                save(key)

    if stats['directionTiles'] >= 4:
        # Normal to the dominant edge in the ACR structure tensor.
        angle = .5 * np.arctan2(2*xy[0, edge], xx[0, edge] - yy[0, edge])[:, None, None]
        rgb = np.stack([image[edge] for image in images])
        dx, dy = central(rgb @ Y)
        normal = dx*np.cos(angle) + dy*np.sin(angle)
        save('edgeDetail', np.percentile(np.abs(normal), 90, axis=(-2, -1)))
        # Fine chroma oscillations can be false color, noise or real detail.
        # Also track color after 4x4 pooling to expose global desaturation.
        c = chroma(rgb)
        residual = c[:, :, 1:-1, 1:-1] - .25 * (
            c[:, :, :-2, 1:-1] + c[:, :, 2:, 1:-1] + c[:, :, 1:-1, :-2] + c[:, :, 1:-1, 2:])
        save('edgeChroma', np.sqrt(mean(np.sum(residual**2, axis=-1))))
        save('edgeColor', mean(np.linalg.norm(reduce2(reduce2(c)), axis=-1)))
    else:
        for key in TRANSITION_METRICS[:3]:
            save(key)

    if stats['highlightTiles'] >= 4:
        rgb = np.stack([reduce2(image[hi]) for image in images])
        # Keep horizontal and vertical pairs touching a bright reference cell.
        # Even a single peak in the corner of a tile gives at least two pairs.
        a = np.concatenate([rgb[:, :, :-1].reshape(3, -1, 56, 3),
                            rgb[:, :, :, :-1].reshape(3, -1, 56, 3)], axis=2)
        b = np.concatenate([rgb[:, :, 1:].reshape(3, -1, 56, 3),
                            rgb[:, :, :, 1:].reshape(3, -1, 56, 3)], axis=2)
        bright = np.maximum(a[0] @ Y, b[0] @ Y) >= 160
        def p90(data):
            return np.nanpercentile(np.where(bright, data, np.nan), 90, axis=-1)
        save('highlightStep', p90(np.abs((a-b) @ Y)))
        save('highlightChroma', p90(np.linalg.norm(chroma(a-b), axis=-1)))
    else:
        for key in TRANSITION_METRICS[3:]:
            save(key)
    if not (shadows or grain):
        return stats

    # Exclude deep black and do not let darkening or blurring the trial move
    # a patch into the flat mask. Use both reference and baseline throughout.
    levels = mean(guide)
    dark = ((levels >= 6) & (levels <= 64) & (coherence < .60)).all(axis=0)
    structure = reduce2(guide[..., None])[..., 0].std(axis=(-2, -1))
    flat = dark & (structure <= 4).all(axis=0)
    textured = dark & shared & ((structure >= 6) & (structure <= 24)).all(axis=0)
    stats.update(shadowFlatTiles=int(flat.sum()), shadowTextureTiles=int(textured.sum()))

    if stats['shadowFlatTiles'] >= 4:
        # Non-overlapping spatial bands, with no differences across tiles.
        # Pool RGB before converting to Y or R-G/B-G to avoid measuring
        # quantization of individual sums.
        def band(image):
            return image - reduce2(image).repeat(2, axis=-3).repeat(2, axis=-2)

        rgb = np.stack([image[flat] for image in images])
        fine = band(rgb)
        coarse = band(reduce2(reduce2(rgb)))
        fine_energy = mean((fine @ Y)**2)
        coarse_y = coarse @ Y
        coarse_energy = mean(coarse_y**2)
        save('shadowFine', np.sqrt(fine_energy))
        save('shadowCoarse', np.sqrt(coarse_energy))
        save('shadowChroma', np.sqrt(mean(np.sum(chroma(coarse)**2, axis=-1))))
        if grain:
            cluster, share = grain_distribution(fine_energy, coarse_y)
            save('shadowCluster', cluster)
            save('shadowCoarseShare', share)
            if peak_noise:
                # The peak window contains 4 of the 16 residuals. Convert
                # its energy share (%) to an absolute RMS before pooling.
                peak = np.sqrt(coarse_energy * cluster * (4. / 100.))
                save('shadowPeak90', np.percentile(peak, 90, axis=1, keepdims=True))
            if distribution:
                stats.update(cluster_distribution(cluster))
    else:
        for key in SHADOW_METRICS[:3] + (GRAIN_METRICS if grain else ()):
            save(key)
        if distribution:
            stats.update(cluster_distribution(None))
        if peak_noise:
            save('shadowPeak90')

    if stats['shadowTextureTiles'] >= 4:
        # Project half-resolution gradients onto the signed ACR gradients.
        # Orthogonal detail or added noise should not get full credit.
        # Normalize local contrast, keeping a floor in very dark regions.
        y = reduce2(np.stack([image[textured] for image in images])) @ Y
        dx, dy = central(y / np.maximum(mean(y), 16.)[..., None, None])
        power = mean(dx[0]**2 + dy[0]**2)
        save('shadowTexture', 100. * (mean(dx*dx[0] + dy*dy[0]) / power))
    else:
        save('shadowTexture')
    return stats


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
    # A green deficit on the dark side of a reflection can fall below
    # both highlight cutoffs. Keep this diagnostic separate from pink.
    stats['purple'] = int(np.count_nonzero((red - green > 50) & (blue - green > 50)))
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


def lab(im, *, floating=False):
    px = (reports['float_box_rgb'](im) if floating else
          np.asarray(im.resize((96, 96), Image.Resampling.BOX), dtype=np.float32)/255)
    return lab_rgb(px)


def lab_rgb(px):
    # Historical a*, b* diagnostics use the sRGB D65 white.
    rgb = np.where(px < .04045, px/12.92, ((px+.055)/1.055)**2.4)
    xyz = rgb @ np.array([[.4124564, .3575761, .1804375], [.2126729, .7151522, .0721750],
                          [.0193339, .1191920, .9503041]]).T
    xyz /= [.95047, 1., 1.08883]
    x, y, z = np.where(xyz > (6/29)**3, np.cbrt(xyz), xyz*(29/6)**2/3+4/29).transpose(2, 0, 1)
    return px @ Y, np.stack([500*(x-y), 200*(y-z)], -1)


def color_samples(reference):
    """Use the same low-gradient midtone cells for each render and both metrics."""
    luma, ab = lab_rgb(reference)
    mask = (luma > .15) & (luma < .85) & (np.hypot(*np.gradient(luma)) < .04)
    return mask, ab[mask], color['lab_d50'](reference[mask])


def color_differences(samples, editor, *, ab_decimals=3):
    """Keep historical D65 chroma and add D50 ΔE00 including lightness."""
    mask, ab, lab = samples
    if len(lab) < 96:
        return None, None, None
    _, measured = lab_rgb(editor)
    gap = np.linalg.norm(ab - measured[mask], axis=1)
    delta = color['ciede2000'](lab, color['lab_d50'](editor[mask]))
    return (round(float(np.median(gap)), ab_decimals), round(float(np.median(delta)), 6),
            round(float(np.percentile(delta, 90)), 6))


def pool_rgb16(data, size=96):
    """Average whole pixels in contiguous cells without quantizing or dropping borders."""
    h, w, _ = data.shape
    if min(w, h) < size:
        raise ValueError('TIFF smaller than measurement grid')
    y = np.rint(np.linspace(0, h, size + 1)).astype(int)
    x = np.rint(np.linspace(0, w, size + 1)).astype(int)
    sums = np.stack([data[i:j].sum(axis=0, dtype=np.uint64) for i, j in zip(y, y[1:])])
    sums = np.add.reduceat(sums, x[:-1], axis=1)
    return sums / (65535.0 * np.outer(np.diff(y), np.diff(x))[:, :, None])


def tiff_color(paths):
    """Separate full-depth audit for runs with all three TIFFs still available."""
    if len(paths) != 3:
        raise ValueError('Expected reference, baseline and trial TIFFs')

    def measure(path):
        if raw['digest'](path) != json.loads(path.with_suffix('.json').read_text())['output']:
            raise ValueError('Changed output: ' + str(path))
        data, _ = reports['read_rgb16'](path)
        return pool_rgb16(data)

    samples = color_samples(measure(paths[0]))
    result = {'cells': int(samples[0].sum())}
    for suffix, path in zip(('Base', 'Trial'), paths[1:]):
        ab, de, p90 = color_differences(samples, measure(path), ab_decimals=6)
        result['ab16'+suffix] = ab
        result['dE00'+suffix] = de
        result['dE00P90'+suffix] = p90
    return result


def compare(ref, editor):
    metrics = reports['compare'](ref, editor)
    a, ab = lab(ref)
    b, other = lab(editor)
    mid = (a > .15) & (a < .85) & (np.hypot(*np.gradient(a)) < .04)
    shadow = (a > .02) & (a < .15)
    def measure(values):
        return round(float(np.median(values)), 3) if values.size >= 96 else None
    metrics['ab'] = measure(np.linalg.norm(ab[mid]-other[mid], axis=1))
    # Preserve the historical 8-bit score and show how sensitive it is to
    # rounding at the 96px resize. Both measurements use the same JPEGs.
    samples = color_samples(reports['float_box_rgb'](ref))
    metrics['dE00Cells'] = int(samples[0].sum())
    metrics['abFloat'], metrics['dE00'], metrics['dE00P90'] = color_differences(
        samples, reports['float_box_rgb'](editor))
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


def write_report(root, rows, settings, process):
    consistency = ('Version', 'LookName', 'ProcessVersion', 'WhiteBalance', 'Exposure2012', 'Sharpness',
                   'LuminanceSmoothing', 'ColorNoiseReduction', 'Highlights2012', 'Shadows2012')
    if len({tuple(s[k] for k in consistency) for s in settings}) != 1:
        raise ValueError('Mixed Camera Raw settings')
    save_csv(root / 'detail.csv', [r['detail'] for r in rows])
    if process[1] >= 17:
        details = [dict(r['detail'], camera=r['base']['camera']) for r in rows]
        save_csv(root / 'shadow-summary.csv', shadow_summary(details))
    save_csv(root / 'acr' / 'settings.csv', settings)
    for name, group in [('metrics', 'base'), (f'v{process[1]}', 'test')]:
        save_csv(root / (name+'.csv'), [r[group] for r in rows])
    data = dict(rows=rows, settings=[dict(processVersion=v) for v in process],
                reference='Camera Raw ' + str(settings[0]['Version']) + ' · ' + settings[0]['LookName'])
    (root / 'acr-comparison.json').write_text(json.dumps(data, ensure_ascii=False, indent=2))
    template = (HERE / 'four-camera-viewer.html').read_text()
    (root / 'report.html').write_text(template.replace('/*REPORT_DATA*/ null', json.dumps(data).replace('<', r'\u003c')))


def shadow_summary(details, metrics=None):
    """Give each image one vote and retain the raw levels alongside ACR gaps."""
    if metrics is None:
        metrics = SHADOW_METRICS
        if any('shadowClusterAcr' in d for d in details):
            metrics += GRAIN_METRICS
        if any('shadowClusterW1Acr' in d for d in details):
            metrics += DISTRIBUTION_METRICS
    groups = {
        'all': details,
        'highISO': [d for d in details if d['iso'] >= 2500],
        'mediumISO': [d for d in details if 1600 < d['iso'] < 2500],
        'lowISO': [d for d in details if d['iso'] <= 1600],
    }
    # The network blend strength varies with ISO. Also report
    # their combined coverage per camera so a large group cannot mask a
    # regression on a less common camera.
    above = groups['above1600'] = [d for d in details if d['iso'] > 1600]
    for camera in sorted({d['camera'] for d in details}):
        groups['above1600/' + camera] = [d for d in above if d['camera'] == camera]
    result = []
    for scope, group in groups.items():
        for metric in metrics:
            valid = [d for d in group if d[metric+'GapBase'] is not None and d[metric+'GapTrial'] is not None]
            scores = {suffix: median(d[metric+suffix] for d in valid) if valid else None
                      for suffix in ('Acr', 'Base', 'Trial', 'GapBase', 'GapTrial')}
            changes = [d[metric+'GapTrial']-d[metric+'GapBase'] for d in valid]
            result.append(dict(scope=scope, metric=metric, total=len(group), valid=len(valid), **scores,
                               closer=sum(d < 0 for d in changes), same=changes.count(0),
                               further=sum(d > 0 for d in changes)))
    return result


def combine(root, original, extra, *, rescore_previews=False):
    """Merge verified comparisons without re-ranking the original color split."""
    if root.exists() and any(root.iterdir()):
        raise ValueError('Use a new output directory for the combined comparison')
    rows, settings, seen, sources = [], [], set(), set()
    for folder, manifest in ((original, raw['MANIFEST']), (extra, raw['EXTRA_MANIFEST'])):
        data = json.loads((folder / 'acr-comparison.json').read_text())
        if not rows:
            versions = data['settings']
        elif versions != data['settings']:
            raise ValueError('Different process versions')
        samples = {s['id']: s for s in json.loads(manifest.read_text())['samples']}
        for row in data['rows']:
            key = row['base']['id']
            sample = samples.pop(key)
            meta = json.loads((folder / 'acr' / 'tiff' / (key + '.json')).read_text())
            if (key in seen or meta['source'] in sources or meta['source'] != sample['sha256']
                    or meta['id'] != key or row['test']['id'] != key or row['detail']['id'] != key
                    or (row['detail']['split'] == 'external') != (folder == extra)):
                raise ValueError('Invalid comparison or duplicated source: ' + key)
            if rescore_previews:
                receipt = json.loads((folder / 'trial' / 'tiff' / (key + '.json')).read_text())
                if receipt['source'] != meta['source']:
                    raise ValueError('Mismatched trial receipt: ' + key)
                with Image.open(folder / 'acr' / 'pairs' / (key + '-acr.jpg')) as ref:
                    for group, base in [('base', folder), ('test', folder / 'trial')]:
                        with Image.open(base / 'pairs' / (key + '-editor.jpg')) as im:
                            scores = compare(ref, im)
                        # Guard against mixing archived preview pairs with different runs.
                        old = row[group]
                        for metric in ('abFloat', 'ab', 'midEV'):
                            if metric in old and old[metric] != scores[metric]:
                                raise ValueError(f'Changed preview score for {key}, {group}, {metric}')
                        old.update(scores)
            seen.add(key)
            sources.add(meta['source'])
            settings.append(meta)
            rows.append(row)
        if samples:
            raise ValueError(f'Missing samples in {folder}: {list(samples)}')
    for row in rows:
        folder = extra if row['detail']['split'] == 'external' else original
        for base, kind in [('acr/pairs', 'acr'), ('pairs', 'editor'), ('trial/pairs', 'editor')]:
            (root / base).mkdir(parents=True, exist_ok=True)
            for ext in ['.jpg', '-detail.png']:
                path = Path(base) / (row['base']['id'] + '-' + kind + ext)
                shutil.copyfile(folder / path, root / path)
    write_report(root, rows, settings, [v['processVersion'] for v in versions])
    print('Combined', len(rows), 'samples')


def process_versions(versions):
    process = []
    for folder in versions:
        run = json.loads((folder / 'run.json').read_text())
        opts = run['settings']
        process.append(opts.get('processVersion', ARCHIVED_DEFAULTS.get(run['binarySha256'], 26)))
        if (run['depth'] != 16 or run['space'] != 'srgb'
                or opts.get('toneMapper', 'basic') != 'basic' or opts.get('cameraProfile', 'standard') != 'standard'
                or set(opts) - {'processVersion', 'toneMapper', 'cameraProfile'}):
            raise ValueError('Expected a default sRGB Basic run: ' + str(folder))
    # V21 shares the V19 RAW decoder. V20 -> V22 isolates RGB refinement.
    if (len(process) != 2 or not all(type(v) is int for v in process)
            or (process != [20, 22]
                and (process[0] not in range(5, 27) or process[1] != process[0]+1))):
        raise ValueError(f'Expected sequential versions from V5 to V27 or V20 vs V22, got {process}')
    return process


def report(root, baseline, samples, directory=None, extra=False, audit_color=False):
    versions = (baseline, root / 'trial')
    if baseline.resolve() in {root.resolve(), versions[1].resolve()}:
        raise ValueError('Pass a separate baseline directory')
    process = process_versions(versions)
    wb = z6_white_balance(samples, directory) if process[1] >= 10 else {}
    groups = runpy.run_path(str(HERE / 'four-camera-map.py'))['groups']
    held_out = set() if extra else {s['id'] for _, _, subset in groups(samples) for s in subset}
    metrics = [{m['id']: m for m in json.loads((p / 'metrics.json').read_text())} for p in versions]
    (root / 'pairs').mkdir(exist_ok=True)
    rows, settings, details, audits = [], [], [], []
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
        if audit_color:
            paths = [root / 'acr' / 'tiff' / (key + '.tif')] + [v / 'tiff' / (key + '.tiff') for v in versions]
            audit = tiff_color(paths)
            audits.append(dict(id=key, iso=s['iso'], z6BlueRed=wb.get(key), **audit))
            for group, suffix in zip(metrics, ('Base', 'Trial')):
                group[key]['dE00Tiff'] = audit['dE00'+suffix]
                group[key]['dE00TiffCells'] = audit['cells']
        for ext in ['.jpg', '-detail.png']:
            shutil.copyfile(baseline / 'pairs' / (key + '-editor' + ext), root / 'pairs' / (key + '-editor' + ext))
        stems = [root / 'acr' / 'pairs' / (key + '-acr')] + [p / 'pairs' / (key + '-editor') for p in versions]
        stats = dict(id=key, iso=s['iso'])
        if wb:
            stats['z6BlueRed'] = wb.get(key)
        if process[1] >= 7:
            stats['split'] = 'external' if extra else ('holdout' if key in held_out else 'fit')
        crops = [read_crop(stem) for stem in stems]
        guide = crops[1] @ Y.astype(np.float64)
        for name, crop in zip(('Acr', 'Base', 'Trial'), crops):
            stats.update({k+name: v for k, v in detail(crop, guide).items()})
        if process[1] >= 16:
            stats.update(transitions(*crops, shadows=process[1] >= 17, grain=process[1] >= 18,
                                     distribution=process[1] >= 19, weak_edges=process[1] >= 24,
                                     peak_noise=process[1] >= 24))
        with Image.open(stems[0].with_suffix('.jpg')) as ref:
            for stem, group in zip(stems[1:], metrics):
                with Image.open(stem.with_suffix('.jpg')) as im:
                    group[key].update(compare(ref, im))
        details.append(stats)
        rows.append(dict(base=metrics[0][key], test=metrics[1][key], detail=stats))
    write_report(root, rows, settings, process)
    if audit_color:
        save_csv(root / 'color16bit.csv', audits)
    if process[1] >= 16:
        for key in TRANSITION_METRICS:
            gaps = [(r[key+'GapBase'], r[key+'GapTrial']) for r in details if r[key+'GapBase'] is not None]
            print(key, 'median tile gap', [median(g) for g in zip(*gaps)],
                  'closer', sum(new < old for old, new in gaps), '/', len(gaps))
    for k in ['midEV', 'ab', 'abFloat', 'dE00', 'dE00P90', 'shadow', 'shadowAbs', 'shadowContrastRatio']:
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
        for split in ('fit', 'holdout', 'external'):
            valid = [r for r in rows if r['detail']['split'] == split and r['base']['ab'] is not None]
            if valid:
                print(split, len(valid), [median(r[v]['ab'] for r in valid) for v in ('base', 'test')])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--root', type=Path, default=Path(os.getenv('RAW_EDITOR_FOUR_CAMERA_DIR', raw['DEFAULT_DIR'])))
    parser.add_argument('--extra', action='store_true', help='Use the independent 40-image set')
    parser.add_argument('--audit-color', action='store_true', help='Check hashes and compare full-depth TIFF color')
    parser.add_argument('--rescore-previews', action='store_true',
                        help='Recompute color scores including ΔE00 from archived JPEGs during --combine')
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument('--prepare', action='store_true')
    action.add_argument('--inspect', action='store_true')
    action.add_argument('--baseline', type=Path)
    action.add_argument('--combine', nargs=2, type=Path, metavar=('ORIGINAL', 'EXTRA'))
    args = parser.parse_args()
    if args.audit_color and not args.baseline:
        parser.error('--audit-color requires --baseline')
    if args.rescore_previews and not args.combine:
        parser.error('--rescore-previews requires --combine')
    folder = args.out.resolve() / 'acr'
    if args.combine:
        combine(args.out, *args.combine, rescore_previews=args.rescore_previews)
        raise SystemExit
    manifest = raw['EXTRA_MANIFEST'] if args.extra else raw['MANIFEST']
    samples = json.loads(manifest.read_text())['samples']
    if args.prepare:
        prepare(folder, raw['verify'](args.root.resolve(), args.extra), args.root)
    elif args.inspect:
        reference(folder, samples)
    else:
        report(args.out, args.baseline, samples, args.root, args.extra, args.audit_color)
