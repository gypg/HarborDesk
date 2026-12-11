"""性能相邻版本至 .27/.26 及历史 .26 组合入口的离线测试。"""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import performance_panel_smoke as smoke
import qualify_desktop
import qualify_tray_bookmarks
import qualify_updates as runner


def version(number, release='0.6.0'):
    return f'HarborDesk Dock {release}-preview.{number}'


class PerformancePairs(unittest.TestCase):
    def test_default_25_24_contract_and_12_receipts_stay_unchanged(self):
        smoke.validate_versions(version(25), version(24))
        self.assertEqual(len(smoke.required_checks()), 12)
        self.assertIn('preview24_menu_164_absent', smoke.required_checks())
        for number in (26, 27):
            with self.subTest(number=number), self.assertRaises(smoke.Failure):
                smoke.validate_versions(version(number), version(number - 1))
        smoke.verify_menu([], previous=True)
        with self.assertRaises(smoke.Failure):
            smoke.verify_menu([(164, '系统性能')], previous=True)

    def test_26_25_requires_explicit_correct_versions(self):
        smoke.validate_versions(version(26), version(25), previous_preview=25)
        for current, old in ((version(26), version(24)), (version(25), version(24)),
                             (version(27), version(25)), (version(25), version(26)),
                             (version(26) + '-dev', version(25)),
                             (version(26, '0.6.1'), version(25, '0.6.1'))):
            with self.subTest(current=current, old=old), self.assertRaises(smoke.Failure):
                smoke.validate_versions(current, old, previous_preview=25)
        for invalid in (23, 27, True, '25'):
            with self.subTest(invalid=invalid), self.assertRaises(smoke.Failure):
                smoke.validate_versions(version(26), version(25), previous_preview=invalid)

    def test_27_26_requires_explicit_exact_versions(self):
        smoke.validate_versions(version(27), version(26), previous_preview=26)
        for current, old in ((version(27), version(25)), (version(26), version(25)),
                             (version(28), version(26)), (version(26), version(27)),
                             (version(27) + '-dev', version(26)),
                             (version(27), version(26) + '+repacked'),
                             (version(27, '0.6.1'), version(26, '0.6.1'))):
            with self.subTest(current=current, old=old), self.assertRaises(smoke.Failure):
                smoke.validate_versions(current, old, previous_preview=26)
        with self.assertRaises(smoke.Failure):
            smoke.validate_versions(version(27), version(26), previous_preview=25)

    def test_new_completion_keeps_full_current_checks_and_requires_previous_lifecycle(self):
        for number in (25, 26):
            new = smoke.required_checks(number)
            self.assertEqual(len(new), 14)
            self.assertEqual(new - smoke.REQUIRED_CHECKS, {
                'previous_menu_164', 'previous_panel_opened', 'previous_closed_process_and_windows',
            })
            self.assertEqual(smoke.REQUIRED_CHECKS - new, {'preview24_menu_164_absent'})
            proof = {'checks': dict.fromkeys(new, True), 'errors': [], 'binaries_unchanged': True,
                     'foreground_unchanged_at_checkpoints': True}
            self.assertTrue(smoke.is_complete(proof, previous_preview=number))
            for key in new:
                broken = {**proof, 'checks': {k: v for k, v in proof['checks'].items() if k != key}}
                with self.subTest(previous=number, check=key):
                    self.assertFalse(smoke.is_complete(broken, previous_preview=number))
            legacy = {**proof, 'checks': dict.fromkeys(smoke.REQUIRED_CHECKS, True)}
            self.assertFalse(smoke.is_complete(legacy, previous_preview=number))

    def run_previous(self, tmp, *, previous_preview=25, labels=((164, '系统性能'),), failure=None):
        proof, events = {'checks': {}}, []

        @contextlib.contextmanager
        def opened(dock, desktop):
            events.append('open')
            try:
                yield 30
            finally:
                events.append('close')
                if failure == 'close':
                    raise smoke.Failure('panel_close_timeout')

        def baseline(controls):
            events.append('baseline')
            if failure == 'baseline':
                raise smoke.Failure('cpu_first_baseline_missing')

        with contextlib.ExitStack() as stack:
            stack.enter_context(patch.object(smoke, 'run_dock', side_effect=lambda exe, local, args, fn: fn(10, 20)))
            stack.enter_context(patch.object(smoke, 'menu_entries', return_value=list(labels)))
            stack.enter_context(patch.object(smoke, 'opened_panel', side_effect=opened))
            stack.enter_context(patch.object(smoke, 'Controls'))
            stack.enter_context(patch.object(smoke, 'IS_VISIBLE', return_value=True))
            stack.enter_context(patch.object(smoke, 'IS_ICONIC', return_value=False))
            stack.enter_context(patch.object(smoke, 'observe_baseline', side_effect=baseline))
            if failure is not None or labels != ((164, '系统性能'),):
                with self.assertRaises(smoke.Failure):
                    smoke.check_previous(Path('old.exe'), Path(tmp) / 'profile', proof, previous_preview=previous_preview)
            else:
                smoke.check_previous(Path('old.exe'), Path(tmp) / 'profile', proof, previous_preview=previous_preview)
        return proof, events

    def test_previous_25_and_26_are_opened_sampled_and_closed(self):
        for number in (25, 26):
            with self.subTest(previous=number), tempfile.TemporaryDirectory() as tmp:
                proof, events = self.run_previous(tmp, previous_preview=number)
            self.assertEqual(events, ['open', 'baseline', 'close'])
            self.assertEqual(proof['checks'], dict.fromkeys({
                'previous_menu_164', 'previous_panel_opened', 'previous_closed_process_and_windows',
            }, True))

    def test_previous_failure_still_closes_and_does_not_claim_clean_exit(self):
        for number in (25, 26):
            for stage in ('baseline', 'close'):
                with self.subTest(previous=number, stage=stage), tempfile.TemporaryDirectory() as tmp:
                    proof, events = self.run_previous(tmp, previous_preview=number, failure=stage)
                    self.assertEqual(events[-1], 'close')
                    self.assertNotIn('previous_closed_process_and_windows', proof['checks'])
            for labels in ((), ((164, '错误名称'),), ((164, '系统性能'), (164, '系统性能'))):
                with self.subTest(previous=number, labels=labels), tempfile.TemporaryDirectory() as tmp:
                    proof, events = self.run_previous(tmp, previous_preview=number, labels=labels)
                    self.assertFalse(events)
                    self.assertFalse(proof['checks'])

    def test_current_ui_keeps_all_sampling_pause_resume_and_close_steps(self):
        proof, events = {'checks': {}, 'timing_ms': {}}, []
        state = {'visible': True, 'iconic': False, 'paused': False}
        controls = SimpleNamespace(paused=lambda: state['paused'])

        @contextlib.contextmanager
        def opened(dock, desktop):
            events.append('open')
            try:
                yield 30
            finally:
                events.append('close')

        def system_message(hwnd, message, command):
            self.assertEqual((hwnd, message), (30, smoke.WM_SYSCOMMAND))
            self.assertIn(command, (smoke.SC_MINIMIZE, smoke.SC_RESTORE))
            minimized = command == smoke.SC_MINIMIZE
            state.update(iconic=minimized, paused=minimized)
            events.append('minimize' if minimized else 'restore')

        def show(hwnd, command):
            self.assertEqual(hwnd, 30)
            self.assertIn(command, (smoke.SW_HIDE, smoke.SW_SHOWNOACTIVATE))
            hidden = command == smoke.SW_HIDE
            state.update(visible=not hidden, paused=hidden)
            events.append('hide' if hidden else 'show')

        def observe(name, result=None):
            def run(value):
                self.assertIs(value, controls)
                events.append(name)
                return result
            return run

        with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
            stack.enter_context(patch.object(smoke, 'run_dock', side_effect=lambda exe, local, args, fn: fn(10, 20)))
            stack.enter_context(patch.object(smoke, 'menu_entries', return_value=[(164, '系统性能')]))
            stack.enter_context(patch.object(smoke, 'opened_panel', side_effect=opened))
            stack.enter_context(patch.object(smoke, 'Controls', return_value=controls))
            stack.enter_context(patch.object(smoke, 'IS_VISIBLE', side_effect=lambda hwnd: state['visible']))
            stack.enter_context(patch.object(smoke, 'IS_ICONIC', side_effect=lambda hwnd: state['iconic']))
            stack.enter_context(patch.object(smoke, 'message', side_effect=system_message))
            stack.enter_context(patch.object(smoke, 'SHOW_WINDOW', side_effect=show))
            stack.enter_context(patch.object(smoke, 'observe_baseline', side_effect=observe('baseline')))
            stack.enter_context(patch.object(smoke, 'observe_periodic', side_effect=observe('periodic', {'refreshes': 3})))
            stack.enter_context(patch.object(smoke, 'observe_pause', side_effect=observe('pause', 2250)))
            smoke.check_candidate(Path('new.exe'), Path(tmp) / 'profile', proof)
        self.assertEqual(events, ['open', 'baseline', 'periodic', 'minimize', 'pause', 'restore',
                                  'baseline', 'hide', 'pause', 'show', 'baseline', 'close'])
        self.assertEqual(proof['checks'], dict.fromkeys(smoke.REQUIRED_CHECKS
            - {'native_self_check', 'preview24_menu_164_absent'}, True))
        self.assertEqual(proof['timing_ms'], {'minimize_observation': 2250, 'hide_observation': 2250})

    def test_qualify_dispatch_preserves_legacy_receipt_and_selects_new_checks(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate, previous = Path(tmp) / 'new.exe', Path(tmp) / 'old.exe'
            candidate.write_bytes(b'new'); previous.write_bytes(b'old')
            for old in (24, 25, 26):
                def candidate_ui(exe, local, proof):
                    proof['checks'].update(dict.fromkeys(smoke.REQUIRED_CHECKS - {'preview24_menu_164_absent'}, True))

                def previous_ui(exe, local, proof, *, previous_preview):
                    proof['checks'].update(dict.fromkeys(smoke.required_checks(previous_preview)
                                                       - (smoke.REQUIRED_CHECKS - {'preview24_menu_164_absent'}), True))

                with self.subTest(previous=old), contextlib.ExitStack() as stack:
                    stack.enter_context(patch.object(smoke, 'GET_FOREGROUND_WINDOW', return_value=77))
                    stack.enter_context(patch.object(smoke, 'private_cli', side_effect=[
                        smoke.CliResult(0, version(old + 1), ''), smoke.CliResult(0, version(old), ''),
                        smoke.CliResult(0, smoke.SELF_CHECK_PASS, ''),
                    ]))
                    candidate_check = stack.enter_context(patch.object(smoke, 'check_candidate', side_effect=candidate_ui))
                    previous_check = stack.enter_context(patch.object(smoke, 'check_previous', side_effect=previous_ui))
                    proof = smoke.qualify(candidate, previous, previous_preview=old)
                self.assertTrue(proof['ok'], proof['errors'])
                self.assertEqual(proof['missing_checks'], [])
                self.assertEqual(len(proof['checks']), 12 if old == 24 else 14)
                self.assertEqual(previous_check.call_args.kwargs, {'previous_preview': old})
                candidate_check.assert_called_once()
                if old == 24:
                    self.assertNotIn('previous_preview', proof)
                    self.assertNotIn('candidate_preview', proof)
                else:
                    self.assertEqual((proof['candidate_preview'], proof['previous_preview']), (old + 1, old))
                self.assertEqual((proof['candidate_version'], proof['previous_version']), (version(old + 1), version(old)))
                self.assertEqual((proof['exe_sha256'], proof['previous_sha256']),
                                 (smoke.sha256(candidate), smoke.sha256(previous)))

    def test_wrong_actual_version_never_runs_any_panel(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate, previous = Path(tmp) / 'new.exe', Path(tmp) / 'old.exe'
            candidate.write_bytes(b'new'); previous.write_bytes(b'old')
            for number in (25, 26):
                with self.subTest(previous=number), patch.object(smoke, 'private_cli', side_effect=[
                    smoke.CliResult(0, version(number + 1), ''), smoke.CliResult(0, version(number - 1), '')
                ]), patch.object(smoke, 'check_candidate') as current, patch.object(smoke, 'check_previous') as old:
                    proof = smoke.qualify(candidate, previous, previous_preview=number)
                self.assertFalse(proof['ok'])
                current.assert_not_called(); old.assert_not_called()

    def test_real_cli_preserves_default_and_forwards_explicit_pair(self):
        for flags, kwargs in (([], {}), (['--previous-preview', '25'], {'previous_preview': 25}),
                              (['--previous-preview', '26'], {'previous_preview': 26})):
            with patch.object(smoke, 'qualify', return_value={'ok': True}) as qualify, \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(['解压 桌面/26.exe', '--previous', '回退 目录/25.exe', *flags]), 0)
            self.assertEqual(qualify.call_args.kwargs, kwargs)
        for previous in ('23', '27', '25.0', 'no'):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args(['new.exe', '--previous', 'old.exe', '--previous-preview', previous])


class UpdatesSuitePairs(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='UpdatesPairs-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.candidate, self.previous = self.root / '26.exe', self.root / '25.exe'
        self.output = self.root / 'new-output'
        self.candidate.write_bytes(b'candidate fixture'); self.previous.write_bytes(b'rollback fixture')
        self.sha, self.oldsha = runner._sha256(self.candidate), runner._sha256(self.previous)
        proof = self.root / 'proof.json'
        proof.write_text(json.dumps({'version': version(25), 'binary_sha256': self.oldsha}), encoding='utf-8')
        self.enterContext(patch.object(runner, 'PREVIOUS_PROOF', proof))
        self.enterContext(patch.object(runner, '_read_version', side_effect=[version(26), version(25)]))

    def result(self):
        return {'passed': True, 'exe_sha256': self.sha, 'previous_sha256': self.oldsha,
                'cases': {name: {'passed': True} for name in runner.REQUIRED}}

    def test_compose_same_28_cases_plus_update_with_all_explicit_flags(self):
        actual = {}

        def capture(exe, previous, out, cases):
            actual.update(cases)
            return self.result()

        with patch.object(qualify_tray_bookmarks, 'run_cases', side_effect=capture):
            result = runner.suite(self.candidate, self.previous, self.output)
        self.assertTrue(result['passed'])
        self.assertEqual(len(actual), 29)
        self.assertEqual(set(actual), runner.REQUIRED)
        self.assertEqual(actual['update_panel'], ('update_panel_smoke.py', '--previous', self.previous))
        self.assertEqual(actual['edge_history'], ('edge_history_ui_smoke.py', '--previous', self.previous,
                         '--candidate-edge-menu', '.26', '--previous-edge-menu', '.25'))
        for name in ('performance_panel', 'appearance', 'music_lyrics'):
            self.assertEqual(actual[name][-2:], ('--previous-preview', '25'))
        self.assertIn('--previous-has-appearance', actual['appearance'])
        self.assertIn('--previous-has-lyrics', actual['music_lyrics'])
        self.assertIn('--previous-has-wallpaper', actual['wallpaper_panel'])
        self.assertIn('--previous-has-queue', actual['music_panel'])
        self.assertIn('--previous-reads-preference', actual['startup'])

    def test_wrong_frozen_hash_rejected_before_version_or_suite(self):
        self.previous.write_bytes(b'an unsealed .25 copy')
        with patch.object(runner, '_read_version') as probe, patch.object(runner, 'desktop_suite') as suite:
            with self.assertRaises(ValueError):
                runner.suite(self.candidate, self.previous, self.output)
            probe.assert_not_called(); suite.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_wrong_proof_version_or_actual_pair_rejected(self):
        for current, old in ((version(26), version(24)), (version(25), version(25)),
                             (version(27), version(25)), (version(26) + '-dev', version(25))):
            with self.subTest(current=current, old=old), patch.object(
                runner, '_read_version', side_effect=[current, old]
            ), patch.object(runner, 'desktop_suite') as suite:
                with self.assertRaises(ValueError):
                    runner.suite(self.candidate, self.previous, self.output)
                suite.assert_not_called()
        runner.PREVIOUS_PROOF.write_text(json.dumps({'version': version(24), 'binary_sha256': self.oldsha}))
        with patch.object(runner, '_read_version') as probe, self.assertRaises(ValueError):
            runner.suite(self.candidate, self.previous, self.output)
        probe.assert_not_called()

    def test_result_must_have_all_29_and_both_binary_hashes(self):
        variants = []
        missing = self.result(); del missing['cases']['update_panel']; variants.append(missing)
        extra = self.result(); extra['cases']['unexpected'] = {'passed': True}; variants.append(extra)
        wrong = self.result(); wrong['exe_sha256'] = self.oldsha; variants.append(wrong)
        wrong = self.result(); wrong['previous_sha256'] = self.sha; variants.append(wrong)
        for result in variants:
            with self.subTest(result=result), patch.object(runner, '_read_version', side_effect=[version(26), version(25)]), \
                    patch.object(runner, 'desktop_suite', return_value=result), self.assertRaises(ValueError):
                runner.suite(self.candidate, self.previous, self.output)

    def test_binary_change_during_run_rejected(self):
        def mutate(*args, **kwargs):
            self.candidate.write_bytes(b'changed during regression')
            return self.result()

        with patch.object(runner, 'desktop_suite', side_effect=mutate), self.assertRaises(ValueError):
            runner.suite(self.candidate, self.previous, self.output)

    def test_failed_native_result_is_preserved(self):
        failed = self.result()
        failed['passed'] = False
        failed['cases']['update_panel']['passed'] = False
        with patch.object(runner, 'desktop_suite', return_value=failed):
            result = runner.suite(self.candidate, self.previous, self.output)
        self.assertIs(result, failed)

    def test_candidate_edge_flag_is_opt_in_and_requires_previous_baseline(self):
        with patch.object(qualify_desktop, 'music_suite') as music:
            qualify_desktop.suite(self.candidate, self.previous, self.output,
                                 previous_has_desktop=True, previous_edge_menu='.24')
            default = music.call_args.kwargs['additional']['edge_history']
            self.assertEqual(default, ('edge_history_ui_smoke.py', '--previous', self.previous,
                                      '--previous-edge-menu', '.24'))
            with self.assertRaises(ValueError):
                qualify_desktop.suite(self.candidate, self.previous, self.output, candidate_edge_menu='.26')


if __name__ == '__main__':
    unittest.main(verbosity=2)
