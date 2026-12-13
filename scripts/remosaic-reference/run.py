"""Score RCD and AMaZE on the same 104 linear RGGB remosaics as the Rust V16 test."""
import argparse
import csv
import ctypes
from hashlib import sha256
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import numpy as np
from PIL import Image, ImageCms

HERE = Path(__file__).resolve().parent
# CarVac/librtprocess 9a858270acb2096e2e403d932760ee688fcac425
SOURCE_HASH = 'ff0974559694b191d5fba4abc9450a205b2a6920fcd5f79dadb97f1990960403'
METHODS = ('rcd', 'amaze')
ROI = np.s_[24:-24, 24:-24]
codes = np.arange(256, dtype=np.float64) / 255
LUT = np.where(codes <= .04045, codes / 12.92, ((codes + .055) / 1.055)**2.4).astype('<f4')


def build(source, tmp):
    """Compile just the three translation units and headers from a verified copy."""
    units = [source / 'demosaic' / name for name in ('amaze.cc', 'border.cc', 'rcd.cc')]
    digest = sha256()
    for path in units + sorted((source / 'include').glob('*.h')):
        name = path.relative_to(source)
        data = path.read_bytes()
        digest.update(name.as_posix().encode() + b'\0' + sha256(data).digest())
        (tmp / name.parent).mkdir(exist_ok=True)
        (tmp / name).write_bytes(data)
    if digest.hexdigest() != SOURCE_HASH:
        raise ValueError('Unexpected librtprocess source or headers. See README.md for the pinned revision.')
    mac = sys.platform == 'darwin'
    output = tmp / ('reference.dylib' if mac else 'reference.so')
    subprocess.run(['clang++', '-std=c++17', '-O3', '-ffp-contract=off', '-fPIC',
                    '-dynamiclib' if mac else '-shared', '-Iinclude', HERE / 'adapter.cc',
                    *(path.relative_to(source) for path in units), '-o', output], cwd=tmp, check=True)
    fn = ctypes.CDLL(str(output)).demosaic
    array = np.ctypeslib.ndpointer(dtype=np.float32, shape=(640, 640, 3), flags='C_CONTIGUOUS')
    fn.argtypes = [ctypes.c_int, array, array]
    fn.restype = ctypes.c_int
    return fn


def render(fn, mode, truth):
    result = np.empty_like(truth)
    status = fn(METHODS.index(mode), truth, result)
    if status or not np.isfinite(result).all():
        raise ValueError(f'{mode} failed or returned non-finite pixels (status {status})')
    return result


def fingerprint(out, mode, key, data, keep):
    blob = data.astype('<f4', copy=False).tobytes()
    if keep:
        (out / mode).mkdir(exist_ok=True)
        with (out / mode / (key + '.f32')).open('xb') as stream:
            stream.write(blob)
    return sha256(blob).hexdigest()


def score(fn, path, key, out, keep):
    png = path.read_bytes()
    with Image.open(io.BytesIO(png)) as image:
        icc = ImageCms.ImageCmsProfile(io.BytesIO(image.info['icc_profile']))
        profile = ImageCms.getProfileDescription(icc).strip()
        if image.size != (640, 640) or image.mode != 'RGB' or 'srgb' not in profile.lower():
            raise ValueError(f'Expected a 640x640 sRGB crop: {path}')
        truth = LUT[np.asarray(image)].astype(np.float32, copy=False)
    source = fingerprint(out, 'input', key, truth, keep)
    for mode in METHODS:
        start = time.perf_counter()
        result = render(fn, mode, truth)
        elapsed = time.perf_counter() - start
        err = result[ROI] - truth[ROI].astype(np.float64)
        measured = max(np.abs(err[y::2, x::2, y+x]).max() for y in range(2) for x in range(2))
        if measured > 1e-6:
            raise ValueError(f'{mode} changed measured sites for {key} by {measured}')
        mse = np.mean(err**2)
        chroma = err[:, :, (0, 2)] - err[:, :, 1:2]
        yield dict(id=key, mode=mode, profile=profile, seconds=round(elapsed, 5),
                   maxCfaError=measured, minimum=result.min(), maximum=result.max(),
                   rmse=np.sqrt(mse), chromaRmse=np.sqrt(np.mean(chroma**2)),
                   psnr=-10*np.log10(mse) if mse else np.inf,
                   png=sha256(png).hexdigest(), input=source,
                   output=fingerprint(out, mode, key, result, keep))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--library', required=True, type=Path, help='Local librtprocess source root')
    parser.add_argument('--pairs', required=True, type=Path, help='Directory containing *-acr-detail.png')
    parser.add_argument('--out', required=True, type=Path, help='Empty or new results directory')
    parser.add_argument('--keep', action='store_true', help='Also save linear interleaved RGB .f32 files')
    args = parser.parse_args()
    manifests = HERE.parents[1] / 'tests/acceptance'
    keys = {sample['id'] for name in ('four-camera-raw.json', 'four-camera-extra-40.json')
            for sample in json.loads((manifests / name).read_text())['samples']}
    suffix = '-acr-detail.png'
    crops = {p.name[:-len(suffix)]: p for p in args.pairs.glob('*'+suffix)}
    if len(keys) != 104 or crops.keys() != keys:
        parser.error('Provide exactly the 104 Camera Raw center crops listed in both manifests.')
    if args.out.exists() and any(args.out.iterdir()):
        parser.error('Use an empty or new --out directory.')
    with tempfile.TemporaryDirectory() as tmp:
        fn = build(args.library.resolve() / 'src', Path(tmp))
        # A constant color checks channel order, gain and borders before the real fixtures.
        point = np.full((640, 640, 3), [.65, .3, .2], dtype=np.float32)
        for mode in METHODS:
            np.testing.assert_allclose(render(fn, mode, point), point, rtol=0, atol=1e-4)
        args.out.mkdir(parents=True, exist_ok=True)
        rows = [row for key in sorted(keys) for row in score(fn, crops[key], key, args.out, args.keep)]
    with (args.out / 'scores.csv').open('x', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)
    for mode in METHODS:
        print(mode, {k: float(np.median([r[k] for r in rows if r['mode'] == mode]))
                     for k in ('rmse', 'chromaRmse', 'psnr')})


if __name__ == '__main__':
    main()
