"""Offline checks for scripts/raw-colorchecker.py. No reference photos required."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

import numpy as np
from PIL import Image, ImageCms

checker = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts/raw-colorchecker.py'))


fitter = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts/fit-dual-illuminant.py'))


class DualIlluminantTests(unittest.TestCase):
    def setUp(self):
        self.linear = np.random.default_rng(64).uniform(.01, .4, (24, 3))
        self.linear[-6:] = np.array([.7, .4, .21, .12, .055, .018])[:, None]
        self.srgb = fitter['basic'](self.linear)
        self.target = checker['lab_d50'](fitter['basic'](self.linear * 2**.35))
        self.good = np.ones(24, dtype=bool)

    def test_separate_exposure_and_exclude_holdout(self):
        np.testing.assert_allclose(fitter['invert_basic'](self.srgb), self.linear, atol=2e-6)
        self.target[12:18] += 30
        ev, residual = fitter['fit'](self.srgb, self.target, self.good)
        self.assertAlmostEqual(ev, -1.15)
        np.testing.assert_allclose(residual, 0., atol=1e-5)

    def test_fit_recovers_chroma_without_using_clipped_patch(self):
        self.good[1] = False
        aligned = self.linear * 2**.35
        expected = aligned.copy()
        expected[:, 0] += .08*(aligned[:, 0]-aligned[:, 1])
        target = checker['lab_d50'](fitter['basic'](expected))
        target[1] += 50
        _, residual = fitter['fit'](self.srgb, target, self.good)
        self.assertGreater(residual[0, 0], .035)
        self.assertLess(residual[0, 0], .09)

    def test_bad_exposure_or_unsupported_colors_fail(self):
        for indices in ([21], [0, 1, 2, 3, 4]):
            good = self.good.copy()
            good[indices] = False
            with self.assertRaises(ValueError):
                fitter['fit'](self.srgb, self.target, good)
        self.srgb[:12] = .5
        with self.assertRaises(ValueError):
            fitter['fit'](self.srgb, self.target, self.good)


class ColorCheckerTests(unittest.TestCase):
    def test_dcp_study_preserves_archived_versions_and_rejects_mixed_runs(self):
        study = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts/dcp-colorchecker.py'))
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            tiff = out / 'chosen.tiff'
            tiff.write_bytes(b'reference')
            identity = dict(source='raw', binarySha256='binary', dcp='dcp')
            attempt = dict(source='example.ARW', mode='style', step=0, EV=-1.,
                           exposure=-.8, grayDeltaL=0., sha256=study['digest'](tiff))
            receipt = dict(**identity, attempts=[attempt], output=attempt['sha256'], selected=0,
                           profile='camera.dcp')
            for version in range(15, 26):
                attempt['exposure'] = -1. if version >= 21 else -.8
                if version >= 16:
                    receipt['processVersion'] = version
                (out / 'receipt.json').write_text(json.dumps(receipt))
                settings = study['recipe']('style', receipt['profile'], -1., version)
                (out / '0.json').write_text(json.dumps(settings))
                for test in range(15, 26):
                    args = (out, dict(**identity, processVersion=test), 'example.ARW', 'style', -1.)
                    if test == version:
                        self.assertEqual(study['verify_case'](*args)[1], attempt)
                    else:
                        with self.assertRaises(ValueError):
                            study['verify_case'](*args)

    def test_d50_black_white_red(self):
        actual = checker['lab_d50'](np.array([[0., 0., 0.], [1., 1., 1.], [1., 0., 0.]]))
        np.testing.assert_allclose(actual, [[0, 0, 0], [100, 0, 0], [54.29, 80.81, 69.89]], atol=.02)

    def test_reference_order_and_decimal_separator(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'example.txt'
            path.write_text(''.join(f'{col}{row} {row},5 0 -{c}\n'
                                    for c, col in enumerate('ABCDEF') for row in range(1, 5)))
            data = checker['reference'](path)
            np.testing.assert_equal(data[6], [2.5, 0., 0.])
            np.testing.assert_equal(data[23], [4.5, 0., -5.])
            with path.open('a') as f:
                f.write('F4 0 0 0\n')
            with self.assertRaises(ValueError):
                checker['reference'](path)

    def test_unadjusted_samples_and_orientation(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'fixture.png'
            gray = np.tile([240, 200, 160, 120, 80, 40], (4, 1))
            rgb = np.repeat(gray[:, :, None], 3, axis=2).astype(np.uint8)
            target = checker['lab_d50'](rgb.reshape(24, 3)/255)
            profile = ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes()
            Image.fromarray(rgb.repeat(32, 0).repeat(32, 1)).save(path, icc_profile=profile)
            corners = np.array([[1/12, .125], [11/12, .125], [11/12, .875], [1/12, .875]])
            rows = checker['measure'](path, corners, target)
            self.assertEqual(len(rows), 24)
            self.assertLess(max(r['dE76'] for r in rows), 1e-6)
            with self.assertRaises(ValueError):
                checker['measure'](path, corners[[1, 0, 3, 2]], target)
            with self.assertRaises(ValueError):
                checker['measure'](path, corners+1, target)


if __name__ == '__main__':
    unittest.main()
