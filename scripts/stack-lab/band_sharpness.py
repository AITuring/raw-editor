#!/usr/bin/env python3
"""Read-only (2B.37): multi-scale Laplacian RMS of matching review crops.

The 1px Laplacian mostly measures pixel noise; the 2px and 4px levels (2×2 box
downsampled) measure detail. 2B.35 showed a 1px "sharper" ridge on Lidong that
was visibly softer, so compare all three levels.

    band_sharpness.py <old-review-dir> <new-review-dir> [crop-name ...] [--json out.json]

Crops are matched by file name; without names every common *-1to1.jpg is used.
Uses sips for decoding and pure Python (no PIL/numpy available).
"""
import json, struct, subprocess, sys, tempfile
from pathlib import Path


def gray(path):
    with tempfile.TemporaryDirectory() as tmp:
        b = Path(tmp) / 'c.bmp'
        subprocess.run(['sips', '-s', 'format', 'bmp', str(path), '--out', str(b)],
                       capture_output=True, stdin=subprocess.DEVNULL, check=True)
        data = b.read_bytes()
    off = struct.unpack_from('<I', data, 10)[0]
    w, h = struct.unpack_from('<ii', data, 18)
    bpp = struct.unpack_from('<H', data, 28)[0] // 8
    row = (w * bpp + 3) & ~3
    flip = h > 0
    h = abs(h)
    g = []
    for r in range(h):
        base = off + ((h - 1 - r) if flip else r) * row
        g.append([(data[base + c * bpp] + data[base + c * bpp + 1] + data[base + c * bpp + 2]) / 3 for c in range(w)])
    return g


def down(g):
    return [[(g[2 * y][2 * x] + g[2 * y][2 * x + 1] + g[2 * y + 1][2 * x] + g[2 * y + 1][2 * x + 1]) / 4
             for x in range(len(g[0]) // 2)] for y in range(len(g) // 2)]


def lap(g):
    s = n = 0
    for y in range(1, len(g) - 1):
        a, b, c = g[y - 1], g[y], g[y + 1]
        for x in range(1, len(b) - 1):
            v = 4 * b[x] - a[x] - c[x] - b[x - 1] - b[x + 1]
            s += v * v
            n += 1
    return (s / n) ** 0.5


def levels(path):
    g = gray(path)
    g2 = down(g)
    return [lap(g), lap(g2), lap(down(g2))]


def main():
    args = sys.argv[1:]
    out = None
    if '--json' in args:
        i = args.index('--json')
        out = args[i + 1]
        del args[i:i + 2]
    old, new, names = Path(args[0]), Path(args[1]), args[2:]
    if not names:
        names = sorted(p.name for p in new.glob('*-1to1.jpg') if (old / p.name).exists())
    rows = []
    for name in names:
        a, b = levels(old / name), levels(new / name)
        ratio = [round(y / x, 3) if x else None for x, y in zip(a, b)]
        rows.append({'crop': name, 'old': [round(v, 2) for v in a], 'new': [round(v, 2) for v in b], 'ratio_1_2_4px': ratio})
        print(f"{name[:30]:30s} 1px {ratio[0]:5.2f}  2px {ratio[1]:5.2f}  4px {ratio[2]:5.2f}", flush=True)
    if out:
        json.dump({'old': str(old), 'new': str(new), 'rows': rows}, open(out, 'w'), indent=1)


if __name__ == '__main__':
    main()
