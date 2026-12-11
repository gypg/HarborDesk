"""Edge 相邻版本菜单与 argv 契约；所有进程入口在这些单测中被替换。"""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import edge_history_ui_smoke as smoke
from edge_history_legacy_pair import pair


def version(number, release='0.6.0'):
    return f'HarborDesk Dock {release}-preview.{number}'


def menu_rows(menu_version):
    titles = smoke.menu_contract(menu_version)
    rows = [(0, f'Edge · {smoke.EDGE_PROFILE}', False), (201, '新建窗口', False),
            (202, '新建 InPrivate 窗口', False)]
    if titles['require_history']:
        rows += [(214, titles['expected_history_title'], False),
                 (215, titles['expected_closed_title'], True)]
    rows += [(203, '恢复默认 Edge 配置', False)]
    return [{'id': ident, 'text': label, 'disabled': disabled,
             'state': smoke.MF_GRAYED if disabled else 0} for ident, label, disabled in rows]


class EdgePairs(unittest.TestCase):
    def test_original_source_contracts_remain_exact(self):
        for number in (22, 23, 24):
            candidate, old = pair(version(number), number > 22)
            smoke.validate_pair(candidate, old)
            self.assertEqual((candidate, old), (f'.{number}', f'.{number - 1}'))
            self.assertEqual(smoke.history_target(candidate), 'edge://history/')
            self.assertEqual(smoke.menu_contract(candidate)['expected_history_title'], '打开此配置的历史记录')
        self.assertEqual(smoke.menu_contract('.21'), {'require_history': False})
        for old in ('.22', '.23', '.24'):
            smoke.validate_pair('.25', old)
        self.assertEqual(smoke.history_target('.25'), 'about:blank')

    def test_explicit_26_25_has_new_titles_and_blank_target_on_both_sides(self):
        smoke.validate_pair('.26', '.25')
        for number in ('.26', '.25'):
            self.assertEqual(smoke.menu_contract(number), {
                'require_history': True, 'expected_history_title': smoke.EDGE_MENU_TITLE,
                'expected_closed_title': smoke.CLOSED_TABS_TITLE,
            })
            self.assertEqual(smoke.history_target(number), 'about:blank')

    def test_explicit_27_26_has_guidance_and_blank_target_on_both_sides(self):
        smoke.validate_pair('.27', '.26')
        for number in ('.27', '.26'):
            self.assertEqual(smoke.menu_contract(number), {
                'require_history': True, 'expected_history_title': smoke.EDGE_MENU_TITLE,
                'expected_closed_title': smoke.CLOSED_TABS_TITLE,
            })
            self.assertEqual(smoke.history_target(number), 'about:blank')

    def test_wrong_pair_rejected_before_version_probe_or_ui(self):
        for current, old in (('.26', '.24'), ('.26', '.26'), ('.25', '.25'),
                             ('.24', '.22'), ('.27', '.25'), ('.27', '.27'),
                             ('.26', '.27'), ('.28', '.27')):
            with self.subTest(current=current, old=old), patch.object(smoke, '_version') as probe:
                with self.assertRaises(ValueError):
                    smoke.check(Path('missing.exe'), Path('old.exe'), old, candidate_menu=current)
                probe.assert_not_called()

    def test_wrong_actual_version_or_suffix_rejected_before_any_ui(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe, old = Path(tmp) / 'new.exe', Path(tmp) / 'old.exe'
            exe.write_bytes(b'new'); old.write_bytes(b'old')
            for number in (26, 27):
                for current_version, old_version in (
                    (version(number - 1), version(number - 1)),
                    (version(number), version(number - 2)),
                    (version(number) + '-dev', version(number - 1)),
                    (version(number), version(number - 1) + '+repacked'),
                    (version(number, '0.6.1'), version(number - 1, '0.6.1')),
                ):
                    with self.subTest(current=current_version, old=old_version), patch.object(
                        smoke, '_version', side_effect=[current_version, old_version]
                    ), patch.object(smoke, '_create_recorder') as recorder:
                        with self.assertRaises(AssertionError):
                            smoke.check(exe, old, f'.{number - 1}', candidate_menu=f'.{number}')
                        recorder.assert_not_called()

    def inspect(self, rows, baseline):
        with patch.object(smoke, '_edge_context', return_value=(10, 20)), patch.object(
            smoke, '_menu_rows', return_value=rows
        ), patch.object(smoke, '_dismiss_menu'):
            return smoke._inspect_edge_menu(1, 2, Path('profile'), expected_title=smoke.EDGE_PROFILE,
                                            **smoke.menu_contract(baseline))

    def test_both_guidance_menus_require_exact_labels_state_and_order(self):
        for baseline in ('.25', '.26', '.27'):
            with self.subTest(baseline=baseline):
                self.inspect(menu_rows(baseline), baseline)
                for ident, change in ((214, {'text': '打开此配置的历史记录'}),
                                       (215, {'text': '旧的关闭标签说明'}),
                                       (214, {'disabled': True}), (215, {'disabled': False}),
                                       (215, {'state': 0})):
                    rows = menu_rows(baseline)
                    next(row for row in rows if row['id'] == ident).update(change)
                    with self.assertRaises(AssertionError):
                        self.inspect(rows, baseline)
                rows = menu_rows(baseline)
                rows[3], rows[4] = rows[4], rows[3]
                with self.assertRaises(AssertionError):
                    self.inspect(rows, baseline)

    def test_old_menu_titles_are_still_rejected_by_guidance_contract(self):
        with self.assertRaises(AssertionError):
            self.inspect(menu_rows('.24'), '.26')
        self.inspect(menu_rows('.24'), '.24')
        self.inspect(menu_rows('.21'), '.21')
        with self.assertRaises(AssertionError):
            self.inspect(menu_rows('.22'), '.21')

    def test_rollback_real_action_uses_version_specific_argv_and_preserves_binding(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'fixtures').mkdir()
            local = root / 'profile'
            config = local / smoke.EDGE_CONFIG
            config.parent.mkdir(parents=True)
            config.write_bytes(b'owned binding bytes')
            session = SimpleNamespace(hwnd=1, desktop=2)
            for baseline, target in (('.24', 'edge://history/'), ('.25', 'about:blank'),
                                     ('.26', 'about:blank')):
                before = config.read_bytes(), config.stat().st_mtime_ns
                with contextlib.ExitStack() as stack:
                    context = stack.enter_context(patch.object(smoke, 'DockSession'))
                    context.return_value.__enter__.return_value = session
                    stack.enter_context(patch.object(smoke, '_read_bound_config', return_value={'owned': True}))
                    inspect = stack.enter_context(patch.object(
                        smoke, '_inspect_edge_menu', return_value=(menu_rows(baseline), (10, 20))))
                    activate = stack.enter_context(patch.object(smoke, '_activate_menu_id'))
                    recorder = stack.enter_context(patch.object(
                        smoke, '_await_recorder', return_value={'argv': [target], 'verified_against_os_process': True}))
                    result = smoke._verify_previous_menu(Path('old.exe'), local, root, baseline, root / 'msedge.exe')
                self.assertEqual(activate.call_args.args[-1], 214)
                self.assertEqual(recorder.call_args.args[-1], target)
                self.assertEqual(inspect.call_args.kwargs['expected_history_title'],
                                 smoke.menu_contract(baseline)['expected_history_title'])
                self.assertTrue(result['binding_unchanged'])
                self.assertTrue(result['history_launch']['verified_against_os_process'])
                self.assertEqual((config.read_bytes(), config.stat().st_mtime_ns), before)
                context.return_value.__exit__.assert_called_once()

    def test_27_candidate_action_path_closes_session_on_success_and_launch_failure(self):
        for failed in (False, True):
            with self.subTest(failed=failed), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                fixtures, local = root / 'fixtures', root / 'profile'
                fixtures.mkdir(); local.mkdir()
                with contextlib.ExitStack() as stack:
                    session = stack.enter_context(patch.object(smoke, 'DockSession'))
                    session.return_value.__enter__.return_value = SimpleNamespace(hwnd=1, desktop=2)
                    stack.enter_context(patch.object(smoke, '_create_shortcut'))
                    drop = stack.enter_context(patch.object(smoke, '_drop_shortcut'))
                    stack.enter_context(patch.object(smoke, '_read_bound_config', return_value={'owned': True}))
                    stack.enter_context(patch.object(smoke, '_wait_for', side_effect=lambda fn, _: fn()))
                    inspect = stack.enter_context(patch.object(
                        smoke, '_inspect_edge_menu', return_value=(menu_rows('.27'), (10, 20))))
                    stack.enter_context(patch.object(smoke, '_dismiss_menu'))
                    activate = stack.enter_context(patch.object(smoke, '_activate_menu_id'))
                    recorder = stack.enter_context(patch.object(smoke, '_await_recorder',
                        side_effect=AssertionError('argv mismatch') if failed else None,
                        return_value={'argv': ['about:blank'], 'verified_against_os_process': True}))

                    def exercise():
                        return smoke._bind_and_open_history(Path('new.exe'), local, root, fixtures,
                                                            root / 'msedge.exe', fixtures / 'profile.lnk', '.27')

                    if failed:
                        with self.assertRaisesRegex(AssertionError, 'argv mismatch'):
                            exercise()
                    else:
                        self.assertTrue(exercise()['history_launch']['verified_against_os_process'])
                drop.assert_called_once()
                self.assertEqual(activate.call_args.args[-1], 214)
                self.assertEqual(recorder.call_args.args[-1], 'about:blank')
                self.assertEqual(inspect.call_count, 2)
                for call in inspect.call_args_list:
                    self.assertEqual(call.kwargs['expected_history_title'], smoke.EDGE_MENU_TITLE)
                    self.assertEqual(call.kwargs['expected_closed_title'], smoke.CLOSED_TABS_TITLE)
                session.return_value.__exit__.assert_called_once()

    def test_check_dispatch_keeps_receipt_and_selects_both_adjacent_ui_contracts(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe, old = Path(tmp) / 'candidate.exe', Path(tmp) / 'previous.exe'
            exe.write_bytes(b'candidate'); old.write_bytes(b'previous')
            for number in (25, 26, 27):
                def bind(exe, local, root, fixtures, recorder, link, menu_version):
                    config = local / smoke.EDGE_CONFIG
                    config.parent.mkdir(parents=True)
                    config.write_bytes(b'owned binding fixture')
                    return {'menu_version': menu_version}

                def rollback(exe, local, root, menu_version, recorder):
                    self.assertEqual((local / smoke.EDGE_CONFIG).read_bytes(), b'owned binding fixture')
                    return {'previous_edge_menu_version': menu_version, 'binding_unchanged': True}

                with self.subTest(candidate=number), contextlib.ExitStack() as stack:
                    stack.enter_context(patch.object(smoke, '_version', side_effect=[version(number), version(number - 1)]))
                    stack.enter_context(patch.object(smoke, '_create_recorder', return_value=Path('owned-msedge.exe')))
                    candidate = stack.enter_context(patch.object(smoke, '_bind_and_open_history', side_effect=bind))
                    previous = stack.enter_context(patch.object(smoke, '_verify_previous_menu', side_effect=rollback))
                    clear = stack.enter_context(patch.object(smoke, '_clear_binding', return_value={'cleared': True}))
                    contract = {} if number == 25 else {'candidate_menu': f'.{number}'}
                    proof = smoke.check(exe, old, f'.{number - 1}', **contract)
                self.assertEqual(proof['status'], 'passed')
                self.assertEqual((proof['exe_version'], proof['previous_version']), (version(number), version(number - 1)))
                self.assertEqual((proof['exe_sha256'], proof['previous_sha256']), (smoke._digest(exe), smoke._digest(old)))
                self.assertEqual(proof['candidate_edge_menu_version'], f'.{number}')
                self.assertEqual(proof['previous_edge_menu_version'], f'.{number - 1}')
                self.assertEqual(candidate.call_args.args[-1], f'.{number}')
                self.assertEqual(previous.call_args.args[-2], f'.{number - 1}')
                self.assertEqual(clear.call_args.args[-1], f'.{number}')
                self.assertNotEqual(candidate.call_args.args[1], previous.call_args.args[1])
                self.assertTrue(proof['previous_menu']['binding_unchanged'])
                self.assertEqual(proof['clear_binding'], {'cleared': True})
                self.assertEqual(proof['evidence_layer'], 'native_dock_command_with_argv_recorder')
                self.assertFalse(proof['real_browser_history_or_restore_tested'])

    def test_cli_preserves_default_and_unicode_paths_but_requires_new_contract_explicitly(self):
        for number in (26, 27):
            command = [f'实际解压 桌面/{number}.exe', '--previous', f'实际回退/{number - 1}.exe',
                       '--previous-edge-menu', f'.{number - 1}']
            args = smoke.parse_args(command + ['--candidate-edge-menu', f'.{number}'])
            self.assertEqual(args.exe, Path(command[0]))
            self.assertEqual(args.candidate_edge_menu, f'.{number}')
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args(command)
        default = smoke.parse_args(['new.exe', '--previous', 'old.exe', '--previous-edge-menu', '.24'])
        self.assertEqual(default.candidate_edge_menu, '.25')

    def test_cli_forwards_new_contract_and_retains_default_call(self):
        for candidate, previous in (('.27', '.26'), ('.26', '.25'), ('.25', '.24')):
            flags = ['new.exe', '--previous', 'old.exe', '--previous-edge-menu', previous]
            if candidate != '.25':
                flags += ['--candidate-edge-menu', candidate]
            with patch.object(smoke, 'check', return_value={'status': 'passed'}) as check, \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(flags), 0)
            self.assertEqual(check.call_args.args, (Path('new.exe'), Path('old.exe'), previous))
            self.assertEqual(check.call_args.kwargs, {'candidate_menu': candidate} if candidate != '.25' else {})


if __name__ == '__main__':
    unittest.main(verbosity=2)
