"""Measure a photographed 6x4 ColorChecker Classic in an upright sRGB render.

The four points are the centers of A1, F1, F4 and A4 in image fractions.
No exposure, white balance or least-squares alignment is fitted to the patches.
"""
import argparse
import csv
import io
from pathlib import Path
import re

import numpy as np
from PIL import Image, ImageCms

KEYS = [f'{col}{row}' for row in '1234' for col in 'ABCDEF']


def reference(path):
    # X-Rite publishes the values in column order, with either decimal separator.
    patches = {}
    for line in path.read_text(encoding='utf-8-sig').splitlines():
        fields = line.replace(',', '.').split()
        if fields and re.fullmatch('[A-F][1-4]', fields[0]):
            if fields[0] in patches or len(fields) != 4:
                raise ValueError('Invalid or duplicate row: ' + line)
            patches[fields[0]] = list(map(float, fields[1:]))
    if set(patches) != set(KEYS) or not np.isfinite(list(patches.values())).all():
        raise ValueError('Expected 24 distinct Lab reference values A1 to F4')
    return np.array([patches[k] for k in KEYS])


def lab_d50(rgb):
    linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055)**2.4)
    # Bradford-adapted sRGB -> D50 XYZ, relative to the D50 white point.
    xyz = linear @ np.array([[.4360747, .3850649, .1430804],
                            [.2225045, .7168786, .0606169],
                            [.0139322, .0971045, .7141733]]).T
    xyz /= [.96422, 1., .82521]
    d = 6/29
    x, y, z = np.where(xyz > d**3, np.cbrt(xyz), xyz/(3*d*d)+4/29).T
    return np.stack([116*y-16, 500*(x-y), 200*(y-z)], axis=-1)


def centers(corners, width, height):
    # Project the centers rather than interpolating in image space.
    equations = []
    dest = np.asarray(corners).reshape(4, 2) * (width, height)
    for (u, v), (x, y) in zip([(0, 0), (5, 0), (5, 3), (0, 3)], dest):
        equations.extend([[u, v, 1, 0, 0, 0, -x*u, -x*v],
                          [0, 0, 0, u, v, 1, -y*u, -y*v]])
    h = np.append(np.linalg.solve(equations, dest.ravel()), 1).reshape(3, 3)
    points = np.array([[i, j, 1] for j in range(4) for i in range(6)]) @ h.T
    if not np.all(points[:, 2] > 0):
        raise ValueError('Invalid corner ordering')
    xy = (points[:, :2]/points[:, 2:]).reshape(4, 6, 2)
    pitch = min(np.linalg.norm(np.diff(xy, axis=a), axis=-1).min() for a in (0, 1))
    radius = int(0.16 * pitch)
    xy = np.rint(xy.reshape(-1, 2)).astype(int)
    if radius < 2 or np.any(xy < radius) or np.any(xy+radius >= (width, height)):
        raise ValueError('Chart too small or outside the image')
    return xy, radius


def sample(path, corners):
    with Image.open(path) as im:
        if im.mode != 'RGB' or im.getexif().get(274, 1) != 1:
            raise ValueError('Expected upright RGB image')
        profile = im.info.get('icc_profile')
        if not profile or 'srgb' not in ImageCms.getProfileDescription(
                ImageCms.getOpenProfile(io.BytesIO(profile))).lower():
            raise ValueError('Expected embedded sRGB profile')
        xy, radius = centers(corners, *im.size)
        # Compare TIFF and JPEG at the same 8-bit display precision.
        samples = np.array([np.asarray(im.crop((x-radius, y-radius, x+radius, y+radius)))
                            for x, y in xy]) / 255
    rgb = np.median(samples, axis=(1, 2))
    return xy, radius, samples, rgb


def measure(path, corners, target):
    return metrics(*sample(path, corners), target)


def metrics(xy, radius, samples, rgb, target):
    observed = lab_d50(rgb)
    if not np.all(np.diff(observed[-6:, 0]) < 0):
        raise ValueError('Neutral row out of order. Check corner centers and orientation.')
    error = observed-target
    rows = []
    for i, key in enumerate(KEYS):
        pixels = samples[i]
        rows.append(dict(patch=key, x=int(xy[i, 0]), y=int(xy[i, 1]), radius=radius,
                         L=observed[i, 0], a=observed[i, 1], b=observed[i, 2],
                         dL=error[i, 0], da=error[i, 1], db=error[i, 2],
                         dE76=np.linalg.norm(error[i]), ab=np.linalg.norm(error[i, 1:]),
                         clippedFraction=np.mean(np.any((pixels == 0) | (pixels == 1), axis=2)),
                         spreadP90=np.percentile(np.max(abs(pixels-rgb[i]), axis=2), 90)*255))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=Path)
    parser.add_argument('render', type=Path)
    parser.add_argument('--corners', type=float, nargs=8, required=True)
    parser.add_argument('--csv', type=Path, required=True)
    args = parser.parse_args()
    rows = measure(args.render, args.corners, reference(args.reference))
    with args.csv.open('w', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)
    print(args.render.name, args.reference.name, 'median dE76 / ab, clipped patches, max P90',
          *(round(float(np.median([r[k] for r in rows])), 3) for k in ('dE76', 'ab')),
          sum(r['clippedFraction'] > .01 for r in rows), round(max(r['spreadP90'] for r in rows), 2))


if __name__ == '__main__':
    main()
