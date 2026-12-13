"""Timing and file identity checks for compare-full-size.py."""
from pathlib import Path
import runpy
import unittest


stage_stats = runpy.run_path(str(Path(__file__).with_name('compare-full-size.py')))['stage_stats']


class ExportProfiles(unittest.TestCase):
    def setUp(self):
        self.events = []
        self.photos = {}
        for index in (1, 0, 2):  # Workers may finish out of order.
            us = dict(rawRead=1000, bayer=1200, color=900, bayerDenoise=2100,
                      luma=3000, detail=1400, gpuPrepare=100, gpuRender=300,
                      output=1000 * index)
            self.events.append(dict(index=index, elapsedMs=10 + index, success=True,
                                    profile=dict(cacheHit=False, iso=3200, stagesUs=us, neuralBackend='metal')))
            self.photos[f'{index+1}-RAW-8-round{index+1}.jpg'] = (6000, 4000, 'identical')

    def test_index_and_exclusive_timing(self):
        result = stage_stats(self.events, self.photos)
        repeat = result['samePhoto']['RAW-8']
        self.assertEqual(repeat['roundMs'], [10, 11, 12])
        self.assertEqual(repeat['stageRangeMs']['output'], 2)
        self.assertEqual(result['highIso']['gpuRender']['p95'], 0.3)
        self.assertEqual(result['neuralBackend'], {'metal': 3})

    def test_double_counted_row_encoder(self):
        self.events[0]['profile']['stagesUs']['gpuRender'] += 1000
        with self.assertRaisesRegex(ValueError, 'Inconsistent timing'):
            stage_stats(self.events, self.photos)

    def test_overlap_is_not_an_extra_stage(self):
        for e in self.events:
            e['profile'].update(overlapUs=3000, metalChromaStrips=4, metalLumaStrips=2, rgbFallback=False)
        summary = stage_stats(self.events, self.photos)['pipeline']
        self.assertEqual(summary['overlapMs'], 9)
        self.assertEqual(summary['metalChromaStrips'], 12)
        self.assertEqual(summary['metalLumaPhotos'], 3)
        self.events[0]['decodeMs'] = 1
        with self.assertRaisesRegex(ValueError, 'Invalid overlap'):
            stage_stats(self.events, self.photos)

    def test_detail_gpu_gates_and_input_release_are_not_extra_stages(self):
        for e in self.events:
            e['profile'].update(overlapUs=100, metalChromaStrips=4, metalLumaStrips=2,
                                metalDetailStrips=3, bayerGpuWaitUs=1000, renderGpuWaitUs=200,
                                releasedInputBytes=288000000, gpuProcessorBuilt=e['index'] == 0,
                                rgbFallback=False)
        summary = stage_stats(self.events, self.photos)['pipeline']
        self.assertEqual(summary['metalDetailPhotos'], 3)
        self.assertEqual(summary['gpuProcessorBuilds'], 1)
        self.assertEqual(summary['metalDetailStrips'], 9)
        self.assertEqual(summary['releasedInputPhotos'], 3)
        self.assertEqual(summary['maxReleasedInputBytes'], 288000000)
        self.assertEqual(summary['bayerGpuWaitMs'], 3)
        self.assertEqual(summary['renderGpuWaitMs'], 0.6)
        self.events[0]['profile']['renderGpuWaitUs'] = 301
        with self.assertRaisesRegex(ValueError, 'Invalid renderGpuWaitUs'):
            stage_stats(self.events, self.photos)

    def test_missing_stage(self):
        del self.events[0]['profile']['stagesUs']['gpuPrepare']
        self.events[0]['profile']['stagesUs']['other'] = 100
        with self.assertRaisesRegex(ValueError, 'Missing stages'):
            stage_stats(self.events, self.photos)

    def test_same_photo_must_match(self):
        self.photos['2-RAW-8-round2.jpg'] = (6000, 4000, 'different')
        with self.assertRaisesRegex(ValueError, 'different pixels'):
            stage_stats(self.events, self.photos)


if __name__ == '__main__':
    unittest.main()
