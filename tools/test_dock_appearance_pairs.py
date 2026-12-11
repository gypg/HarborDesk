""".26/.25、.27/.26 材质继承契约；菜单模型验证双向保存及坏文件保护。"""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import dock_appearance_smoke as smoke


def version(number, release='0.6.0'):
    return f'HarborDesk Dock {release}-preview.{number}'


class SourceLabelsDock(smoke.FakeDock):
    def __init__(self, *, fault=None):
        super().__init__(previous_has_appearance=True)
        self.fault = fault

    def observe(self, dock, desktop, has_appearance=True):
        result = super().observe(dock, desktop, has_appearance)
        for row in result['preference_menu']:
            row['label'] = smoke.PREFERENCE_LABELS[row['id']]
            if self.mode == 'readonly':
                row['label'] += '（不可用：配置不是可写 v1）'
            elif row['id'] == smoke.CLEAR and not (self.local / smoke.CONFIG).exists():
                row['label'] += '（尚未保存）'
            if (self.old and self.fault == 'label') or (not self.old and self.fault == 'candidate_label'):
                row['label'] = '错误菜单'
        if self.old and self.fault == 'missing':
            result['preference_menu'] = result['preference_menu'][:1]
        return result


class AppearanceInheritedPairs(unittest.TestCase):
    def test_old_defaults_and_explicit_25_24_remain_strict(self):
        smoke.validate_versions(version(24), version(23))
        smoke.validate_versions(version(25), version(24), previous_has_appearance=True)
        smoke.validate_versions(version(25), version(24), previous_has_appearance=True, previous_preview=24)
        for number in (26, 27):
            with self.subTest(number=number), self.assertRaises(AssertionError):
                smoke.validate_versions(version(number), version(number - 1), previous_has_appearance=True)

    def test_explicit_26_25_requires_exact_actual_pair_and_capability(self):
        smoke.validate_versions(version(26), version(25), previous_has_appearance=True, previous_preview=25)
        for current, old in ((version(26), version(24)), (version(25), version(24)),
                             (version(26), version(26)), (version(27), version(25)),
                             (version(26) + '-dev', version(25)),
                             (version(26, '0.6.1'), version(25, '0.6.1'))):
            with self.subTest(current=current, old=old), self.assertRaises(AssertionError):
                smoke.validate_versions(current, old, previous_has_appearance=True, previous_preview=25)
        for number, capable in ((25, False), (26, False), (23, True), (27, True), (True, True)):
            with self.subTest(number=number, capable=capable), self.assertRaises(AssertionError):
                smoke.expected_pair(previous_has_appearance=capable, previous_preview=number)

    def test_explicit_27_26_requires_exact_actual_pair_and_capability(self):
        smoke.validate_versions(version(27), version(26), previous_has_appearance=True, previous_preview=26)
        for current, old in ((version(27), version(25)), (version(26), version(25)),
                             (version(27), version(27)), (version(28), version(26)),
                             (version(27) + '-dev', version(26)),
                             (version(27), version(26) + '+repacked'),
                             (version(27, '0.6.1'), version(26, '0.6.1'))):
            with self.subTest(current=current, old=old), self.assertRaises(AssertionError):
                smoke.validate_versions(current, old, previous_has_appearance=True, previous_preview=26)

    def test_live_menu_labels_accept_only_source_status_suffixes(self):
        for state, suffix in ((0, ''), (smoke.MF_DISABLED, '（不可用：配置错误）')):
            items = [{'id': ident, 'label': label + suffix, 'state': state}
                     for ident, label in smoke.PREFERENCE_LABELS.items()]
            smoke.preference_items(items, True, strict_labels=True)
            items[0]['label'] = '保存当前材质用于下次启动'
            with self.assertRaises(AssertionError):
                smoke.preference_items(items, True, strict_labels=True)
        smoke.preference_items([
            {'id': 166, 'label': smoke.PREFERENCE_LABELS[166], 'state': 0},
            {'id': 167, 'label': smoke.PREFERENCE_LABELS[167] + '（尚未保存）', 'state': 0},
        ], True, strict_labels=True)

    def test_new_pair_exercises_all_25_shared_scenarios(self):
        with tempfile.TemporaryDirectory() as tmp:
            ui, proof = SourceLabelsDock(), {'checks': {}}
            root = Path(tmp)
            smoke.Scenario(ui, Path('candidate.exe'), Path('previous.exe'), root, proof,
                           previous_has_appearance=True, strict_preference_labels=True).run()
            self.assertEqual(len(proof['checks']), 25)
            self.assertTrue(all(row['status'] == 'PASS' for row in proof['checks'].values()))
            previous = proof['checks']['previous_save_shared_preference']
            self.assertEqual([row['preset'] for row in previous['saved_files']], ['liquid', 'transparent'])
            self.assertTrue(all(row['material'] == 'transparent'
                                for row in proof['checks']['return_to_candidate']['observations']))
            for protected in ('future', 'corrupt'):
                row = proof['checks'][f'{protected}_rollback_previous']
                self.assertEqual([r['command_id'] for r in row['selections'] if r['command_id'] in (166, 167)],
                                 [166, 167, 166, 167])
                self.assertTrue(all(r['disabled'] for r in row['selections'] if r['command_id'] in (166, 167)))
            for edge in (False, True):
                self.assertIn(('select', smoke.SAVE, edge, True), ui.calls)
            self.assertIsNone(smoke.saved_preset(root / 'profile-a' / smoke.CONFIG))
            self.assertIsNone(smoke.saved_preset(root / 'profile-b' / smoke.CONFIG))

    def test_previous_missing_or_wrong_save_clear_labels_fail(self):
        for fault in ('missing', 'label'):
            with self.subTest(fault=fault), tempfile.TemporaryDirectory() as tmp:
                proof = {'checks': {}}
                with self.assertRaises(AssertionError):
                    smoke.Scenario(SourceLabelsDock(fault=fault), Path('candidate.exe'), Path('previous.exe'),
                                   Path(tmp), proof, previous_has_appearance=True,
                                   strict_preference_labels=True).run()
                self.assertEqual(proof['checks']['actual_previous_rollback']['status'], 'FAIL')

    def test_check_dispatch_27_26_runs_both_menus_shared_saves_and_protected_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe, old = Path(tmp) / 'candidate.exe', Path(tmp) / 'previous.exe'
            exe.write_bytes(b'candidate'); old.write_bytes(b'previous')
            ui = SourceLabelsDock()
            with patch.object(smoke, 'NativeDock', return_value=ui), patch.object(
                ui, 'version', create=True, side_effect=[version(27), version(26)]
            ) as probe:
                proof = smoke.check(exe, old, previous_has_appearance=True, previous_preview=26)
            self.assertEqual(proof['status'], 'PASS', proof.get('error'))
            self.assertEqual((proof['candidate_preview'], proof['previous_preview']), (27, 26))
            self.assertEqual((proof['exe_version'], proof['previous_version']), (version(27), version(26)))
            self.assertEqual((proof['exe_sha256'], proof['previous_sha256']), (smoke.sha256(exe), smoke.sha256(old)))
            self.assertEqual(probe.call_count, 2)
            self.assertEqual(proof['scenario_count'], 25)
            self.assertTrue(all(row['status'] == 'PASS' for row in proof['checks'].values()))
            self.assertEqual(proof['checks']['return_to_candidate']['observations'][0]['material'], 'transparent')
            for old_side in (False, True):
                for edge in (False, True):
                    for ident in (166, 167):
                        self.assertIn(('select', ident, edge, old_side), ui.calls)
            for protected in ('future', 'corrupt'):
                candidate = proof['checks'][f'{protected}_read_only_current_materials_work']
                previous = proof['checks'][f'{protected}_rollback_previous']
                self.assertEqual(candidate['protected_file'], previous['protected_file'])
                self.assertTrue(all(row['disabled'] for row in previous['selections']
                                    if row['command_id'] in (166, 167)))

    def test_default_check_receipts_keep_original_versions_and_scenario_counts(self):
        for capable, number in ((False, 24), (True, 25)):
            with self.subTest(capable=capable), tempfile.TemporaryDirectory() as tmp:
                exe, old = Path(tmp) / 'candidate.exe', Path(tmp) / 'previous.exe'
                exe.write_bytes(b'candidate'); old.write_bytes(b'previous')
                ui = SourceLabelsDock() if capable else smoke.FakeDock()
                with patch.object(smoke, 'NativeDock', return_value=ui), patch.object(
                    ui, 'version', create=True, side_effect=[version(number), version(number - 1)]
                ):
                    proof = smoke.check(exe, old, previous_has_appearance=capable)
                self.assertEqual(proof['status'], 'PASS', proof.get('error'))
                self.assertEqual(proof['scenario_count'], 25 if capable else 24)
                self.assertEqual(proof['previous_has_appearance'], capable)
                self.assertNotIn('candidate_preview', proof)
                self.assertNotIn('previous_preview', proof)

    def test_explicit_pair_enforces_source_labels_in_both_ui_paths(self):
        for number in (25, 26):
            for fault, stage in (('candidate_label', 'initial_and_transient_materials'),
                                 ('label', 'actual_previous_rollback')):
                with self.subTest(previous=number, fault=fault), tempfile.TemporaryDirectory() as tmp:
                    exe, old = Path(tmp) / 'candidate.exe', Path(tmp) / 'previous.exe'
                    exe.write_bytes(b'candidate'); old.write_bytes(b'previous')
                    ui = SourceLabelsDock(fault=fault)
                    with patch.object(smoke, 'NativeDock', return_value=ui), patch.object(
                        ui, 'version', create=True, side_effect=[version(number + 1), version(number)]
                    ):
                        proof = smoke.check(exe, old, previous_has_appearance=True, previous_preview=number)
                    self.assertEqual(proof['status'], 'FAIL')
                    self.assertEqual(proof['checks'][stage]['status'], 'FAIL')

    def test_cli_forwards_explicit_pair_and_keeps_old_default_call(self):
        for number in (25, 26):
            flags = [f'解压 桌面/{number + 1}.exe', '--previous', f'真实 回退/{number}.exe',
                     '--previous-has-appearance', '--previous-preview', str(number)]
            args = smoke.parse_args(flags)
            with patch.object(smoke, 'parse_args', return_value=args), patch.object(
                smoke, 'check', return_value={'status': 'PASS'}
            ) as check, contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(), 0)
            check.assert_called_once_with(Path(flags[0]), Path(flags[2]), None,
                                          previous_has_appearance=True, previous_preview=number)
        self.assertIsNone(smoke.parse_args(['new.exe', '--previous', 'old.exe']).previous_preview)
        for flags in (['--self-test', '--previous-preview', '25'],
                      ['new.exe', '--previous', 'old.exe', '--previous-preview', '25'],
                      ['--self-test', '--previous-has-appearance', '--previous-preview', '26'],
                      ['new.exe', '--previous', 'old.exe', '--previous-preview', '26'],
                      ['new.exe', '--previous', 'old.exe', '--previous-has-appearance', '--previous-preview', '27']):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args(flags)

    def test_wrong_version_stops_before_scenario(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe, old = Path(tmp) / 'new.exe', Path(tmp) / 'old.exe'
            exe.write_bytes(b'new'); old.write_bytes(b'old')
            for number in (25, 26):
                with self.subTest(previous=number), patch.object(smoke, 'NativeDock') as native, patch.object(
                    smoke, 'Scenario'
                ) as scenario:
                    native.return_value.version.side_effect = [version(number + 1), version(number - 1)]
                    proof = smoke.check(exe, old, previous_has_appearance=True, previous_preview=number)
                self.assertEqual(proof['status'], 'FAIL')
                scenario.assert_not_called()


if __name__ == '__main__':
    unittest.main(verbosity=2)
