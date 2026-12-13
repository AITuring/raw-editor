"""Audit a complete V19+ four-camera ACR report, one vote per photograph.

The same-mask scores come from four-camera-acr.py. The median paired change
is independent of how far apart the two group medians are. A negative delta
means closer to that reference rendering, not necessarily better fidelity.
"""
import argparse
import csv
import json
import math
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parents[1] / 'tests/acceptance'
DETAIL = ('shadowTexture', 'shadowClusterW1', 'shadowClusterTail75', 'shadowCluster',
          'shadowCoarseShare', 'shadowFine', 'shadowCoarse', 'shadowChroma',
          'edgeDetail', 'edgeChroma', 'highlightStep', 'highlightChroma')
METRICS = ('dE00', 'midEV') + DETAIL


def percentile90(values):
    ordered = sorted(values)
    index = .9 * (len(ordered) - 1)
    lower = int(index)
    return ordered[lower] + (index - lower) * (ordered[math.ceil(index)] - ordered[lower])


def pair(row, name):
    if name in DETAIL:
        values = [row['detail'][name + suffix] for suffix in ('GapBase', 'GapTrial')]
    else:
        values = [row[key][name] for key in ('base', 'test')]
    if values == [None, None]:
        return None
    if any(type(v) not in (int, float) or not math.isfinite(v)
           or (v < 0 and name != 'midEV') for v in values):
        raise ValueError(f'Invalid or unpaired {name} for ' + row['base']['id'])
    return tuple(map(abs, values))


def summarize(rows, name):
    values = [(row['base']['id'], *val) for row in rows if (val := pair(row, name)) is not None]
    stats = dict(total=len(rows), valid=len(values), missing=len(rows)-len(values))
    if not values:
        return dict(stats, medianBase=None, medianTrial=None, p90Base=None, p90Trial=None,
                    pairedMedian=None, closer=0, same=0, further=0, worstId=None, worstIncrease=None)
    keys, a, b = zip(*values)
    changes = [round(v-u, 9) for u, v in zip(a, b)]
    worst = max(changes)
    return dict(stats, medianBase=median(a), medianTrial=median(b), p90Base=percentile90(a),
                p90Trial=percentile90(b), pairedMedian=median(changes),
                closer=sum(d < 0 for d in changes), same=changes.count(0),
                further=sum(d > 0 for d in changes), worstId=keys[changes.index(worst)] if worst > 0 else None,
                worstIncrease=worst if worst > 0 else None)


def direction(rows, name):
    """Keep signed image means separate from mean absolute tile errors."""
    fields = ('signedMedianBase', 'signedMedianTrial', 'aboveReferenceBase',
              'aboveReferenceTrial', 'meanIncreased')
    measurements = []
    if name in ('edgeDetail', 'shadowTexture'):
        for row in rows:
            if pair(row, name) is None:
                continue
            values = [row['detail'][name + key] for key in ('Acr', 'Base', 'Trial')]
            if any(type(v) not in (int, float) or not math.isfinite(v) for v in values):
                raise ValueError(f'Invalid {name} means for ' + row['base']['id'])
            ref, a, b = values
            measurements.append((a-ref, b-ref))
    if not measurements:
        return dict.fromkeys(fields)
    a, b = zip(*measurements)
    return dict(zip(fields, (round(median(a), 6), round(median(b), 6),
                             sum(v > 0 for v in a), sum(v > 0 for v in b),
                             sum(y > x for x, y in measurements))))


def groups(rows):
    yield 'all', rows
    active = [r for r in rows if r['base']['iso'] > 1600]
    yield 'above1600', active
    yield 'highISO', [r for r in active if r['base']['iso'] >= 2500]
    for group in ('original', 'extra'):
        yield group + '/above1600', [r for r in active if (r['detail']['split'] == 'external') == (group == 'extra')]
    for camera in sorted({r['base']['camera'] for r in rows}):
        batch = [r for r in rows if r['base']['camera'] == camera]
        yield camera + '/all', batch
        yield camera + '/above1600', [r for r in batch if r['base']['iso'] > 1600]


def review(root):
    report = json.loads((root / 'acr-comparison.json').read_text())
    baseline, trial = (s['processVersion'] for s in report['settings'])
    if (type(baseline) is not int or type(trial) is not int
            or trial < 19 or (trial != baseline + 1 and (baseline, trial) != (20, 22))):
        raise ValueError('Expected consecutive versions starting with a V19 trial, or V20 vs V22')
    samples = {}
    for path, extra in [('four-camera-raw.json', False), ('four-camera-extra-40.json', True)]:
        for sample in json.loads((HERE / path).read_text())['samples']:
            if sample['id'] in samples:
                raise ValueError('Duplicate input ID')
            samples[sample['id']] = (sample, extra)
    seen = set()
    rows = report['rows']
    for row in rows:
        b, t, d = row['base'], row['test'], row['detail']
        key = b['id']
        if key not in samples or key in seen:
            raise ValueError('Unexpected or duplicate photo ' + key)
        sample, extra = samples[key]
        if (t['id'] != key or d['id'] != key or b['camera'] != t['camera'] or b['camera'] != key.split('-')[0]
                or any(entry['iso'] != sample['iso'] for entry in (b, t, d))
                or d['split'] not in (('external',) if extra else ('fit', 'holdout'))):
            raise ValueError('Mismatched metadata ' + key)
        seen.add(key)
    if seen != samples.keys():
        raise ValueError('Incomplete combined comparison')
    result = [dict(scope=scope, metric=name, baseVersion=baseline, trialVersion=trial,
                   reference=report['reference'], **summarize(batch, name), **direction(batch, name))
              for scope, batch in groups(rows) for name in METRICS]
    with (root / 'paired-review.csv').open('w', newline='', encoding='utf-8-sig') as f:
        writer = csv.DictWriter(f, fieldnames=list(result[0]))
        writer.writeheader()
        writer.writerows(result)
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('report', type=Path, help='Combined four-camera report directory')
    for item in review(parser.parse_args().report):
        if item['scope'] == 'above1600':
            print(item['metric'], item['closer'], '/', item['valid'], 'closer, median paired change',
                  item['pairedMedian'], 'largest regression', item['worstId'])
