"""Compare completed full-size.py runs. Only compare equal selections and recipes."""
import argparse
import ast
from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import re


def distribution(values):
    ordered = sorted(values)
    return {name: ordered[math.ceil(len(values)*q)-1]
            for name, q in [('p50', 0.50), ('p95', 0.95), ('max', 1)]}


def parse(path):
    stats = None
    photos = {}
    events = []
    for line in path.read_text().splitlines():
        if line.startswith('STATS '):
            stats = ast.literal_eval(line[6:])
        elif line.startswith('IMAGE '):
            match = re.fullmatch(r'IMAGE (.+) \((\d+), (\d+)\) ([a-f0-9]{64})', line)
            if not match or match[1] in photos:
                raise ValueError(f'Invalid or repeated image in {path}')
            photos[match[1]] = (int(match[2]), int(match[3]), match[4])
        elif line.startswith('UI ') and "'event': 'progress'" in line:
            _, seconds, event = line.split(' ', 2)
            events.append((round(float(seconds)*1000), ast.literal_eval(event)))
    if not stats or not photos or not stats['ms']:
        raise ValueError(f'Expected a complete, timed export in {path}')
    if (len(events) != len(photos) or any(e['total'] != len(photos) for _, e in events)
            or {e['current'] for _, e in events} != set(range(1, len(photos)+1))):
        raise ValueError(f'Incomplete progress data in {path}')
    times = [0] + [t for t, _ in events]
    stats['completionIntervalMs'] = distribution([b-a for a, b in zip(times, times[1:])])
    if all('decodeMs' in e for _, e in events):
        stats['workerCounts'] = dict(Counter(e['worker'] for _, e in events))
        stats['decodeAndPrepareMs'] = distribution([e['decodeMs'] for _, e in events])
        stats['renderAndWriteMs'] = distribution([e['elapsedMs'] - e['decodeMs'] for _, e in events])
        stats['perImageMs'] = distribution([e['elapsedMs'] for _, e in events])
    return stats, photos


def compare(paths):
    first, expected = parse(paths[0])
    runs = [first]
    for path in paths[1:]:
        stats, photos = parse(path)
        mismatches = [key for key in sorted(photos.keys() | expected.keys())
                      if photos.get(key) != expected.get(key)]
        if mismatches:
            raise ValueError(f'{path} output changed: {mismatches}')
        runs.append(stats)
    hashes = ''.join(expected[k][2] for k in sorted(expected))
    return dict(verified=len(expected), combinedSha256=hashlib.sha256(hashes.encode()).hexdigest(), runs=runs)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path)
    parser.add_argument('candidates', type=Path, nargs='+')
    args = parser.parse_args()
    print(json.dumps(compare([args.baseline, *args.candidates]), indent=2))
