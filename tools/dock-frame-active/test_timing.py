from __future__ import annotations
import copy
import unittest
import timing
from test_correlation import fixture


def sampled_fixture():
    ss, ws, custody = fixture()
    ws[0].update(timing_schema=1, callback_snapshot_is_frame_binding=False)
    callbacks = []
    for frame in [r for r in ws if r['kind'] == 'frame']:
        i = frame['index']
        receive = 400_000 + 1000 * i
        frame['receive_qpc'] = receive
        entry = receive - 60
        callback = dict(kind='frame_arrived', sequence=i, entry_qpc=entry,
                        signal_begin_qpc=entry + 1, exit_qpc=entry + 2, thread_id=1234, signal_ok=True)
        callbacks.append(callback)
        snapshot = dict(sequence=i, entry_qpc=entry, exit_qpc=entry + 2)
        t = dict(schema=1, wait_begin_qpc=receive - 100, wait_end_qpc=receive - 55, wait_result=0,
                 retrieve_begin_qpc=receive - 50, retrieve_end_qpc=receive - 45,
                 stamp_begin_qpc=receive - 44, stamp_end_qpc=receive - 43,
                 gpu_read_begin_qpc=receive - 42, gpu_read_end_qpc=receive - 10,
                 latest_completed_callback_before=snapshot,
                 latest_completed_callback_after=copy.deepcopy(snapshot),
                 callback_snapshot_is_frame_binding=False,
                 dwm=dict(begin_qpc=receive + 1, end_qpc=receive + 10, hresult='0x00000000',
                          qpc_vblank=receive - 5, qpc_compose=receive - 10,
                          qpc_refresh_period=166_667, refresh_count=i), crops=[])
        for label, start in (('dynamic', receive - 40), ('static', receive - 30)):
            t['crops'].append(dict(label=label, **{k: start + j for j, k in enumerate(timing.CROP_CLOCKS)}))
        frame['timing'] = t
    ws[-2:-2] = callbacks + [dict(kind='timing_summary', schema=1, callbacks_completed=37,
                                  callback_records_dropped=0, callback_record_errors=0,
                                  qpc_frequency_at_close=10_000_000)]
    return ss, ws, custody


class TimingTests(unittest.TestCase):
    def setUp(self):
        self.ss, self.ws, self.custody = sampled_fixture()

    def calc(self):
        return timing.analyze(self.ss, self.ws, self.custody)

    def first(self):
        return next(r for r in self.ws if r['kind'] == 'frame')

    def summary(self):
        return next(r for r in self.ws if r['kind'] == 'timing_summary')

    def test_complete_boundaries(self):
        r = self.calc()
        self.assertTrue(r['measured'])
        self.assertEqual(r['complete_gpu_readbacks'], 37)
        self.assertEqual(r['callbacks_completed'], 37)

    def test_first_observation_only_for_unique_tokens(self):
        r = self.calc()
        self.assertEqual(len(r['first_unique_observations']), 34)
        self.assertEqual(r['first_unique_observations'][0]['frame_index'], 1)
        self.assertNotIn(29, [x['attempt'] for x in r['first_unique_observations']])
        self.assertEqual(r['post_initial_token_cpu_readback_delay_ms']['count'], 33)
        self.assertEqual(r['initial_token_observation']['attempt'], 1)

    def test_legacy_evidence_remains_missing_not_fabricated(self):
        ss, ws, custody = fixture()
        r = timing.analyze(ss, ws, custody)
        self.assertEqual(r['status'], 'MISSING_QPC_BOUNDARIES')
        self.assertFalse(r['measured'])
        self.assertTrue(r['content_correlation_passed'])

    def test_ahead_timestamp_is_kept_without_offset(self):
        for f in [r for r in self.ws if r['kind'] == 'frame']:
            f['wgc_time_100ns'] = f['receive_qpc'] + 1000
        r = self.calc()
        self.assertTrue(r['measured'])
        self.assertEqual(r['raw_wgc_after_retrieval_frames'], 37)
        self.assertFalse(r['fixed_clock_offset_applied'])

    def test_frequency_conversion_is_rational(self):
        self.assertEqual(timing.raw_delta_ms(20_000_000, 30_000_000, 20_000_000), 500)

    def test_callback_snapshot_cannot_be_frame_identity(self):
        self.first()['timing']['callback_snapshot_is_frame_binding'] = True
        with self.assertRaisesRegex(ValueError, 'must_not_bind'):
            self.calc()

    def test_header_cannot_bind_callback_to_frame(self):
        self.ws[0]['callback_snapshot_is_frame_binding'] = True
        with self.assertRaisesRegex(ValueError, 'timing_header'):
            self.calc()

    def test_missing_frame_boundary_rejected(self):
        del self.first()['timing']['retrieve_begin_qpc']
        with self.assertRaisesRegex(ValueError, 'boundary_clock'):
            self.calc()

    def test_readback_before_retrieval_rejected(self):
        self.first()['timing']['gpu_read_begin_qpc'] = 1
        with self.assertRaisesRegex(ValueError, 'boundary_clock'):
            self.calc()

    def test_reversed_map_boundary_rejected(self):
        self.first()['timing']['crops'][0]['map_end_qpc'] = 1
        with self.assertRaisesRegex(ValueError, 'crop_boundary'):
            self.calc()

    def test_crop_escaping_readback_rejected(self):
        self.first()['timing']['crops'][1]['unmap_end_qpc'] += 100
        with self.assertRaisesRegex(ValueError, 'outside_readback'):
            self.calc()

    def test_missing_crop_rejected(self):
        self.first()['timing']['crops'].pop()
        with self.assertRaisesRegex(ValueError, 'two_marker_crop'):
            self.calc()

    def test_callback_snapshot_must_match_raw_callback(self):
        self.first()['timing']['latest_completed_callback_before']['entry_qpc'] -= 1
        with self.assertRaisesRegex(ValueError, 'record_mismatch'):
            self.calc()

    def test_callback_from_future_rejected(self):
        c = next(r for r in self.ws if r['kind'] == 'frame_arrived')
        c.update(entry_qpc=500_000, signal_begin_qpc=500_001, exit_qpc=500_002)
        for key in ('latest_completed_callback_before', 'latest_completed_callback_after'):
            self.first()['timing'][key].update(entry_qpc=c['entry_qpc'], exit_qpc=c['exit_qpc'])
        with self.assertRaisesRegex(ValueError, 'from_future'):
            self.calc()

    def test_changed_frequency_at_close_rejected(self):
        self.summary()['qpc_frequency_at_close'] = 20_000_000
        with self.assertRaisesRegex(ValueError, 'frequency_at_close'):
            self.calc()

    def test_forged_callback_count_cannot_pass(self):
        self.summary()['callbacks_completed'] += 1
        self.assertFalse(self.calc()['measured'])

    def test_callback_drop_cannot_pass(self):
        self.summary()['callback_records_dropped'] = 1
        self.assertFalse(self.calc()['measured'])

    def test_callback_error_cannot_pass(self):
        self.summary()['callback_record_errors'] = 1
        self.assertFalse(self.calc()['measured'])

    def test_dwm_failure_is_recorded_without_replacing_qpc(self):
        self.first()['timing']['dwm']['hresult'] = '0x80004005'
        r = self.calc()
        self.assertTrue(r['measured'])
        self.assertEqual(r['dwm_status_counts']['0x80004005'], 1)

    def test_dwm_sample_before_readback_rejected(self):
        self.first()['timing']['dwm']['begin_qpc'] = 1
        with self.assertRaisesRegex(ValueError, 'dwm_query_clock'):
            self.calc()

    def test_old_content_failure_remains_failure(self):
        self.first()['nonce'] = 1
        self.assertFalse(self.calc()['measured'])

    def test_cleanup_failure_remains_failure(self):
        self.custody['cleanup']['passed'] = False
        self.assertFalse(self.calc()['measured'])


if __name__ == '__main__':
    unittest.main()
