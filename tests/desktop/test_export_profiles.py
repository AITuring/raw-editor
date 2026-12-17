"""Timing and file identity checks for compare-full-size.py."""
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest


comparison = runpy.run_path(str(Path(__file__).with_name('compare-full-size.py')))
stage_stats = comparison['stage_stats']


class ExportRecovery(unittest.TestCase):
    def setUp(self):
        self.events = []
        for indices, total in [(range(10), 50), (range(10, 50), 40), ([48], 1), ([49], 1)]:
            for current, index in enumerate(indices, 1):
                self.events.append(dict(event='progress', current=current, total=total, index=index,
                                        success=total == 1 or index < 48))

    def test_recovery_keeps_original_indices_and_separate_clocks(self):
        lines = [f'UI {i} {e}' for i, e in enumerate(self.events)]
        lines.insert(10, "UI 1.2 {'event': 'offered', 'completed': 10}")
        lines += ["STATS {'ms': 80000}", "LOAD {'seconds': 120, 'cpuSeconds': [105, 108]}"]
        lines.extend(f'IMAGE {i+1:02}-RAW-{i}.jpg (7008, 4672) {i:064x}' for i in range(50))
        with TemporaryDirectory() as folder:
            log = Path(folder) / 'recovered.log'
            log.write_text('\n'.join(lines))
            stats, photos = comparison['parse'](log)
            self.assertEqual(len(photos), 50)
            self.assertEqual(stats['recovery'], dict(completedBeforeRestart=10, retried=2, resumeMs=80000))
            self.assertEqual(stats['load']['cpuSeconds'], [105, 108])
            self.assertNotIn('completionIntervalMs', stats)

    def test_rejects_reexport_of_completed_photo_and_duplicate_retry(self):
        for position, wrong_index in [(10, 9), (-1, 48)]:
            with self.subTest(position=position):
                events = self.events.copy()
                events[position] = dict(events[position], index=wrong_index)
                with self.assertRaisesRegex(ValueError, 'Unexpected resumed selection'):
                    comparison['verify_recovery'](events, 50, 10)

    def test_rejects_missing_or_unsuccessful_retry(self):
        with self.assertRaises(ValueError):
            comparison['verify_recovery'](self.events[:-1], 50, 10)
        self.events[-1]['success'] = False
        with self.assertRaises(ValueError):
            comparison['verify_recovery'](self.events, 50, 10)

    def test_nearest_rank_p95_for_fifty_completions(self):
        self.assertEqual(comparison['distribution'](range(1, 51))['p95'], 48)


class ExportProfiles(unittest.TestCase):
    def test_mask_control_requires_decoded_pixels_to_change(self):
        def write_log(path, file_hash, pixel_hash):
            path.write_text(
                "UI 1 {'event': 'progress', 'total': 1, 'current': 1}\n"
                "STATS {'ms': 1000}\n"
                f"IMAGE 1-a.jpg (32, 16) {file_hash:064x}\n"
                f"RGB 1-a.jpg {pixel_hash:064x}\n")

        with TemporaryDirectory() as folder:
            control, active = [Path(folder) / name for name in ('control', 'active')]
            write_log(control, 1, 2)
            write_log(active, 3, 2)
            with self.assertRaisesRegex(ValueError, 'No pixel change'):
                comparison['different_pixels'](control, active)
            write_log(active, 3, 4)
            self.assertEqual(comparison['different_pixels'](control, active), 1)
            active.write_text(active.read_text().replace('RGB 1-a', 'RGB 2-b'))
            with self.assertRaisesRegex(ValueError, 'Incomplete RGB'):
                comparison['different_pixels'](control, active)

    def test_rss_windows_keep_restart_and_failed_attempts_separate(self):
        windows = [
            dict(phase=phase, event=event, peakBytes=peak, lastBytes=peak-2, beforeEventMs=5, index=index)
            for phase, event, peak, index in [('interrupt', 'progress', 50, 0),
                                               ('resume', 'boot', 75, None),
                                               ('resume', 'progress', 60, 1),
                                               ('resume', 'progress', 30, 1)]
        ]
        events = [dict(index=i, success=ok, profile=dict(releasedInputBytes=amount))
                  for i, ok, amount in [(0, True, 12), (1, False, 0), (1, True, 16)]]
        summary = comparison['resident_stats'](windows, events)
        self.assertEqual(summary['interrupt']['peakBytes'], 50)
        self.assertEqual(summary['resume']['nextEvent'], 'boot')
        self.assertEqual(summary['resume']['releasedInputs'], 1)
        self.assertEqual(summary['resume']['beforeCompletionBytes']['max'], 28)
        with self.assertRaisesRegex(ValueError, 'RSS windows'):
            comparison['resident_stats'](windows[:-1], events)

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
