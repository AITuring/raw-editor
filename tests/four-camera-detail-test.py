"""Synthetic spatial-grain and color checks for Camera Raw comparisons."""
import json
from hashlib import sha256
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

import numpy as np
from PIL import Image


acr = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts' / 'four-camera-acr.py'))
grain = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts' / 'four-camera-grain.py'))
review = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts' / 'four-camera-review.py'))
detail = acr['detail']


def metrics(y, guide=None):
    return detail(np.repeat(y[..., None], 3, axis=2).astype(np.float32), y if guide is None else guide)


class PairedReviewTests(unittest.TestCase):
    def test_signed_image_means_are_separate_from_absolute_tile_gaps(self):
        rows = [dict(base=dict(id='edge'), detail=dict(
            edgeDetailAcr=10, edgeDetailBase=9, edgeDetailTrial=10.5,
            edgeDetailGapBase=1.5, edgeDetailGapTrial=2))]
        result = review['direction'](rows, 'edgeDetail')
        self.assertEqual((result['signedMedianBase'], result['signedMedianTrial']), (-1, .5))
        self.assertEqual((result['aboveReferenceBase'], result['aboveReferenceTrial']), (0, 1))
        self.assertEqual(result['meanIncreased'], 1)
        self.assertEqual(review['summarize'](rows, 'edgeDetail')['further'], 1)
        rows[0]['detail']['edgeDetailAcr'] = None
        with self.assertRaises(ValueError):
            review['direction'](rows, 'edgeDetail')

    def test_paired_median_is_not_the_difference_of_group_medians(self):
        rows = [dict(base=dict(id=str(i), midEV=a), test=dict(midEV=b))
                for i, (a, b) in enumerate([(-.1, -.2), (.3, -.3), (.4, .1), (None, None)])]
        result = review['summarize'](rows, 'midEV')
        self.assertEqual((result['valid'], result['missing']), (3, 1))
        self.assertEqual((result['medianBase'], result['medianTrial']), (.3, .2))
        self.assertEqual(result['pairedMedian'], 0)
        self.assertAlmostEqual(result['p90Base'], .38)
        self.assertEqual((result['closer'], result['same'], result['further']), (1, 1, 1))
        self.assertEqual((result['worstId'], result['worstIncrease']), ('0', .1))
        self.assertIsNone(review['summarize'](rows[-1:], 'midEV')['p90Trial'])

    def test_bad_or_unpaired_measurements_cannot_count_as_improvements(self):
        for bad in (True, '0', float('nan'), float('inf'), -.01, None):
            row = dict(base=dict(id='x'), detail=dict(shadowTextureGapBase=1,
                                                     shadowTextureGapTrial=bad))
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                review['pair'](row, 'shadowTexture')

    def test_both_manifests_are_required_with_their_original_splits(self):
        rows = []
        for manifest, split in [('MANIFEST', 'fit'), ('EXTRA_MANIFEST', 'external')]:
            for s in json.loads(acr['raw'][manifest].read_text())['samples']:
                base = dict(id=s['id'], camera=s['id'].split('-')[0], iso=s['iso'], dE00=2, midEV=.1)
                d = dict(id=s['id'], iso=s['iso'], split=split)
                for metric in review['DETAIL']:
                    d[metric + 'GapBase'] = d[metric + 'GapTrial'] = None
                rows.append(dict(base=base, test=base, detail=d))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def run(data):
                doc = dict(reference='test', rows=data, settings=[dict(processVersion=v) for v in (19, 20)])
                (root / 'acr-comparison.json').write_text(json.dumps(doc))
                return review['review'](root)
            counts = {r['scope']: r['total'] for r in run(rows)}
            self.assertEqual((counts['all'], counts['above1600'], counts['highISO']), (104, 34, 17))
            self.assertEqual(counts['extra/above1600'], 12)
            for bad in (rows[:-1], rows + rows[:1],
                        [dict(rows[0], detail=dict(rows[0]['detail'], split='unknown'))] + rows[1:]):
                with self.assertRaises(ValueError):
                    run(bad)


class ReferenceTests(unittest.TestCase):
    def test_explicit_version_can_override_a_fresh_recipe_without_legacy_defaults(self):
        main = acr['raw']['main']
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            recipe = out / 'v20.json'
            recipe.write_text('{"processVersion":20}')
            for flags, expected in [
                ([], dict(processVersion=2, toneMapper='basic', cameraProfile='standard')),
                (['--fresh'], {}),
                (['--fresh', '--adjustments', str(recipe)], dict(processVersion=20)),
            ]:
                dest = out / str(len(flags))
                argv = ['four-camera-raw.py', '--binary', __file__, '--out', str(dest), *flags]
                with patch('sys.argv', argv), patch.dict(main.__globals__, verify=lambda *_: []):
                    main()
                self.assertEqual(json.loads((dest / 'run.json').read_text())['settings'], expected)

    def test_remosaic_join_rejects_mixed_inputs_and_partial_runs(self):
        compare = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts/remosaic-reference/compare.py'))
        ids = [s['id'] for name in ('MANIFEST', 'EXTRA_MANIFEST')
               for s in json.loads(acr['raw'][name].read_text())['samples']]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log, reference = root / 'test.log', root / 'scores.csv'
            png, linear = sha256(b'png').hexdigest(), sha256(b'linear').hexdigest()
            scores = ['id,mode,png,input,maxCfaError,rmse,chromaRmse']
            entries = []
            for key in ids:
                (root / (key + '-acr-detail.png')).write_bytes(b'png')
                entries.append(f'v16_remosaic,{key},{png},{linear},0.1,0.2,0.08,0.16')
                for method in ('rcd', 'amaze'):
                    scores.append(f'{key},{method},{png},{linear},0,0.09,0.18')
            reference.write_text('\n'.join(scores))
            good = '\n'.join(entries)
            log.write_text(good)
            rows = compare['load_results'](log, reference, root)
            self.assertEqual(len(rows), 104)
            self.assertAlmostEqual(rows[0]['deltaRGB'], -.02)
            for bad in [good.replace(png, linear, 1), good.replace(linear, png, 1),
                        '\n'.join(entries[:-1]), good + '\n' + entries[0]]:
                log.write_text(bad)
                with self.assertRaises(ValueError):
                    compare['load_results'](log, reference, root)


class ColorDifferenceTests(unittest.TestCase):
    def test_dcp_comparison_rejects_mixed_recipes_and_keeps_unset_default(self):
        study = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts' / 'four-camera-dcp.py'))
        validate = study['validate']
        profile = Path('test.dcp')
        cfg = dict(processVersion=15, dcpProfilePath=str(profile))
        validate(cfg, 15, profile, None)
        validate(dict(cfg, dcpStyle='look'), 15, profile, 'look')
        validate(dict(cfg, dcpStyle=True), 15, profile, 'full')
        validate(dict(cfg, dcpStyle=False), 15, profile, 'calibration')
        for change in (dict(dcpStyle='full'), dict(dcpStyle='calibration'), dict(exposure=1),
                       dict(processVersion=14), dict(dcpProfilePath='wrong.dcp'), dict(toneMapper='agx')):
            with self.assertRaises(ValueError):
                validate(dict(cfg, **change), 15, profile, None)
        self.assertEqual(len({mode[0] for mode in study['RUNS']}), 7)

    def test_archives_and_explicit_recipes_from_v14_to_v20(self):
        with tempfile.TemporaryDirectory() as directory:
            base, trial = (Path(directory) / name for name in ('base', 'trial'))
            base.mkdir()
            trial.mkdir()

            def run(folder, binary, **settings):
                params = dict(depth=16, space='srgb', binarySha256=binary, settings=settings)
                (folder / 'run.json').write_text(json.dumps(params))

            v15 = '4ba86d52a3609bf486be19b7c383649133383d66cb7cc5f0335fb68980516e39'
            run(trial, v15)
            for digest in ('740d2a3526cbf689dfeef436d30321f5f57427062a888f90def1ec6d60ee1ea4',
                           '9463d4e0726585f41bd99adf201cc9aa14d089b96a6190adeed75dd2d9b356f2'):
                run(base, digest)
                self.assertEqual(acr['process_versions']((base, trial)), [14, 15])
            run(base, 'new', processVersion=14)
            run(trial, 'new', processVersion=15)
            self.assertEqual(acr['process_versions']((base, trial)), [14, 15])
            run(base, 'new', processVersion=13)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            v16 = '2e38bf3756501437482300bdf4610557c7997a7115ff1ed52d07f1a648fb58ca'
            run(trial, v16)
            for digest in (v15, 'dae8d184e4e73402e59f378f432fb2b3f6bc026fdea203c457259311d8b8ade6',
                           '5bd4a5f497a8c8f8f12cae3ac071afa417fb541d378a967f067cf0acfd7d1fd5'):
                run(base, digest)
                self.assertEqual(acr['process_versions']((base, trial)), [15, 16])
            run(base, 'new', processVersion=15)
            run(trial, 'new', processVersion=16)
            self.assertEqual(acr['process_versions']((base, trial)), [15, 16])
            run(trial, 'new', processVersion=16, dcpProfilePath='custom.dcp')
            with self.assertRaisesRegex(ValueError, 'default'):
                acr['process_versions']((base, trial))
            v17 = '699ec1539505534372a1e360935eb0893943453c189ab4dc6633b0951dd79d87'
            run(trial, v17)
            for digest in (v16, '1b4c122dd993d82928e8ba816b1ce7c4cc8297a50c81e11f01036c52b484c3a6'):
                run(base, digest)
                self.assertEqual(acr['process_versions']((base, trial)), [16, 17])
            run(base, 'new', processVersion=16)
            run(trial, 'new', processVersion=17)
            self.assertEqual(acr['process_versions']((base, trial)), [16, 17])
            run(trial, 'new', processVersion=18)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            v18 = 'c9a82533ba59f36b30077d1c12b94293e264954931997ed798236acea17b2691'
            run(trial, v18)
            for digest in (v17, '55787025cb9a21f4a985dc54e7fdea4ba15c7fec960db5650d19ba28b6ea6afb',
                           'c5891e5f83ee111402b807f606851e3ad8277d7291350a39127bed37ca7352e9'):
                run(base, digest)
                self.assertEqual(acr['process_versions']((base, trial)), [17, 18])
            run(base, v18, processVersion=17)
            self.assertEqual(acr['process_versions']((base, trial)), [17, 18])
            run(base, 'new', processVersion=17)
            run(trial, 'new', processVersion=18)
            self.assertEqual(acr['process_versions']((base, trial)), [17, 18])
            run(base, v18)
            v20 = 'fc496413406a2b1aa89d6ffb6cce99c3791514e58606909332d9884c2615615f'
            run(trial, v20)
            self.assertEqual(acr['process_versions']((base, trial)), [18, 19])
            v19 = 'c5939f22c368ef4639990278a40f2b06aaeb359e40164fe9d494f19ad4afc675'
            run(trial, v19)
            self.assertEqual(acr['process_versions']((base, trial)), [18, 19])
            run(base, 'new', processVersion=18)
            run(trial, 'new', processVersion=19)
            self.assertEqual(acr['process_versions']((base, trial)), [18, 19])
            run(base, 'new', processVersion=17)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            run(trial, 'new', processVersion=20)
            for digest in (v19, v20):
                run(base, digest)
                self.assertEqual(acr['process_versions']((base, trial)), [19, 20])
            run(base, 'new', processVersion=19)
            self.assertEqual(acr['process_versions']((base, trial)), [19, 20])
            for opts in ({}, {'processVersion': '20'}, {'processVersion': 20.0}):
                run(trial, 'new', **opts)
                with self.assertRaisesRegex(ValueError, 'sequential'):
                    acr['process_versions']((base, trial))
            run(base, 'new', processVersion=20)
            v21 = '51028ac7fad39ea099dec925e103c561d5e8e2585325db5c4b3b559b809aed87'
            run(trial, v21)
            self.assertEqual(acr['process_versions']((base, trial)), [20, 21])
            run(trial, 'new', processVersion=21)
            self.assertEqual(acr['process_versions']((base, trial)), [20, 21])
            run(base, v21)
            run(trial, 'new', processVersion=22)
            self.assertEqual(acr['process_versions']((base, trial)), [21, 22])
            run(trial, 'new', processVersion=23)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            run(base, 'new', processVersion=22)
            self.assertEqual(acr['process_versions']((base, trial)), [22, 23])
            run(trial, 'new', processVersion=24)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            run(base, 'new', processVersion=23)
            self.assertEqual(acr['process_versions']((base, trial)), [23, 24])
            run(trial, 'new', processVersion=25)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            run(base, 'new', processVersion=24)
            self.assertEqual(acr['process_versions']((base, trial)), [24, 25])
            run(base, 'new', processVersion=25)
            run(trial, 'new')
            self.assertEqual(acr['process_versions']((base, trial)), [25, 26])
            run(trial, 'new', processVersion=26)
            self.assertEqual(acr['process_versions']((base, trial)), [25, 26])
            run(base, 'new', processVersion=26)
            run(trial, 'new', processVersion=27)
            self.assertEqual(acr['process_versions']((base, trial)), [26, 27])
            run(base, 'new')
            self.assertEqual(acr['process_versions']((base, trial)), [26, 27])
            run(base, 'new', processVersion=27)
            run(trial, 'new', processVersion=28)
            with self.assertRaisesRegex(ValueError, 'sequential'):
                acr['process_versions']((base, trial))
            run(trial, 'new', processVersion=22)
            for version in (20, 21):
                run(base, 'new', processVersion=version)
                self.assertEqual(acr['process_versions']((base, trial)), [version, 22])
            for version in (19, 20.0, '20', 22):
                run(base, 'new', processVersion=version)
                with self.assertRaisesRegex(ValueError, 'sequential'):
                    acr['process_versions']((base, trial))

    def test_published_ciede2000_pairs(self):
        # Sharma, Wu & Dalal (2005), selected supplementary pairs covering
        # blue, neutral, antipodal hues and differences in lightness.
        # https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/dataNprograms/ciede2000testdata.txt
        vectors = np.array([
            [50, 2.6772, -79.7751, 50, 0, -82.7485, 2.0425],
            [50, 0, 0, 50, -1, 2, 2.3669],
            [50, 2.49, -.001, 50, -2.49, .0009, 7.1792],
            [50, 2.49, -.001, 50, -2.49, .001, 7.1792],
            [50, 2.49, -.001, 50, -2.49, .0011, 7.2195],
            [50, -.001, 2.49, 50, .001, -2.49, 4.8045],
            [50, -.001, 2.49, 50, .0011, -2.49, 4.7461],
            [50, 2.5, 0, 73, 25, -18, 27.1492],
            [2.0776, .0795, -1.1350, .9033, -.0636, -.5514, .9082],
        ])
        left, right = vectors[:, :3], vectors[:, 3:6]
        de = acr['color']['ciede2000']
        np.testing.assert_allclose(de(left, right), vectors[:, 6], atol=.00005, rtol=0)
        np.testing.assert_array_equal(de(left, right), de(right, left))
        np.testing.assert_array_equal(de(left, left), 0.)
        with self.assertRaises(ValueError):
            de([0, 0, np.nan], [0, 0, 0])
        with self.assertRaises(ValueError):
            de([0, 0], [0, 0])

    def test_preview_delta_includes_lightness_and_uses_fixed_reference_mask(self):
        rgb = np.repeat(np.tile(np.arange(80, 176, dtype=np.uint8), (96, 1))[..., None], 3, 2)
        ref, trial = Image.fromarray(rgb), Image.fromarray(rgb + 30)
        same = acr['compare'](ref, ref)
        self.assertEqual((same['dE00'], same['dE00P90']), (0, 0))
        diff = acr['compare'](ref, trial)
        self.assertLess(diff['abFloat'], .01)
        self.assertGreater(diff['dE00'], 8.)
        self.assertGreater(diff['dE00P90'], diff['dE00'])
        self.assertEqual(diff['dE00Cells'], 96**2)
        dark = acr['compare'](Image.fromarray(rgb//8), trial)
        self.assertEqual(dark['dE00Cells'], 0)
        self.assertIsNone(dark['dE00'])
        self.assertIsNone(dark['dE00P90'])

    def test_tiff_delta_detects_low_bits_and_checks_receipts(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / (key+'.tiff') for key in ('acr', 'base', 'trial')]
            for path in paths:
                path.write_bytes(path.name.encode())
                path.with_suffix('.json').write_text(json.dumps({'output': acr['raw']['digest'](path)}))

            def read(path):
                rgb = np.full((96, 96, 3), 32768 + int(path == paths[2]), dtype='>u2')
                return rgb, 'sRGB'

            with patch.dict(acr['reports'], read_rgb16=read):
                measured = acr['tiff_color'](paths)
                self.assertEqual(measured['cells'], 96**2)
                self.assertEqual(measured['dE00Base'], 0)
                self.assertGreater(measured['dE00Trial'], 0)
                paths[1].write_bytes(b'wrong render')
                with self.assertRaisesRegex(ValueError, 'Changed output'):
                    acr['tiff_color'](paths)

    def test_chart_and_preview_share_delta_e_and_white_point(self):
        checker = runpy.run_path(str(acr['HERE'] / 'raw-colorchecker.py'))
        rgb = np.repeat(np.tile(np.linspace(.75, .2, 6), 4)[:, None], 3, axis=1)
        samples = rgb[:, None, None, :]
        target = checker['lab_d50'](rgb + .05)
        rows = checker['metrics'](np.zeros((24, 2)), 1, samples, rgb, target)
        patch_rgb = np.broadcast_to(rgb[0], (96, 96, 3))
        scores = acr['color_differences'](acr['color_samples'](patch_rgb + .05), patch_rgb)
        self.assertGreater(rows[0]['dE00'], 0)
        self.assertAlmostEqual(rows[0]['dE00'], scores[1], places=6)


class TransitionTests(unittest.TestCase):
    @staticmethod
    def steps(count, low=80, high=210):
        # Limited number of matching 16x16 tiles. No scored pixels elsewhere.
        im = np.full((640, 640, 3), low, dtype=np.float32)
        for i in range(count):
            im[0:16, i*16+8:i*16+16] = high
        return im

    def test_matching_structure_and_minimum_coverage_are_required(self):
        for n in (0, 3, 4):
            ref = self.steps(n)
            row = acr['transitions'](ref, ref, ref)
            self.assertEqual((row['directionTiles'], row['highlightTiles']), (n, n))
            for metric in acr['TRANSITION_METRICS']:
                for suffix in ('GapBase', 'GapTrial'):
                    self.assertEqual(row[metric+suffix], None if n < 4 else 0)
        vertical = self.steps(8)
        for other in (vertical.transpose(1, 0, 2), np.roll(vertical, 6, axis=1), 255 - vertical):
            row = acr['transitions'](vertical, other, vertical)
            self.assertEqual((row['directionTiles'], row['highlightTiles']), (0, 0))
        dim = self.steps(8, high=150)
        row = acr['transitions'](dim, dim, vertical)
        self.assertEqual((row['directionTiles'], row['highlightTiles']), (8, 0))
        self.assertIsNone(row['highlightStepGapTrial'])
        self.assertGreater(row['edgeDetailGapTrial'], 0)

    def test_weak_edge_mask_is_fixed_and_response_is_signed(self):
        ref = self.steps(4, 32, 44)
        base = self.steps(4, 32, 41)
        for height, response in ((0, 0), (12, 100), (-6, -50)):
            trial = self.steps(4, 32, 32 + height)
            row = acr['transitions'](ref, base, trial, weak_edges=True)
            self.assertEqual(row['weakEdgeTiles'], 4)
            self.assertAlmostEqual(row['weakEdgeBase'], 75, places=3)
            self.assertAlmostEqual(row['weakEdgeTrial'], response, places=3)
            self.assertAlmostEqual(row['weakEdgeGapTrial'], abs(100-response), places=3)
            self.assertEqual(row['attenuatedEdgeTiles'], 4)
            self.assertEqual(row['attenuatedEdgeTrial'], row['weakEdgeTrial'])
        self.assertIsNone(acr['transitions'](ref, ref, base, weak_edges=True)['attenuatedEdgeTrial'])
        sparse = acr['transitions'](ref, self.steps(3, 32, 41), base, weak_edges=True)
        self.assertEqual(sparse['attenuatedEdgeTiles'], 3)
        self.assertIsNone(sparse['attenuatedEdgeBase'])
        for other in (self.steps(3, 32, 44), self.steps(5), self.steps(4, 32, 34)):
            row = acr['transitions'](other, other, ref, weak_edges=True)
            self.assertIsNone(row['weakEdgeGapTrial'])

    def test_amplified_weak_edges_use_the_baseline_only(self):
        ref = self.steps(4, 32, 44)
        stronger = self.steps(4, 32, 47)
        for trial, expected in ((ref, 100), (stronger, 125), (self.steps(4, 32, 41), 75)):
            row = acr['transitions'](ref, stronger, trial, weak_edges=True)
            self.assertEqual(row['amplifiedEdgeTiles'], 4)
            self.assertAlmostEqual(row['amplifiedEdgeBase'], 125, places=3)
            self.assertAlmostEqual(row['amplifiedEdgeTrial'], expected, places=3)
            self.assertIsNone(row['attenuatedEdgeBase'])
        for baseline, count in ((ref, 0), (self.steps(3, 32, 47), 3)):
            row = acr['transitions'](ref, baseline, stronger, weak_edges=True)
            self.assertEqual(row['amplifiedEdgeTiles'], count)
            self.assertIsNone(row['amplifiedEdgeGapTrial'])

    def test_edge_oscillations_blur_and_desaturation_are_distinct(self):
        ref = self.steps(4)
        ref[..., 0] += 12
        alias = ref.copy()
        alias[:16, :64, 0] += 6 * (2*(np.indices((16, 64)).sum(axis=0) % 2)-1)
        row = acr['transitions'](ref, ref, alias)
        self.assertGreater(row['edgeChromaGapTrial'], 0)
        self.assertEqual(row['edgeColorGapTrial'], 0)
        self.assertEqual(row['highlightChromaGapTrial'], 0)
        gray = np.repeat((ref @ acr['Y'])[..., None], 3, axis=2)
        row = acr['transitions'](ref, ref, gray)
        self.assertEqual(row['edgeChromaGapTrial'], 0)
        self.assertEqual(row['edgeColorGapTrial'], 12)
        for transpose in (False, True):
            image = ref.transpose(1, 0, 2) if transpose else ref
            row = acr['transitions'](image, image, np.full_like(ref, 120))
            self.assertEqual((row['directionTiles'], row['highlightTiles']), (4, 4))
            self.assertEqual(row['edgeDetailTrial'], 0)
            self.assertAlmostEqual(row['edgeDetailGapTrial'], 65., places=3)
            self.assertAlmostEqual(row['highlightStepGapTrial'], 130., places=3)

    def test_tile_gaps_do_not_cancel_or_include_unselected_tiles(self):
        ref = self.steps(4)
        trial = self.steps(4)
        trial[:16, :32] = self.steps(2, high=180)[:16, :32]
        trial[:16, 32:64] = self.steps(2, high=240)[:16, :32]
        trial[16:] = 250
        row = acr['transitions'](ref, ref, trial)
        self.assertAlmostEqual(row['highlightStepTrial'], row['highlightStepAcr'], places=3)
        self.assertAlmostEqual(row['highlightStepGapTrial'], 30., places=3)
        trial[:16, :64, 2] += (trial[:16, :64, 2] > 120)*10
        row = acr['transitions'](ref, ref, trial)
        self.assertAlmostEqual(row['highlightChromaGapTrial'], 10., places=3)


class ShadowTests(unittest.TestCase):
    @staticmethod
    def field(count, level=32.):
        # Outside the first 'count' tiles, the background is too bright.
        rgb = np.full((640, 640, 3), 160., dtype=np.float32)
        rgb[:16, :16*count] = level
        return rgb

    @staticmethod
    def pattern(width):
        i, j = np.indices((16, 64))
        return (2*((i//width+j//width) % 2)-1)[..., None]

    def test_flat_and_texture_coverage_is_fixed_by_both_guides(self):
        ref = self.field(4)
        for other in (self.field(3), self.field(4, 3), self.field(4, 80)):
            for first, second in [(ref, other), (other, ref)]:
                row = acr['transitions'](first, second, ref, shadows=True)
                self.assertLess(row['shadowFlatTiles'], 4)
                for metric in acr['SHADOW_METRICS']:
                    for key in ('Acr', 'Base', 'Trial', 'GapBase', 'GapTrial'):
                        self.assertIsNone(row[metric+key])
        self.assertNotIn('shadowFlatTiles', acr['transitions'](ref, ref, ref))
        trial = self.field(4, 0)
        trial[16:] = np.random.default_rng(27).uniform(0, 64, trial[16:].shape)
        row = acr['transitions'](ref, ref, trial, shadows=True)
        self.assertEqual(row['shadowFlatTiles'], 4)
        for metric in acr['SHADOW_METRICS'][:3]:
            self.assertEqual(row[metric+'GapTrial'], 0)

    def test_shadow_fine_coarse_and_chroma_are_separate_bands(self):
        ref = self.field(4)
        for width, amplitude in [(1, 3), (4, 2), (8, 1)]:
            trial = ref.copy()
            trial[:16, :64] += self.pattern(width) * amplitude
            row = acr['transitions'](ref, ref, trial, shadows=True)
            self.assertEqual(row['shadowFineTrial'], amplitude if width == 1 else 0)
            self.assertEqual(row['shadowCoarseTrial'], amplitude if width == 4 else 0)
            self.assertEqual(row['shadowChromaTrial'], 0)
        red = ref.copy()
        red[:16, :64, :1] += self.pattern(4) * 2
        row = acr['transitions'](ref, ref, red, shadows=True)
        self.assertEqual(row['shadowChromaGapTrial'], 2)

    def test_equal_rms_does_not_hide_coarse_clumps(self):
        ref = self.field(4)
        ref[:16, :64] += self.pattern(1) + 2 * self.pattern(4)
        clumped = self.field(4)
        y, x = np.indices((16, 64))
        corner = ((y < 8) & (x % 16 < 8))[..., None]
        clumped[:16, :64] += self.pattern(1) + 4 * corner * self.pattern(4)
        row = acr['transitions'](ref, clumped, ref, grain=True)
        self.assertEqual(row['shadowFlatTiles'], 4)
        self.assertEqual((row['shadowClusterAcr'], row['shadowClusterBase']), (25., 100.))
        self.assertEqual((row['shadowClusterGapBase'], row['shadowClusterGapTrial']), (75., 0.))
        for metric in ('shadowFine', 'shadowCoarse', 'shadowCoarseShare'):
            self.assertEqual(row[metric+'GapBase'], 0.)
        self.assertEqual(row['shadowCoarseShareBase'], 80.)
        peak = acr['transitions'](ref, clumped, ref, peak_noise=True)
        self.assertEqual(peak['shadowPeak90Base'], 2 * peak['shadowPeak90Acr'])
        self.assertGreater(peak['shadowPeak90GapBase'], 0.)
        self.assertEqual(peak['shadowPeak90GapTrial'], 0.)
        empty = np.full_like(ref, 200.)
        self.assertIsNone(acr['transitions'](empty, empty, ref, peak_noise=True)['shadowPeak90Base'])
        # Central window straddles all four quadrants, which each have zero mean.
        band = -np.ones((1, 4, 4))
        band[:, 1:3, 1:3] = 3
        cluster, share = acr['grain_distribution'](np.ones(1), band)
        self.assertEqual((cluster.item(), share.item()), (75., 75.))

    def test_shadow_cluster_distribution_is_invariant_to_reordered_tiles(self):
        samples = np.array([[0., 25., 75., 100.], [100., 75., 25., 0.], [25., 25., 25., 25.]])
        dist = acr['cluster_distribution'](samples)
        self.assertEqual(dist['shadowClusterW1GapBase'], 0.)
        self.assertEqual(dist['shadowClusterW1GapTrial'], 37.5)
        self.assertEqual(dist['shadowClusterTail75Acr'], 25.)
        self.assertEqual(dist['shadowClusterTail75GapBase'], 0.)
        self.assertEqual(dist['shadowClusterTail75GapTrial'], 25.)
        self.assertTrue(all(v is None for v in acr['cluster_distribution'](None).values()))

    def test_grain_audit_reuses_exact_mask_and_rejects_changed_crops(self):
        trial = self.field(4)
        trial[:16, :64] += 2 * self.pattern(4)
        ref = trial.copy()
        ref[:16, :32] = 32
        ref[:8, :8] += 4 * self.pattern(4)[:8, :8]
        ref[:8, 16:24] += 4 * self.pattern(4)[:8, :8]
        base = trial.copy()
        base[:16, :64] = np.roll(ref[:16, :64], 32, axis=1)
        crops = (ref, base, trial)
        stats = acr['transitions'](*crops, grain=True)
        measured = acr['transitions'](*crops, distribution=True)
        self.assertEqual({key: measured[key] for key in stats}, stats)
        self.assertEqual(measured['shadowClusterW1GapTrial'], 37.5)
        self.assertEqual(measured['shadowClusterTail75GapTrial'], 50.)
        stats = measured
        photo = dict(id='sample', iso=3200, camera='Z6')
        report = dict(rows=[dict(base=photo, test=photo, detail=dict(stats, **photo))],
                      settings=[dict(processVersion=v) for v in (18, 19)], reference='Camera Raw')
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'acr-comparison.json').write_text(json.dumps(report))
            for stem, rgb in zip(('acr/pairs/sample-acr', 'pairs/sample-editor', 'trial/pairs/sample-editor'), crops):
                path = root / (stem + '-detail.png')
                path.parent.mkdir(parents=True)
                Image.fromarray(rgb.astype(np.uint8)).save(path)
            out = root / 'scores'
            summary = grain['audit'](root, out)
            self.assertTrue(all((out / f).is_file() for f in ('grain.csv', 'grain-summary.csv')))
            high = {r['metric']: r for r in summary if r['scope'] == 'highISO'}
            self.assertEqual(high['shadowCluster']['GapBase'], 75.)
            self.assertEqual(high['shadowClusterW1']['GapBase'], 0.)
            self.assertEqual(high['shadowClusterW1']['GapTrial'], 37.5)
            self.assertEqual(high['shadowClusterTail75']['GapTrial'], 50.)
            self.assertEqual(high['shadowClusterTail75']['further'], 1)
            Image.fromarray(ref.astype(np.uint8)).save(root / 'trial/pairs/sample-editor-detail.png')
            with self.assertRaisesRegex(ValueError, 'Crop and report disagree'):
                grain['audit'](root, out)

    def test_shadow_grain_energy_share_preserves_fixed_coverage(self):
        ref = self.field(4)
        self.assertNotIn('shadowClusterAcr', acr['transitions'](ref, ref, ref, shadows=True))
        fine, coarse = ref.copy(), ref.copy()
        fine[:16, :64] += self.pattern(1)
        coarse[:16, :64] += 2 * self.pattern(4)
        row = acr['transitions'](ref, fine, coarse, grain=True)
        self.assertEqual(row['shadowFlatTiles'], 4)
        for metric in acr['GRAIN_METRICS']:
            self.assertEqual((row[metric+'Acr'], row[metric+'Base']), (0., 0.))
        self.assertEqual((row['shadowClusterTrial'], row['shadowCoarseShareTrial']), (25., 100.))
        both = fine + coarse - ref
        scaled = acr['transitions'](both, both, both * 3, grain=True)
        self.assertEqual(scaled['shadowCoarseShareTrial'], 80.)
        self.assertEqual(scaled['shadowFlatTiles'], 4)
        missing = acr['transitions'](self.field(3), both, both, grain=True)
        sparse = acr['transitions'](self.field(3), both, both, distribution=True)
        for metric in acr['DISTRIBUTION_METRICS']:
            self.assertIsNone(sparse[metric+'GapBase'])
            self.assertIsNone(sparse[metric+'GapTrial'])
        for metric in acr['GRAIN_METRICS']:
            self.assertEqual(scaled[metric+'GapTrial'], 0.)
            self.assertIsNone(missing[metric+'GapBase'])
            self.assertIsNone(missing[metric+'GapTrial'])
        details = [dict(r, iso=3200, camera='A7IV') for r in (row, scaled, missing)]
        scores = {s['metric']: s for s in acr['shadow_summary'](details) if s['scope'] == 'above1600/A7IV'}
        self.assertEqual(len(scores), 6)
        self.assertEqual(scores['shadowCoarseShare']['valid'], 2)
        self.assertEqual(scores['shadowCoarseShare']['GapTrial'], 50.)
        self.assertEqual(scores['shadowCluster']['further'], 1)

    def test_flattening_a_shadow_texture_is_not_a_noise_improvement(self):
        ref = self.field(4)
        ref[:16, :64] += self.pattern(4) * 10
        for multiplier in (0., .5, 1., 1.5, -1.):
            trial = self.field(4)
            trial[:16, :64] += self.pattern(4) * 10 * multiplier
            row = acr['transitions'](ref, ref, trial, shadows=True)
            self.assertEqual((row['shadowTextureTiles'], row['shadowFlatTiles']), (4, 0))
            self.assertIsNone(row['shadowFineTrial'])
            self.assertAlmostEqual(row['shadowTextureAcr'], 100.)
            self.assertAlmostEqual(row['shadowTextureTrial'], multiplier*100., places=3)
            self.assertAlmostEqual(row['shadowTextureGapTrial'], abs(multiplier-1)*100., places=3)
        # A gain change alone leaves relative gradient amplitude intact.
        row = acr['transitions'](ref, ref, ref*1.25, shadows=True)
        self.assertAlmostEqual(row['shadowTextureGapTrial'], 0., places=3)
        shifted = np.roll(ref, 4, axis=1)
        self.assertEqual(acr['transitions'](ref, shifted, ref, shadows=True)['shadowTextureTiles'], 0)

    def test_shadow_summary_reports_signed_median_and_excludes_missing_scores(self):
        items = []
        for iso, a, b in [(2500, 1., -2.), (6400, 2., 1.), (5000, None, None), (2000, 1., 1.)]:
            row = dict(iso=iso, camera='Z6' if iso < 5000 else 'Z7II')
            for metric in acr['SHADOW_METRICS']:
                for key, value in [('Acr', 0.), ('Base', a), ('Trial', b),
                                   ('GapBase', a), ('GapTrial', abs(b) if b is not None else None)]:
                    row[metric+key] = value
            items.append(row)
        summary = {r['scope']: r for r in acr['shadow_summary'](items)}
        high = summary['highISO']
        self.assertEqual((high['total'], high['valid'], high['closer'], high['further']), (3, 2, 1, 1))
        self.assertEqual((high['Trial'], high['GapTrial']), (-.5, 1.5))
        self.assertIsNone(summary['lowISO']['Trial'])
        self.assertEqual(summary['mediumISO']['same'], 1)
        self.assertEqual(summary['above1600']['valid'], 3)
        self.assertEqual(summary['above1600/Z6']['further'], 1)
        self.assertEqual(summary['above1600/Z7II']['closer'], 1)
        self.assertEqual(summary['above1600/Z7II']['valid'], 1)


class SpatialGrainTests(unittest.TestCase):
    def test_purple_diagnostic_counts_dark_fringe_but_excludes_threshold(self):
        rgb = np.zeros((640, 640, 3), dtype=np.float32)
        rgb[0, :3] = [[140, 29, 151], [80, 30, 100], [80, 25, 75]]
        result = detail(rgb, rgb[..., 1])
        self.assertEqual(result['purple'], 1)
        self.assertEqual(result['pink'], 0)

    def test_rgb16_pool_keeps_edges_endianness_and_low_bits(self):
        for dtype in ('<u2', '>u2'):
            rgb = np.full((5, 7, 3), 32768, dtype=dtype)
            rgb[-1, -1] = [32769, 32767, 65535]
            result = acr['pool_rgb16'](rgb, size=2) * 65535
            np.testing.assert_allclose(result[0, 0], 32768)
            np.testing.assert_allclose(result[1, 1], rgb[2:, 4:].mean(axis=(0, 1)))
            with self.assertRaises(ValueError):
                acr['pool_rgb16'](rgb, size=6)

    def test_external_set_is_disjoint_and_balanced(self):
        from collections import Counter
        original, extra = (json.loads(acr['raw'][key].read_text())['samples']
                           for key in ('MANIFEST', 'EXTRA_MANIFEST'))
        self.assertEqual(Counter(s['model'] for s in extra), {s['model']: 10 for s in original})
        for field in ('id', 'sha256', 'relativePath'):
            self.assertEqual(len({s[field] for s in original + extra}), 104)

    def test_float_resize_preserves_sub_code_color_differences(self):
        source = np.full((192, 192, 3), 100, dtype=np.uint8)
        source[::2, ::2, 0] += 1
        image = Image.fromarray(source)
        rgb = acr['reports']['float_box_rgb'](image)
        np.testing.assert_allclose(rgb[:, :, 0] * 255, 100.25, atol=1e-5)
        np.testing.assert_allclose(rgb[:, :, 1:] * 255, 100., atol=1e-5)
        self.assertGreater(acr['lab'](image, floating=True)[1][0, 0, 0], 0)

    def test_dc_and_tile_boundaries_do_not_create_correlations(self):
        tiles = np.indices((40, 40)).sum(axis=0) % 2
        image = np.kron(tiles, np.ones((16, 16))) * 180
        row = metrics(image)
        self.assertIsNone(row['corr1'])
        self.assertIsNone(row['corr4'])
        self.assertEqual(row['coarse'], 0)

    def test_checkerboard_has_opposite_neighbors_and_repeats_at_four_pixels(self):
        grid = np.indices((640, 640)).sum(axis=0) % 2
        for image in [grid * 32 + 12, grid * 16 + 67]:
            row = metrics(image)
            self.assertEqual(row['corr1'], -1)
            self.assertEqual(row['corr4'], 1)

    def test_same_reference_mask_for_new_renders(self):
        y, x = np.indices((640, 640))
        guide = np.where(x < 160, 0, 40 * ((x // 4 + y // 4) % 2))
        noise = np.random.default_rng(7).normal(72, 5, guide.shape)
        original = metrics(noise, guide)
        self.assertLess(abs(original['corr1']), 0.03)
        noise[:, 160:] = 0
        changed = metrics(noise, guide)
        for key in ('corr1', 'corr4', 'coarse', 'grain1'):
            self.assertEqual(original[key], changed[key])


if __name__ == '__main__':
    unittest.main()
