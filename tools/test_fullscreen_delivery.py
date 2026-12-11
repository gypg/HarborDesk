"""Release proofs must distinguish observing the seven stages from a clean exit."""
from copy import deepcopy
import unittest

from record_native_candidate import edge_fullscreen_record


SAVED = 'saved edge preference, no arguments'
FLAG = '--edge-dock'
SHA = 'a' * 64


def report(source=SAVED):
    stages = [dict(stage=name, dock_visible=name != 'fullscreen_hidden') for name in (
        'ready', 'fullscreen_hidden', 'ordinary_restored', 'ordinary_maximized_visible',
        'edge_mode_left', 'fullscreen_after_unhook', 'ordinary_after_unhook')]
    return dict(result='PASS', build=dict(sha256=SHA), startup_mode_source=source,
                stages=stages, shell_visibility_unchanged=True, taskbar_state_unchanged=True,
                original_foreground_hwnd_restored=True, input_desktop_name_restored=True,
                saved_mode_file_preserved=True, test_desktop_activated=True, isolated_localappdata_removed=True,
                captured_input_desktop_name_stable=True, worker_exit_code=0, worker_forced_termination=False,
                worker_report=dict(result='PASS', stages=deepcopy(stages),
                                   progress=[dict(phase='fixture_unregister_complete')]),
                dock_shutdown=dict(wm_close_posted=True, forced=False, normal_exit=True, exit_code=0))


class FullscreenDelivery(unittest.TestCase):
    def test_both_inputs_produce_path_free_shutdown_evidence(self):
        for source in (SAVED, FLAG):
            result = edge_fullscreen_record(report(source), SHA, source, require_shutdown=True)
            self.assertEqual(result['startup_mode_source'], source)
            self.assertTrue(result['dock_closed_normally'] and result['worker_exited_normally'])
            self.assertNotIn('worker_report', result)
            self.assertEqual('saved_mode_file_preserved' in result, source == SAVED)

    def test_all_seven_stages_do_not_excuse_cleanup_failures(self):
        for changes in ({'result': 'FAIL'}, {'worker_exit_code': False}, {'worker_forced_termination': True},
                        {'dock_shutdown': dict(wm_close_posted=True, forced=True, normal_exit=True, exit_code=0)},
                        {'dock_shutdown': dict(wm_close_posted=False, forced=False, normal_exit=True, exit_code=0)},
                        {'isolated_localappdata_removed': False}, {'test_desktop_activated': False},
                        {'captured_input_desktop_name_stable': False}, {'cleanup_errors': ['failed']},
                        {'original_foreground_hwnd_restored': False}, {'saved_mode_file_preserved': False}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                edge_fullscreen_record({**report(), **changes}, SHA, SAVED, require_shutdown=True)

    def test_fixture_must_reach_normal_teardown(self):
        for changes in ({'stages': []}, {'progress': []}, {'progress': [dict(phase='assertions_complete')]},
                        {'result': 'RUNNING'}):
            sample = report(); sample['worker_report'].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                edge_fullscreen_record(sample, SHA, SAVED, require_shutdown=True)

    def test_receipts_from_other_exe_mode_or_wrong_visibility_fail(self):
        for source, sha in ((FLAG, SHA), (SAVED, 'b' * 64)):
            with self.assertRaises(ValueError):
                edge_fullscreen_record(report(), sha, source, require_shutdown=True)
        for value in (True, 0, None):
            sample = report(); sample['stages'][1]['dock_visible'] = value
            with self.assertRaises(ValueError):
                edge_fullscreen_record(sample, SHA, SAVED, require_shutdown=True)

    def test_historical_report_keeps_its_original_output(self):
        sample = report(); del sample['dock_shutdown'], sample['worker_exit_code']
        self.assertNotIn('dock_closed_normally', edge_fullscreen_record(sample, SHA, SAVED))
        with self.assertRaises(ValueError):
            edge_fullscreen_record(sample, SHA, SAVED, require_shutdown=True)


if __name__ == '__main__':
    unittest.main()
