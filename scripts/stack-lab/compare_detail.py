#!/usr/bin/env python3
"""Read-only (2B.38, plan A0): lossless multi-scale detail comparison of two stitched TIFFs.

Reads windows straight from uncompressed 8/16-bit RGB(A) strip TIFFs, with no
JPEG intermediate, and measures the luma Laplacian RMS at 1, 2 and 4 px
(2x2 box downsampling between levels). The 1px level mostly measures pixel
noise; 2px and 4px measure structure. Only fully opaque pixels count, and a
Laplacian site needs all five of its samples valid.

    compare_detail.py --old A.tiff --new B.tiff --windows windows.json --out result.jsonl [--png-dir DIR]

windows.json:
    {"schema": 1,
     "offset_new_minus_old": [dx, dy],      # new pixel = old pixel + offset
     "offset_source": "trace origins ...",  # how the offset was obtained
     "windows": [{"roi": "03", "x": 8343, "y": 7287, "w": 1400, "h": 1000, "region": "painting"}]}

Window coordinates are old-image output pixels. A window that leaves either
image, or keeps under half of its pixels valid in either, is written as
`not_comparable` with the reason. Missing values are null, never zero.
Luma is Rec.709 weights on the encoded values of both files; the record
states this, and the comparison is only meaningful when both files carry the
same ICC profile (checked and recorded).
"""
import argparse, array, hashlib, json, struct, subprocess, sys
from pathlib import Path

TYPES = {1: 'B', 3: 'H', 4: 'I', 5: 'II', 16: 'Q'}


class Tiff:
    def __init__(self, path):
        self.path = str(path)
        self.fh = open(path, 'rb')
        head = self.fh.read(8)
        self.bo = '<' if head[:2] == b'II' else '>'
        if struct.unpack(self.bo + 'H', head[2:4])[0] != 42:
            raise SystemExit(f'{path}: only classic TIFF is supported')
        self.fh.seek(struct.unpack(self.bo + 'I', head[4:8])[0])
        count = struct.unpack(self.bo + 'H', self.fh.read(2))[0]
        tags = {}
        for _ in range(count):
            tag, typ, n, value = struct.unpack(self.bo + 'HHII', self.fh.read(12))
            tags[tag] = (typ, n, value)
        self.tags = tags
        self.width = self.scalar(256)
        self.height = self.scalar(257)
        self.spp = self.scalar(277)
        bits = self.values(258)
        if self.scalar(259) != 1 or self.scalar(284, 1) != 1 or len(set(bits)) != 1 or bits[0] not in (8, 16):
            raise SystemExit(f'{path}: needs uncompressed chunky 8/16-bit samples')
        self.bits = bits[0]
        self.rows_per_strip = self.scalar(278, self.height)
        self.strips = self.values(273)
        self.row_bytes = self.width * self.spp * self.bits // 8
        self.alpha = self.spp == 4
        self.icc_sha256 = None
        if 34675 in tags:
            typ, n, value = tags[34675]
            self.fh.seek(value)
            self.icc_sha256 = hashlib.sha256(self.fh.read(n)).hexdigest()

    def values(self, tag):
        typ, n, value = self.tags[tag]
        size = struct.calcsize(TYPES[typ]) * n
        if size <= 4:
            raw = struct.pack(self.bo + 'I', value)[:size]
        else:
            self.fh.seek(value)
            raw = self.fh.read(size)
        return list(struct.unpack(self.bo + TYPES[typ] * n, raw))

    def scalar(self, tag, default=None):
        return self.values(tag)[0] if tag in self.tags else default

    def window(self, x, y, w, h):
        """Luma rows (0..1, None where not fully opaque)."""
        full = (1 << self.bits) - 1
        rows = []
        for r in range(y, y + h):
            strip = r // self.rows_per_strip
            self.fh.seek(self.strips[strip] + (r - strip * self.rows_per_strip) * self.row_bytes
                         + x * self.spp * self.bits // 8)
            data = array.array('H' if self.bits == 16 else 'B')
            data.frombytes(self.fh.read(w * self.spp * self.bits // 8))
            if self.bits == 16 and (self.bo == '>') != (sys.byteorder == 'big'):
                data.byteswap()
            s = self.spp
            row = []
            for i in range(0, len(data), s):
                if self.alpha and data[i + 3] != full:
                    row.append(None)
                else:
                    row.append((0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]) / full)
            rows.append(row)
        return rows


def down(g):
    out = []
    for y in range(len(g) // 2):
        a, b = g[2 * y], g[2 * y + 1]
        row = []
        for x in range(len(a) // 2):
            q = (a[2 * x], a[2 * x + 1], b[2 * x], b[2 * x + 1])
            row.append(None if None in q else sum(q) / 4)
        out.append(row)
    return out


def lap(g):
    s = 0.0
    n = 0
    for y in range(1, len(g) - 1):
        a, b, c = g[y - 1], g[y], g[y + 1]
        for x in range(1, len(b) - 1):
            v = (b[x], a[x], c[x], b[x - 1], b[x + 1])
            if None in v:
                continue
            d = 4 * v[0] - v[1] - v[2] - v[3] - v[4]
            s += d * d
            n += 1
    return ((s / n) ** 0.5 if n else None), n


def measure(g):
    valid = sum(v is not None for row in g for v in row)
    total = sum(len(row) for row in g)
    levels, sites = [], []
    for _ in range(3):
        value, n = lap(g)
        levels.append(value)
        sites.append(n)
        g = down(g)
    return {'valid_fraction': round(valid / total, 4) if total else 0.0,
            'laplacian_rms_1_2_4px': [None if v is None else round(v * 255, 4) for v in levels],
            'sites_1_2_4px': sites}


def png(tiff, x, y, w, h, out):
    subprocess.run(['sips', '-c', str(h), str(w), '--cropOffset', str(y), str(x), '-s', 'format', 'png',
                    tiff, '--out', str(out)], capture_output=True, stdin=subprocess.DEVNULL, check=True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--old', required=True)
    p.add_argument('--new', required=True)
    p.add_argument('--windows', required=True)
    p.add_argument('--out', required=True)
    p.add_argument('--png-dir')
    a = p.parse_args()
    spec = json.load(open(a.windows))
    dx, dy = spec.get('offset_new_minus_old', [0, 0])
    old, new = Tiff(a.old), Tiff(a.new)
    same_icc = old.icc_sha256 is not None and old.icc_sha256 == new.icc_sha256
    if a.png_dir:
        Path(a.png_dir).mkdir(parents=True, exist_ok=True)
    with open(a.out, 'w') as out:
        for w in spec['windows']:
            x, y, ww, hh = w['x'], w['y'], w['w'], w['h']
            rec = {'schema': 1, 'roi': w['roi'], 'region': w.get('region'),
                   'old': {'path': a.old, 'xy': [x, y]}, 'new': {'path': a.new, 'xy': [x + dx, y + dy]},
                   'size': [ww, hh], 'offset_new_minus_old': [dx, dy],
                   'offset_source': spec.get('offset_source'), 'luma': 'rec709_on_encoded_values',
                   'same_icc': same_icc, 'status': 'measured', 'reason': None}
            boxes = [(old, x, y), (new, x + dx, y + dy)]
            if not same_icc:
                rec.update(status='not_comparable', reason='icc_profiles_differ_or_missing')
            elif any(bx < 0 or by < 0 or bx + ww > t.width or by + hh > t.height for t, bx, by in boxes):
                rec.update(status='not_comparable', reason='window_outside_image')
            else:
                mo, mn = measure(old.window(x, y, ww, hh)), measure(new.window(x + dx, y + dy, ww, hh))
                rec['old'].update(mo)
                rec['new'].update(mn)
                if min(mo['valid_fraction'], mn['valid_fraction']) < 0.5:
                    rec.update(status='not_comparable', reason='under_half_valid')
                else:
                    rec['ratio_new_over_old_1_2_4px'] = [
                        round(b / o, 4) if o and b is not None else None
                        for o, b in zip(mo['laplacian_rms_1_2_4px'], mn['laplacian_rms_1_2_4px'])]
                if a.png_dir:
                    png(a.old, x, y, ww, hh, Path(a.png_dir) / f"{w['roi']}-old.png")
                    png(a.new, x + dx, y + dy, ww, hh, Path(a.png_dir) / f"{w['roi']}-new.png")
            out.write(json.dumps(rec, ensure_ascii=False) + '\n')
            out.flush()
            r = rec.get('ratio_new_over_old_1_2_4px')
            print(w['roi'], rec['status'], rec['reason'] or '', r or '', flush=True)


if __name__ == '__main__':
    main()
