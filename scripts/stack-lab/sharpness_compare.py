#!/usr/bin/env python3
"""Read-only (2B.33): compare local sharpness of two stitched TIFFs on a grid of 1:1 crops.

Uses sips to cut 256x256 crops to BMP and pure Python for a Laplacian energy
(no PIL/numpy available). Positions in the second image are scaled by the
canvas size ratio, which is enough for a 256 px sharpness patch.
"""
import json, struct, subprocess, sys, tempfile
from pathlib import Path

def size(tiff):
    out = subprocess.run(['sips', '-g', 'pixelWidth', '-g', 'pixelHeight', tiff], capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout
    w = int(out.split('pixelWidth:')[1].split()[0]); h = int(out.split('pixelHeight:')[1].split()[0])
    return w, h

def crop_gray(tiff, y, x, n, tmp):
    j = Path(tmp) / 'c.jpg'; b = Path(tmp) / 'c.bmp'
    subprocess.run(['sips', '-c', str(n), str(n), '--cropOffset', str(y), str(x), '-s', 'format', 'jpeg', '-s', 'formatOptions', '100', tiff, '--out', str(j)], capture_output=True, stdin=subprocess.DEVNULL, check=True)
    subprocess.run(['sips', '-s', 'format', 'bmp', str(j), '--out', str(b)], capture_output=True, stdin=subprocess.DEVNULL, check=True)
    data = b.read_bytes()
    off = struct.unpack_from('<I', data, 10)[0]
    w, h = struct.unpack_from('<ii', data, 18); bpp = struct.unpack_from('<H', data, 28)[0] // 8
    row = (w * bpp + 3) & ~3
    flip = h > 0; h = abs(h)
    g = []
    for r in range(h):
        rr = (h - 1 - r) if flip else r
        base = off + rr * row
        g.append([(data[base + c * bpp] + data[base + c * bpp + 1] + data[base + c * bpp + 2]) / 3 for c in range(w)])
    return g

def energy(g):
    h = len(g); w = len(g[0]); s = 0.0; m = 0.0; n = 0
    for y in range(1, h - 1):
        a, b, c = g[y - 1], g[y], g[y + 1]
        for x in range(1, w - 1):
            v = 4 * b[x] - a[x] - c[x] - b[x - 1] - b[x + 1]
            s += v * v; m += b[x]; n += 1
    return (s / n) ** 0.5, m / n

def main():
    old, new, out = sys.argv[1], sys.argv[2], sys.argv[3]
    step = int(sys.argv[4]) if len(sys.argv) > 4 else 1200
    n = 256
    (ow, oh), (nw, nh) = size(old), size(new)
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        for y in range(step // 2, oh - n, step):
            for x in range(step // 2, ow - n, step):
                ny, nx = round(y * nh / oh), round(x * nw / ow)
                if ny + n > nh or nx + n > nw:
                    continue
                eo, mo = energy(crop_gray(old, y, x, n, tmp))
                en, mn = energy(crop_gray(new, ny, nx, n, tmp))
                rows.append({'y': y, 'x': x, 'old': round(eo, 2), 'new': round(en, 2), 'mean_old': round(mo, 1), 'mean_new': round(mn, 1),
                             'ratio': round(en / eo, 3) if eo > 0 else None})
    json.dump({'old': old, 'new': new, 'crop': n, 'step': step, 'rows': rows}, open(out, 'w'), indent=1)

if __name__ == '__main__':
    main()
