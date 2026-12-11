"""Offline pair/receipt tests. Run with python -B -X utf8 tools/test_music_lyrics_pairs.py."""

import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import music_lyrics_ui_smoke as smoke


def token(number, release='0.6.0'):
    return f'{release}-preview.{number}'


class PairContracts(unittest.TestCase):
    def test_both_original_defaults_stay_strict(self):
        self.assertEqual(smoke.validate_versions(token(23), token(22)), (23, 22))
        self.assertEqual(smoke.validate_versions(token(24), token(23), previous_has_lyrics=True), (24, 23))
        for candidate, previous, lyrics in ((24, 23, False), (25, 24, True), (24, 22, False),
                                             (25, 23, True), (23, 22, True)):
            with self.subTest(candidate=candidate, previous=previous, lyrics=lyrics):
                with self.assertRaises(AssertionError):
                    smoke.validate_versions(token(candidate), token(previous), previous_has_lyrics=lyrics)

    def test_explicit_pair_and_later_adjacent_lyrics_versions(self):
        for previous in (23, 24, 25, 26, 99, 100):
            with self.subTest(previous=previous):
                self.assertEqual(smoke.validate_versions(token(previous + 1), token(previous),
                                                         previous_has_lyrics=True, previous_preview=previous),
                                 (previous + 1, previous))
        self.assertEqual(smoke.validate_versions(token(23), token(22), previous_preview=22), (23, 22))

    def test_explicit_contract_rejects_skips_reversal_and_wrong_actual_pair(self):
        for current, old in ((25, 23), (26, 24), (24, 25), (24, 24), (26, 25), (24, 23), (25, 25)):
            with self.subTest(current=current, old=old), self.assertRaises(AssertionError):
                smoke.validate_versions(token(current), token(old), previous_has_lyrics=True, previous_preview=24)

    def test_release_line_and_version_token_must_match(self):
        for current, old in ((token(25, '0.6.1'), token(24)), (token(25), token(24, '0.7.0')),
                             ('HarborDesk Dock ' + token(25), token(24)), (token(25) + '\n', token(24)),
                             ('0.6.0-preview.25-extra', token(24)), (token(25), '0.6.0-preview.x')):
            with self.subTest(current=current, old=old), self.assertRaises(AssertionError):
                smoke.validate_versions(current, old, previous_has_lyrics=True, previous_preview=24)

    def test_feature_declaration_and_preview_number_are_consistent(self):
        for number, lyrics in ((24, False), (23, False), (22, True), (21, False), (0, True),
                                (-1, True), (True, True), (24.0, True), ('24', True)):
            with self.subTest(number=number, lyrics=lyrics), self.assertRaises(AssertionError):
                smoke.previous_preview_number(previous_has_lyrics=lyrics, previous_preview=number)

    def test_cli_preserves_unicode_space_paths_and_passes_explicit_contract(self):
        argv = ['解压 桌面/25/HarborDock.exe', '--previous', '实际回退 目录/24/HarborDock.exe',
                '--previous-has-lyrics', '--previous-preview', '24']
        parsed = smoke.parse_args(argv)
        self.assertEqual((parsed.exe, parsed.previous), (Path(argv[0]), Path(argv[2])))
        self.assertEqual(parsed.previous_preview, 24)
        output = io.StringIO()
        with patch.object(smoke, 'check', return_value={'ok': True}) as check, contextlib.redirect_stdout(output):
            self.assertEqual(smoke.main(argv), 0)
        self.assertEqual(json.loads(output.getvalue()), {'ok': True})
        self.assertTrue(check.call_args.kwargs['previous_has_lyrics'])
        self.assertEqual(check.call_args.kwargs['previous_preview'], 24)
        for flags, lyrics in (([], False), (['--previous-has-lyrics'], True)):
            parsed = smoke.parse_args(['new.exe', '--previous', 'old.exe', *flags])
            self.assertIsNone(parsed.previous_preview)
            self.assertEqual(parsed.previous_has_lyrics, lyrics)

    def test_invalid_cli_does_not_probe_or_launch_anything(self):
        for flags in (['--previous-preview', '24'], ['--previous-preview', '23'],
                      ['--previous-has-lyrics', '--previous-preview', '22'],
                      ['--previous-preview', '21'], ['--previous-preview', '-1'],
                      ['--previous-preview', '24.0'], ['--previous-preview', 'N']):
            with self.subTest(flags=flags), patch.object(smoke, 'check') as check:
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    smoke.main(['new.exe', '--previous', 'old.exe', *flags])
                self.assertEqual(error.exception.code, 2)
                check.assert_not_called()

    def test_version_probe_uses_separate_argv_and_only_returns_token(self):
        exe = Path('解压 桌面') / '25' / 'HarborDock.exe'
        env = {'LOCALAPPDATA': '隔离 profile'}
        result = subprocess.CompletedProcess([], 0, ('\ufeffHarborDesk Dock ' + token(25) + '\r\n').encode('utf-8'), b'')
        with patch.object(smoke.subprocess, 'run', return_value=result) as run:
            self.assertEqual(smoke.version(exe, env), token(25))
        self.assertEqual(run.call_args.args, ([str(exe), '--version'],))
        self.assertIs(run.call_args.kwargs['env'], env)
        self.assertFalse(run.call_args.kwargs.get('shell', False))

    def test_version_probe_rejects_failed_exit_noise_and_wrong_response(self):
        for code, text in ((1, 'HarborDesk Dock ' + token(25)), (0, token(25)),
                            (0, 'noise\nHarborDesk Dock ' + token(25)), (0, 'HarborDesk Dock ' + token(25) + '\nextra')):
            result = subprocess.CompletedProcess([], code, text.encode('utf-8'), b'')
            with self.subTest(code=code, text=text), patch.object(smoke.subprocess, 'run', return_value=result):
                with self.assertRaises(AssertionError):
                    smoke.version(Path('new.exe'))


class PreviousUi:
    """Model only the rollback HWNDs; all profile/media checks use actual temp files."""

    def __init__(self, case, *, previous=24, fault=None):
        self.case, self.previous, self.fault = case, previous, fault
        self.opened = self.created = self.shown = False
        self.runs = 0

    def import_audio(self, exe, local, paths):
        self.sidecar = local / smoke.QUEUE
        self.paths = paths
        self.sidecar.parent.mkdir(parents=True)
        self.data = {'version': 1, 'tracks': [{'id': str(i), 'path': str(path)} for i, path in enumerate(paths)],
                     'cursor': '0'}
        self.sidecar.write_text(json.dumps(self.data), encoding='utf-8')

    def run_dock(self, exe, local, exercise):
        self.runs += 1
        if self.runs == 1:
            # The candidate's independently covered playback ends on track 2.
            self.case.assertEqual(exe, self.case.candidate)
            self.data['cursor'] = '1'
            self.sidecar.write_text(json.dumps(self.data), encoding='utf-8')
        elif self.runs == 2:
            self.case.assertEqual(exe, self.case.previous)
            exercise(10, 20)
        else:
            self.case.assertEqual(exe, self.case.candidate)

    @contextlib.contextmanager
    def from_menu(self, dock, desk, menu, cls):
        self.opened = True
        try:
            yield 100, 300
        finally:
            self.opened = self.shown = False

    def message(self, hwnd, code):
        if code == smoke.LB_GETCOUNT:
            return 2
        if code == smoke.LB_GETCURSEL:
            return 0 if self.fault == 'cursor' else 1
        raise AssertionError('unexpected model message')

    def caption(self, hwnd):
        return {smoke.LYRICS_BUTTON: '其他按钮' if self.fault == 'label' else '桌面歌词',
                smoke.NOW_PLAYING: '暂无播放', smoke.CURRENT: '请先播放曲目',
                smoke.NEXT_LINE: '—', smoke.LYRICS_STATUS: '当前曲目没有歌词'}[hwnd]

    def click(self, hwnd):
        self.case.assertEqual(hwnd, smoke.LYRICS_BUTTON)
        self.created = self.shown = True
        if self.fault == 'queue':
            self.sidecar.write_bytes(self.sidecar.read_bytes() + b' ')
        if self.fault == 'media':
            self.paths[0].write_bytes(b'changed owned media')

    def lyrics_windows(self, desk, pid, *, include_hidden=False):
        if self.opened and self.created and (self.shown or include_hidden):
            return [200, 201] if self.fault == 'duplicate' else [200]
        return []

    def is_window(self, hwnd):
        return self.opened or (self.fault == 'orphan_child' and hwnd == smoke.NEXT_LINE)

    def key(self, hwnd, vk):
        self.case.assertEqual((hwnd, vk), (200, 0x1B))
        self.shown = False

    @staticmethod
    def until(fn):
        result = fn()
        smoke.require(result, 'rollback UI did not reach the required state')
        return result

    def patches(self):
        return patch.multiple(smoke, version=lambda exe, env: token(self.previous + (exe == self.case.candidate)),
                              import_audio=self.import_audio, run_dock=self.run_dock, from_menu=self.from_menu,
                              control=lambda hwnd, ident: ident, message=self.message, caption=self.caption,
                              GET_CHILD=lambda hwnd, ident: 0 if self.previous == 22 or self.fault == 'button' else ident,
                              GET_WINDOW=lambda hwnd, kind: 101 if self.fault == 'owner' else 100,
                              click=self.click, key=self.key, until=self.until, visible=lambda hwnd: self.shown,
                              IS_WINDOW=self.is_window, lyrics_windows=self.lyrics_windows)


class EvidenceAndUiGuards(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='lyrics-pair-unit-')
        self.addCleanup(self.temporary.cleanup)
        root = Path(self.temporary.name)
        self.candidate = root / '开发件 目录' / 'HarborDock.exe'
        self.previous = root / '真实回退 目录' / 'HarborDock.exe'
        for path, data in ((self.candidate, b'candidate fixture'), (self.previous, b'previous fixture')):
            path.parent.mkdir()
            path.write_bytes(data)

    def test_same_hash_rejected_before_version_probe(self):
        self.previous.write_bytes(self.candidate.read_bytes())
        with patch.object(smoke, 'version') as version, patch.object(smoke, 'run_dock') as run:
            with self.assertRaisesRegex(AssertionError, 'equals previous'):
                smoke.check(self.candidate, self.previous, previous_has_lyrics=True, previous_preview=24)
        version.assert_not_called()
        run.assert_not_called()

    def test_invalid_pair_rejected_before_media_import_or_ui(self):
        original_environment = dict(os.environ)
        for current, old in ((token(25), token(23)), (token(26), token(24)),
                             (token(25, '0.7.0'), token(24))):
            progress = {}
            with self.subTest(current=current, old=old), patch.object(smoke, 'version', side_effect=[current, old]):
                with patch.object(smoke, 'silence') as fixture, patch.object(smoke, 'import_audio') as imported:
                    with patch.object(smoke, 'run_dock') as run, self.assertRaises(AssertionError):
                        smoke.check(self.candidate, self.previous, previous_has_lyrics=True,
                                    previous_preview=24, progress=progress)
                fixture.assert_not_called()
                imported.assert_not_called()
                run.assert_not_called()
                self.assertEqual(progress['stage'], 'versions')
        self.assertEqual(dict(os.environ), original_environment)

    def test_explicit_pair_records_generic_observed_checks_and_actual_hashes(self):
        native = PreviousUi(self)
        with native.patches():
            proof = smoke.check(self.candidate, self.previous, previous_has_lyrics=True, previous_preview=24)
        self.assertTrue(proof['ok'])
        self.assertEqual(native.runs, 3)
        self.assertEqual((proof['candidate_version'], proof['previous_version']), (token(25), token(24)))
        self.assertEqual(proof['exe_sha256'], smoke.digest(self.candidate))
        self.assertEqual(proof['previous_sha256'], smoke.digest(self.previous))
        for key in ('adjacent_versions', 'previous_restored_cursor', 'previous_5813_present',
                    'previous_empty_lyrics_open', 'previous_lyrics_owner_is_music_panel',
                    'previous_lyrics_escape_kept_music_alive', 'previous_lyrics_reopen_reused_window',
                    'previous_owner_shutdown_destroyed_lyrics', 'previous_owner_destroyed_lyrics_controls',
                    'previous_exit_preserved_queue_bytes_and_metadata', 'previous_exit_preserved_original_media_and_lrc'):
            self.assertIs(proof[key], True, key)
        self.assertFalse(any(key.startswith(('previous_22_', 'previous_23_', 'preview23_')) for key in proof))
        self.assertNotIn(str(self.temporary.name), json.dumps(proof, ensure_ascii=False))

    def test_original_default_receipts_are_retained(self):
        for previous in (22, 23):
            with self.subTest(previous=previous):
                native = PreviousUi(self, previous=previous)
                with native.patches():
                    proof = smoke.check(self.candidate, self.previous, previous_has_lyrics=previous == 23)
                self.assertIs(proof['previous_22_restored_cursor'], True)
                if previous == 22:
                    self.assertIs(proof['previous_22_5813_absent'], True)
                    self.assertNotIn('previous_23_5813_present', proof)
                else:
                    for key in ('previous_23_5813_present', 'previous_23_empty_lyrics_open',
                                'previous_23_exit_preserved_queue_bytes_and_metadata',
                                'previous_23_exit_preserved_original_media_and_lrc', 'preview23_lyrics_empty_state',
                                'preview23_owner_shutdown_destroyed_lyrics', 'preview23_lyrics_exit_preserved_queue',
                                'preview23_lyrics_exit_preserved_original_files'):
                        self.assertIs(proof[key], True, key)

    def test_previous_controls_lifecycle_cursor_and_file_changes_cannot_pass(self):
        for fault, reason in (('button', 'missing native lyrics control'), ('label', 'wrong label'),
                              ('owner', 'owner is not'), ('cursor', 'restore the last cursor'),
                              ('duplicate', 'duplicated'), ('orphan_child', 'controls survived'),
                              ('queue', 'queue bytes or metadata'), ('media', 'original media/LRC')):
            with self.subTest(fault=fault):
                native = PreviousUi(self, fault=fault)
                with native.patches(), self.assertRaisesRegex(AssertionError, reason):
                    smoke.check(self.candidate, self.previous, previous_has_lyrics=True, previous_preview=24)
                self.assertEqual(native.runs, 2)
                self.assertFalse(native.opened)

    def test_failure_main_emits_stage_and_no_success_or_private_path(self):
        def fail(*args, **kwargs):
            kwargs['progress']['stage'] = 'real_preview24_rollback'
            raise AssertionError('private path: ' + str(self.previous))

        output, error = io.StringIO(), io.StringIO()
        with patch.object(smoke, 'check', side_effect=fail):
            with contextlib.redirect_stdout(output), contextlib.redirect_stderr(error):
                code = smoke.main([str(self.candidate), '--previous', str(self.previous),
                                   '--previous-has-lyrics', '--previous-preview', '24'])
        self.assertEqual(code, 1)
        self.assertEqual(output.getvalue(), '')
        self.assertEqual(json.loads(error.getvalue()),
                         {'ok': False, 'stage': 'real_preview24_rollback', 'error': 'AssertionError'})


if __name__ == '__main__':
    unittest.main(verbosity=2)
