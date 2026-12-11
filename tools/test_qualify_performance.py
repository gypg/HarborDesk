"""Check release-pair selection and .25 suite composition before starting any UI."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import qualify_performance as runner
import qualify_tray_bookmarks
import qualify_portable
from edge_history_legacy_pair import pair


class PerformanceSuiteTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = Path(tmp.name)
        self.new, self.old, self.out = d/'25.exe', d/'24.exe', d/'new-output'
        self.new.write_bytes(b'new'); self.old.write_bytes(b'old')
        self.sha, self.oldsha = runner._sha256(self.new), runner._sha256(self.old)
        proof = d/'proof.json'; proof.write_text(json.dumps({'binary_sha256': self.oldsha}), encoding='utf8')
        self.enterContext(patch.object(runner, 'PREVIOUS_PROOF', proof))

    def test_compose_all_cases_with_explicit_rollback_capabilities(self):
        actual = {}
        def capture(exe, previous, out, cases):
            actual.update(cases)
            return dict(passed=True, exe_sha256=self.sha, previous_sha256=self.oldsha, cases=dict.fromkeys(cases))
        with patch.object(runner, '_read_version', side_effect=['HarborDesk Dock 0.6.0-preview.25',
                 'HarborDesk Dock 0.6.0-preview.24']), patch.object(qualify_tray_bookmarks,'run_cases',capture), \
             patch('preview25_evidence.summarize') as summarize:
            self.assertTrue(runner.suite(self.new, self.old, self.out)['passed'])
        self.assertEqual(set(actual), runner.REQUIRED)
        self.assertEqual(len(actual), 28)
        self.assertIn('--previous-has-appearance', actual['appearance'])
        self.assertEqual(actual['music_lyrics'][-2:], ('--previous-preview', '24'))
        self.assertEqual(actual['edge_history'][-2:], ('--previous-edge-menu', '.24'))
        self.assertIn('--previous-has-wallpaper', actual['wallpaper_panel'])
        self.assertIn('qualify_performance.py', qualify_portable.SUITES)
        summarize.assert_called_once_with(self.sha, self.oldsha, self.out)

    def test_wrong_rollback_bytes_rejected_without_execution(self):
        self.old.write_bytes(b'not the actual .24 release')
        with patch.object(runner, '_read_version') as probe, self.assertRaises(ValueError):
            runner.suite(self.new, self.old, self.out)
        probe.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_wrong_version_does_not_start_suite(self):
        with patch.object(runner, '_read_version', return_value='HarborDesk Dock 0.6.0-preview.23'), \
             patch.object(runner, 'desktop_suite') as native, self.assertRaises(ValueError):
            runner.suite(self.new, self.old, self.out)
        native.assert_not_called()

    def test_old_edge_contracts_still_select_the_correct_adjacent_pair(self):
        for i in (22,23,24):
            version = f'HarborDesk Dock 0.6.0-preview.{i}'
            self.assertEqual(pair(version, i>22), (f'.{i}', f'.{i-1}'))
            with self.assertRaises(ValueError):
                pair(version, i<=22)
        with self.assertRaises(ValueError):
            pair('HarborDesk Dock 0.6.0-preview.25', True)


if __name__ == '__main__':
    unittest.main()
