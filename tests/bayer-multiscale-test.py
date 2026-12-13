"""Small deterministic checks for V20 training features and ACR paired metrics."""
from pathlib import Path
import runpy
import unittest

import numpy as np

scripts = Path(__file__).resolve().parents[1] / 'scripts'
net = runpy.run_path(str(scripts / 'train-bayer-multiscale.py'))
review = runpy.run_path(str(scripts / 'four-camera-review.py'))


class TestNetwork(unittest.TestCase):
    def test_features_use_the_central_phase_and_eight_disjoint_outer_means(self):
        patch = np.arange(81, dtype=float).reshape(1, -1) * .01
        x, scale = net['features'](patch, .5, .05)
        np.testing.assert_allclose(scale, [[.5]])
        self.assertEqual(x.shape, (1, 32))
        np.testing.assert_allclose(x[0, 24:], np.array([-30, -27, -24, -3, 3, 24, 27, 30]) * .02)
        # The corner site affects just the average of the top-left region.
        patch[0, 0] += .45
        y, _ = net['features'](patch, .5, .05)
        expected = np.zeros_like(y)
        expected[0, 24] = .1
        np.testing.assert_allclose(y-x, expected, atol=1e-7)

    def test_checkpoint_and_zero_residual(self):
        weights = net['load'](net['CHECKPOINT'].with_name('v20.json'), 32)
        x, _ = net['features'](np.full((1, 81), .125), .001, .000002)
        np.testing.assert_array_equal(net['LEGACY']['forward'](x, weights)[0], [[0.]])
        with self.assertRaises(ValueError):
            net['load'](net['CHECKPOINT'], 32)

    def test_correlated_stress_uses_the_same_targets_and_seeds(self):
        def generate(corr):
            return net['examples'](np.random.default_rng(50), 128, corr)
        a, b = generate(0.), generate(.35)
        np.testing.assert_array_equal(a[2], b[2])
        self.assertGreater(np.abs(a[0] - b[0]).mean(), .01)
        self.assertTrue(np.isfinite(b[1]).all())


class TestPairs(unittest.TestCase):
    def test_medians_can_hide_regressions(self):
        rows = [dict(base=dict(id=str(i), midEV=a), test=dict(midEV=b))
                for i, (a, b) in enumerate([(0., -.5), (-1., 2.), (8., -1.), (None, None)])]
        s = review['summarize'](rows, 'midEV')
        self.assertEqual(s['medianBase'], s['medianTrial'])
        self.assertEqual((s['closer'], s['further'], s['missing']), (1, 2, 1))
        self.assertEqual(s['pairedMedian'], .5)
        self.assertEqual(s['worstId'], '1')
        self.assertAlmostEqual(s['p90Base'], 6.6)

    def test_missing_and_unpaired(self):
        row = dict(base=dict(id='example'), detail=dict(shadowTextureGapBase=None, shadowTextureGapTrial=None))
        self.assertIsNone(review['summarize']([row], 'shadowTexture')['pairedMedian'])
        for invalid in (0., float('nan'), -1.):
            row['detail']['shadowTextureGapTrial'] = invalid
            with self.assertRaises(ValueError):
                review['summarize']([row], 'shadowTexture')


if __name__ == '__main__':
    unittest.main()
