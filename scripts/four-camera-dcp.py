"""Compare V14 and V15 on the same eight RAWs using locally installed DCPs.

Uses the same desktop binary, manifests, JPEG sampling and ACR references as
four-camera-acr.py. No profiles or user photos are copied into the repository.
"""
import argparse
import csv
import json
from pathlib import Path
import runpy
import shutil
from types import SimpleNamespace

from PIL import Image

HERE = Path(__file__).resolve().parent
acr = runpy.run_path(str(HERE / 'four-camera-acr.py'))
raw = acr['raw']
digest = raw['digest']
CASES = {
    'Nikon_Z6': ('Nikon Z 6', ['DSC_1050', 'DSC_4235']),
    'Nikon_Z7II': ('Nikon Z 7 2', ['DSC_0374', 'DSC_0734']),
    'Sony_A7IV': ('Sony ILCE-7M4', ['DSC07543', 'DSC09380']),
    'Sony_A7RV': ('Sony ILCE-7RM5', ['DSC06520', 'DSC02557']),
}
# Absence of a style is intentional: this tests the real V15 default.
RUNS = [
    ('oldAdobe', 14, 'adobe', None),
    ('adobe', 15, 'adobe', None),
    ('fullAdobe', 15, 'adobe', 'full'),
    ('oldCamera', 14, 'camera', None),
    ('camera', 15, 'camera', 'calibration'),
    ('look', 15, 'camera', 'look'),
    ('fullCamera', 15, 'camera', 'full'),
]


def read(path):
    return json.loads(path.read_text(encoding='utf-8'))


def validate(cfg, version, profile, style):
    cfg = dict(cfg)
    if (cfg.pop('toneMapper', 'basic') != 'basic' or cfg.pop('cameraProfile', 'standard') != 'standard'
            or cfg.pop('processVersion', None) != version or cfg.pop('dcpProfilePath', None) != str(profile)):
        raise ValueError('Different profile, renderer or version')
    selection = cfg.pop('dcpStyle', None)
    if isinstance(selection, bool):
        selection = 'full' if selection else 'calibration'
    if cfg or selection != style:
        raise ValueError('Unexpected DCP style or edits')


def measure(folder, destination, reference, sample, version, profile, style):
    config = read(folder / 'run.json')
    validate(config['settings'], version, profile, style)
    if (config['depth'], config['space']) != (16, 'srgb'):
        raise ValueError('Expected a 16-bit sRGB export')
    source = folder / 'tiff' / (sample['id'] + '.tiff')
    receipt = read(source.with_suffix('.json'))
    if receipt['source'] != sample['sha256'] or digest(source) != receipt['output']:
        raise ValueError(f'Source or output checksum mismatch: {source}')
    info = acr['reports']['inspect_tiff'](source)
    with Image.open(source) as frame:
        w, h = frame.size
        if (w, h) != (reference['width'], reference['height']):
            raise ValueError('Reference and output dimensions differ')
        frame.crop((w//2-320, h//2-320, w//2+320, h//2+320)).save(str(destination)+'-detail.png')
        frame.thumbnail((1200, 1200), Image.Resampling.LANCZOS)
        frame.save(destination.with_suffix('.jpg'), quality=95, subsampling=0)
    return dict(processVersion=version, profile=profile.name, profileSha256=digest(profile),
                binary=config['binarySha256'], output=receipt['output'], high=info['high'])


def run(args):
    root = args.out.resolve()
    pairs = root / 'pairs'
    pairs.mkdir(parents=True, exist_ok=True)
    groups = {}
    for extra, directory in [(False, args.original), (True, args.extra)]:
        samples = raw['verify'](directory, extra)
        for sample in samples:
            groups[sample['id']] = directory, samples, sample
    data = read(args.reference / 'acr-comparison.json')
    meta = {r['base']['id']: r['base'] for r in data['rows']}
    with (args.reference / 'acr/settings.csv').open(encoding='utf-8-sig', newline='') as handle:
        references = {r['id']: r for r in csv.DictReader(handle)}
    rows = []
    for prefix, (model, names) in CASES.items():
        look = 'Standard' if model.startswith('Nikon') else 'ST'
        profiles = {
            'adobe': args.profiles / 'Adobe Standard' / (model+' Adobe Standard.dcp'),
            'camera': args.profiles / 'Camera' / model / (model+' Camera '+look+'.dcp'),
        }
        for name in names:
            key = prefix+'-'+name
            directory, samples, sample = groups[key]
            reference = references[key]
            if (reference['source'] != sample['sha256'] or reference['Version'] != '18.5'
                    or reference['LookName'] != 'Adobe Color'
                    or any(int(reference[k]) != meta[key][k] for k in ('width', 'height'))):
                raise ValueError('Mismatched Camera Raw reference: ' + key)
            for suffix in ['.jpg', '-detail.png']:
                shutil.copyfile(args.reference / 'acr/pairs' / (key+'-acr'+suffix), pairs / (key+'-acr'+suffix))
            for mode, version, which, style in RUNS:
                profile = profiles[which].resolve(strict=True)
                folder = root / 'renders' / mode / key
                if not args.measure_only:
                    if folder.is_symlink():
                        raise ValueError('Use a new directory for fresh exports')
                    folder.mkdir(parents=True, exist_ok=True)
                    cfg = dict(processVersion=version, dcpProfilePath=str(profile))
                    if style:
                        cfg['dcpStyle'] = style
                    recipe = folder / 'recipe.json'
                    recipe.write_text(json.dumps(cfg))
                    raw['export'](SimpleNamespace(out=folder, adjustments=recipe, binary=args.binary,
                                                  fresh=False, root=directory, only=[key], resume=False), samples)
                dest = pairs / (key+'-'+mode)
                audit = measure(folder, dest, meta[key], sample, version, profile, style)
                with Image.open(pairs / (key+'-acr.jpg')) as ref, Image.open(dest.with_suffix('.jpg')) as img:
                    score = acr['compare'](ref, img)
                rows.append(dict(id=key, iso=sample['iso'], scene=sample['scene'], mode=mode,
                                 source=sample['sha256'], **audit, **score))
            print('Verified', key, flush=True)
    acr['save_csv'](root / 'comparison.csv', rows)
    template = (HERE / 'four-camera-dcp.html').read_text()
    if template.count('/*DATA*/ []') != 1:
        raise ValueError('Missing DCP viewer data placeholder')
    script = json.dumps(rows).replace('<', r'\u003c')
    (root / 'report.html').write_text(template.replace('/*DATA*/ []', script), encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--reference', required=True, type=Path, help='Combined four-camera-acr.py directory')
    parser.add_argument('--profiles', required=True, type=Path, help='Local CameraProfiles directory')
    parser.add_argument('--original', type=Path, default=raw['DEFAULT_DIR'])
    parser.add_argument('--extra', required=True, type=Path)
    parser.add_argument('--binary', type=Path, default=HERE.parent/'src-tauri/target/debug/raw-editor')
    parser.add_argument('--measure-only', action='store_true')
    run(parser.parse_args())
