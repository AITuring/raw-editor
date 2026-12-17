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


# The worker assigns a single exclusive bucket to every microsecond. Missing
# buckets mean skipped work. Mixed runs report distributions over active photos.
def stage_stats(events, photos):
    by_index = {e['index']: e for e in events}
    if set(by_index) != set(range(len(photos))) or not all(e['success'] for e in events):
        raise ValueError('Expected a successful profile for every input')
    groups = {}
    repeated = {}
    for name, (width, height, digest) in photos.items():
        e = by_index[int(name.split('-', 1)[0]) - 1]
        profile = e['profile']
        stages = profile['stagesUs']
        if not stages or not all(isinstance(us, int) and us >= 0 for us in stages.values()):
            raise ValueError(f'Invalid durations for {name}')
        # Durations are truncated once per bucket, total time once per image.
        delta = sum(stages.values()) - e['elapsedMs'] * 1000
        if not -len(stages) < delta < 1000:
            raise ValueError(f'Inconsistent timing for {name}')
        overlap = profile.get('overlapUs', 0)
        if not 0 <= overlap < 1000 * (1 + e.get('decodeMs', e['elapsedMs'])):
            raise ValueError(f'Invalid overlap for {name}')
        for key, stage in [('bayerGpuWaitUs', 'bayerDenoise'), ('renderGpuWaitUs', 'gpuRender')]:
            if not 0 <= profile.get(key, 0) <= stages.get(stage, 0):
                raise ValueError(f'Invalid {key} for {name}')
        if profile.get('metalDetailStrips', 0) and 'detail' not in stages:
            raise ValueError(f'Detail strips outside detail stage for {name}')
        if not profile['cacheHit']:
            required = {'rawRead', 'bayer', 'color', 'gpuPrepare', 'gpuRender', 'output'}
            if (profile['iso'] or 0) > 1600:
                required.update(['bayerDenoise', 'luma', 'detail'])
            if not required <= stages.keys():
                raise ValueError(f'Missing stages for {name}: {required - stages.keys()}')
        label = 'highIso' if (profile['iso'] or 0) > 1600 else 'otherIso'
        rows = groups.setdefault(label, {})
        for key, us in stages.items():
            rows.setdefault(key, []).append(round(us / 1000, 3))
        rows.setdefault('total', []).append(e['elapsedMs'])
        rows.setdefault('msPerMP', []).append(round(1e6 * e['elapsedMs'] / (width * height), 3))
        match = re.fullmatch(r'\d+-(RAW-\d+)-round(\d+)\.jpg', name)
        if match:
            repeated.setdefault(match[1], []).append((int(match[2]), digest, e))
    summary = {name: {k: dict(n=len(v), **distribution(v)) for k, v in rows.items()}
               for name, rows in groups.items()}
    summary['neuralBackend'] = dict(Counter(e['profile']['neuralBackend'] or 'none' for e in events))
    if any('overlapUs' in e['profile'] for e in events):
        profiles = [e['profile'] for e in events]
        summary['pipeline'] = dict(
            overlappedPhotos=sum(p['overlapUs'] > 0 for p in profiles),
            overlapMs=round(sum(p['overlapUs'] for p in profiles) / 1000, 3),
            outputWaitMs=round(sum(p['stagesUs'].get('outputWait', 0) for p in profiles) / 1000, 3),
            metalChromaPhotos=sum(p['metalChromaStrips'] > 0 for p in profiles),
            metalLumaPhotos=sum(p['metalLumaStrips'] > 0 for p in profiles),
            metalChromaStrips=sum(p['metalChromaStrips'] for p in profiles),
            metalLumaStrips=sum(p['metalLumaStrips'] for p in profiles),
            rgbFallbacks=sum(p['rgbFallback'] for p in profiles),
        )
        if any('metalDetailStrips' in p for p in profiles):
            summary['pipeline'].update(
                metalDetailPhotos=sum(p['metalDetailStrips'] > 0 for p in profiles),
                metalDetailStrips=sum(p['metalDetailStrips'] for p in profiles),
                gpuProcessorBuilds=sum(p['gpuProcessorBuilt'] for p in profiles) if all(
                    'gpuProcessorBuilt' in p for p in profiles) else None,
                releasedInputPhotos=sum(p['releasedInputBytes'] > 0 for p in profiles),
                maxReleasedInputBytes=max(p['releasedInputBytes'] for p in profiles),
                bayerGpuWaitMs=round(sum(p['bayerGpuWaitUs'] for p in profiles) / 1000, 3),
                renderGpuWaitMs=round(sum(p['renderGpuWaitUs'] for p in profiles) / 1000, 3),
            )
    if repeated:
        spread = {}
        for name, runs in sorted(repeated.items()):
            if sorted(r[0] for r in runs) != [1, 2, 3] or len({r[1] for r in runs}) != 1:
                raise ValueError(f'Incomplete rounds or different pixels for {name}')
            times = [e['elapsedMs'] for _, _, e in sorted(runs)]
            stages = [e['profile']['stagesUs'] for _, _, e in runs]
            ranges = {}
            for k in sorted(set().union(*stages)):
                values = [s.get(k, 0) for s in stages]
                ranges[k] = round((max(values) - min(values)) / 1000, 3)
            spread[name] = dict(roundMs=times, rangeMs=max(times)-min(times),
                                stageRangeMs=ranges)
        summary['samePhoto'] = spread
    return summary


def verify_recovery(events, count, completed):
    # The interrupted batch, remaining selection, and each individual retry
    # have separate progress counters but share the original plan indices.
    if not 0 < completed <= count - 2:
        raise ValueError('Invalid interrupted batch size')
    expected = [(i, True, i+1, count) for i in range(completed)]
    expected += [(i, i < count-2, i+1-completed, count-completed)
                 for i in range(completed, count)]
    expected += [(i, True, 1, 1) for i in (count-2, count-1)]
    actual = [(e['index'], e['success'], e['current'], e['total']) for e in events]
    if actual != expected:
        raise ValueError(f'Unexpected resumed selection or retries: {actual}')


def parse(path):
    stats = None
    photos = {}
    events = []
    completed = None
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
        elif line.startswith('UI ') and "'event': 'offered'" in line:
            completed = ast.literal_eval(line.split(' ', 2)[2])['completed']
        elif line.startswith('LOAD '):
            if not stats:
                raise ValueError(f'Missing export stats in {path}')
            stats['load'] = ast.literal_eval(line[5:])
    if stats and photos and completed is not None:
        verify_recovery([e for _, e in events], len(photos), completed)
        # A restart resets the clock. Do not mix recovery with uninterrupted
        # intervals, or include intentional failures in the stage profiles.
        stats['recovery'] = dict(completedBeforeRestart=completed, retried=2,
                                 resumeMs=stats.pop('ms'))
        return stats, photos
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
    if any('profile' in e for _, e in events):
        if not all(isinstance(e.get('profile'), dict) for _, e in events):
            raise ValueError(f'Incomplete profiles in {path}')
        stats['profileMs'] = stage_stats([e for _, e in events], photos)
    return stats, photos


def compare(paths):
    if paths[0].suffix == '.json':
        # The checked-in masked reference lets a clean checkout verify fresh
        # desktop runs without the original machine's ignored output folder.
        baseline = json.loads(paths[0].read_text())
        first = baseline['runs']['reference']
        expected = {f['name']: (f['width'], f['height'], f['sha256']) for f in baseline['files']}
        if not expected or len(expected) != len(baseline['files']) or len(expected) != baseline['verified']:
            raise ValueError('Incomplete or duplicate baseline entries')
    else:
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
    parser.add_argument('baseline', type=Path, help='Reference log or export-pressure-results.json')
    parser.add_argument('candidates', type=Path, nargs='+')
    args = parser.parse_args()
    print(json.dumps(compare([args.baseline, *args.candidates]), indent=2))
