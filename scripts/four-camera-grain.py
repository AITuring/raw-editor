"""Audit shadow grain in a Camera Raw comparison without re-rendering.

Read acr-comparison.json and the three sets of center PNGs from the report
directory. Write grain.csv and grain-summary.csv. All gaps are percentage
points. The original shadowCluster compares matching tiles. shadowClusterW1
compares sorted values within a photo, so a permutation of the same tiles
has zero cost. shadowClusterTail75 measures the fraction of selected tiles
with over 75% of coarse energy in a single 8x8 window. Both use the existing
mask and minimum of four tiles. Check tile counts for sparse tails.
"""
import argparse
import json
from pathlib import Path
import runpy


acr = runpy.run_path(str(Path(__file__).with_name('four-camera-acr.py')))
METRICS = ('shadowCluster',) + acr['DISTRIBUTION_METRICS']


def measure(root, row):
    base, trial, detail = row['base'], row['test'], row['detail']
    key = base['id']
    if (Path(key).name != key or key != trial['id'] or key != detail['id']
            or base['camera'] != trial['camera'] or base['iso'] != trial['iso'] or base['iso'] != detail['iso']):
        raise ValueError('Inconsistent comparison metadata for ' + key)
    stems = (root / 'acr/pairs' / (key + '-acr'), root / 'pairs' / (key + '-editor'),
             root / 'trial/pairs' / (key + '-editor'))
    stats = acr['transitions'](*(acr['read_crop'](p) for p in stems), distribution=True)
    for field, value in stats.items():
        # V18 archives predate the two distribution metrics.
        if field.startswith(acr['DISTRIBUTION_METRICS']) and field not in detail:
            continue
        if field.startswith('shadow') and (field not in detail or detail[field] != value):
            raise ValueError(f'Crop and report disagree for {key}, {field}')
    paired = {k: v for k, v in stats.items() if k.startswith('shadowCluster')}
    return dict(id=key, camera=base['camera'], iso=base['iso'], shadowFlatTiles=stats['shadowFlatTiles'],
                **paired)


def audit(root, out):
    report = json.loads((root / 'acr-comparison.json').read_text())
    base, trial = (opts['processVersion'] for opts in report['settings'])
    if (type(base) is not int or type(trial) is not int or trial < 18
            or (trial != base + 1 and (base, trial) != (20, 22))):
        raise ValueError('Expected consecutive versions with V18 or later as the trial, or V20 vs V22')
    info = dict(reference=report['reference'], baseVersion=base, trialVersion=trial)
    rows = [measure(root, row) for row in report['rows']]
    if not rows or len({row['id'] for row in rows}) != len(rows):
        raise ValueError('Empty comparison or duplicate photo ID')
    summary = [dict(row, **info) for row in acr['shadow_summary'](rows, metrics=METRICS)]
    out.mkdir(parents=True, exist_ok=True)
    acr['save_csv'](out / 'grain.csv', [dict(row, **info) for row in rows])
    acr['save_csv'](out / 'grain-summary.csv', summary)
    return summary


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('report', type=Path, help='Directory containing acr-comparison.json and report.html')
    parser.add_argument('--out', type=Path, help='CSV destination, defaults to the report directory')
    args = parser.parse_args()
    for row in audit(args.report, args.out or args.report):
        if row['scope'] in ('highISO', 'above1600') and row['valid']:
            print('{scope} {metric} V{baseVersion} {GapBase:.5f} -> V{trialVersion} {GapTrial:.5f}, '
                  '{closer}/{valid} closer'.format(**row))
