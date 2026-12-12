"""Synthetic checks for the fixed-mask spatial grain metrics in Camera Raw comparisons."""
from pathlib import Path
import runpy
import unittest

import numpy as np


detail = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'scripts' / 'four-camera-acr.py'))['detail']


def metrics(y, guide=None):
    return detail(np.repeat(y[..., None], 3, axis=2).astype(np.float32), y if guide is None else guide)


class SpatialGrainTests(unittest.TestCase):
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
