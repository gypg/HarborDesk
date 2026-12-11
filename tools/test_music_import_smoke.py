"""Regress the Windows CLI selection-count fixture without opening any window."""

import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

import music_import_smoke as smoke


class SelectionLimitTests(unittest.TestCase):
    def test_257_inputs_reach_exact_product_count_error_with_a_deep_profile(self):
        exe = Path('C:/QA 程序/HarborDock.exe')
        profile = Path('C:/' + 'very-long-owned-profile/' * 24)
        result = subprocess.CompletedProcess([], 1, b'', (smoke.SELECTION_ERROR + '\r\n').encode('utf8'))
        with patch.object(smoke.subprocess, 'run', return_value=result) as run:
            proof = smoke.check_selection_limit(exe, profile)
        argv = run.call_args.args[0]
        self.assertEqual(argv[:2], [str(exe), '--music-add'])
        self.assertEqual(len(argv[2:]), 257)
        self.assertLess(proof['command_utf16_units_including_null'], 32767)
        self.assertEqual(proof['input_count'], 257)
        self.assertTrue(proof['exact_product_error'])
        self.assertEqual(run.call_args.kwargs['env']['LOCALAPPDATA'], str(profile))
        self.assertFalse(run.call_args.kwargs.get('shell', False))

    def test_an_invalid_file_error_is_not_count_limit_success(self):
        result = subprocess.CompletedProcess([], 1, b'', '没有可导入的本地音频文件。'.encode('utf8'))
        with patch.object(smoke.subprocess, 'run', return_value=result):
            with self.assertRaisesRegex(AssertionError, 'selection-limit'):
                smoke.check_selection_limit(Path('candidate.exe'), Path('profile'))

    def test_a_successful_product_exit_is_not_a_limit_rejection(self):
        result = subprocess.CompletedProcess([], 0, b'', smoke.SELECTION_ERROR.encode('utf8'))
        with patch.object(smoke.subprocess, 'run', return_value=result), self.assertRaises(AssertionError):
            smoke.check_selection_limit(Path('candidate.exe'), Path('profile'))

    def test_an_os_launch_error_is_not_product_rejection(self):
        with patch.object(smoke.subprocess, 'run', side_effect=OSError(206, 'fixture too long')):
            with self.assertRaises(OSError):
                smoke.check_selection_limit(Path('candidate.exe'), Path('profile'))

    def test_oversized_windows_command_fails_before_createprocess(self):
        with patch.object(smoke.subprocess, 'run') as run:
            with self.assertRaisesRegex(AssertionError, 'command line'):
                smoke.import_audio(Path('candidate.exe'), Path('profile'), ['x' * 17000] * 2, success=False)
        run.assert_not_called()

    def test_utf16_count_includes_quotes_surrogates_and_terminator(self):
        argv = ['C:/QA 程序/HarborDock.exe', '--music-add', 'C:/图片/音符 🎵.wav']
        expected = len(subprocess.list2cmdline(argv).encode('utf-16-le')) // 2 + 1
        self.assertEqual(smoke.command_utf16_units(argv), expected)
        self.assertGreater(expected, len(subprocess.list2cmdline(argv)) + 1)

    def test_real_unicode_paths_remain_distinct_argv(self):
        argv = ['C:/目录 A/同 名.wav', 'C:/目录 B/同 名.wav']
        result = subprocess.CompletedProcess([], 0, '新增 2 首。'.encode('utf8'), b'')
        with patch.object(smoke.subprocess, 'run', return_value=result) as run:
            self.assertEqual(smoke.import_audio(Path('candidate.exe'), Path('profile'), argv), '新增 2 首。')
        self.assertEqual(run.call_args.args[0][2:], argv)
        self.assertFalse(run.call_args.kwargs.get('shell', False))


if __name__ == '__main__':
    unittest.main()
