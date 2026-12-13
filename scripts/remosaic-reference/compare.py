"""Join the V15/V16 remosaic test log to the two external reference runs."""
import argparse
import csv
from hashlib import sha256
import json
from math import isfinite
from pathlib import Path
from statistics import median


def load_results(log, reference, pairs):
    fixtures = Path(__file__).resolve().parents[2] / 'tests/acceptance'
    samples = {}
    for filename in ('four-camera-raw.json', 'four-camera-extra-40.json'):
        for s in json.loads((fixtures / filename).read_text())['samples']:
            samples[s['id']] = dict(id=s['id'], iso=s['iso'], scene=s['scene'])
    if len(samples) != 104:
        raise ValueError('Unexpected sample set')
    seen = set()
    for line in log.read_text().splitlines():
        if 'v16_remosaic,' not in line:
            continue
        key, png, linear, r15, c15, r16, c16 = line.split('v16_remosaic,', 1)[1].split(',')
        if key in seen:
            raise ValueError('Duplicate Rust result: '+key)
        seen.add(key)
        samples[key].update(png=png, input=linear, v15RGB=float(r15), v15Chroma=float(c15),
                            v16RGB=float(r16), v16Chroma=float(c16))
    if seen != samples.keys():
        raise ValueError('Missing Rust results')
    with reference.open(encoding='utf-8-sig', newline='') as stream:
        methods = set()
        for result in csv.DictReader(stream):
            key, mode = result['id'], result['mode']
            if mode not in ('rcd', 'amaze') or (key, mode) in methods:
                raise ValueError('Duplicate or unsupported algorithm')
            methods.add((key, mode))
            path = pairs / (key + '-acr-detail.png')
            if sha256(path.read_bytes()).hexdigest() != result['png'] or not 0 <= float(result['maxCfaError']) <= 1e-6:
                raise ValueError('Reference input or measured sites changed: '+key)
            row = samples[key]
            if row['png'] != result['png'] or row['input'] != result['input']:
                raise ValueError('Different linear reference images: '+key)
            row[mode+'RGB'] = float(result['rmse'])
            row[mode+'Chroma'] = float(result['chromaRmse'])
    if len(methods) != 2 * len(samples):
        raise ValueError('Missing external reference results')
    for row in samples.values():
        for metric in ('RGB', 'Chroma'):
            values = [row[mode+metric] for mode in ('v15', 'v16', 'rcd', 'amaze')]
            if any(not isfinite(v) or v < 0 for v in values):
                raise ValueError('Invalid RMSE: '+row['id'])
            row['delta'+metric] = values[1]-values[0]
    return list(samples.values())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-log', required=True, type=Path)
    parser.add_argument('--scores', required=True, type=Path)
    parser.add_argument('--pairs', required=True, type=Path)
    parser.add_argument('--csv', required=True, type=Path)
    args = parser.parse_args()
    rows = load_results(args.rust_log, args.scores, args.pairs)
    with args.csv.open('x', encoding='utf-8-sig', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)
    for metric in ('RGB', 'Chroma'):
        for mode in ('v15', 'rcd', 'amaze', 'v16'):
            key = mode + metric
            gaps = [row['v16'+metric] - row[key] for row in rows]
            print(metric, mode, 'median', round(median(row[key] for row in rows), 8),
                  'V16 lower/equal/higher', sum(d < 0 for d in gaps), gaps.count(0), sum(d > 0 for d in gaps))


if __name__ == '__main__':
    main()
