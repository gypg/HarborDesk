""".27 组合的合成正反回归：临时文件、替换产品入口，不启动 GUI。"""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import qualify_capture as capture
import qualify_tray_bookmarks
import qualify_updates as updates


def version(number):
    return f'HarborDesk Dock 0.6.0-preview.{number}'


def ready_modules():
    def parse(flags):
        return SimpleNamespace(previous_preview=int(flags[flags.index('--previous-preview') + 1])
                               if '--previous-preview' in flags else None,
                               previous_proof=Path(flags[flags.index('--previous-proof') + 1])
                               if '--previous-proof' in flags else None)

    def update_run(exe, old, live=None, *, previous_preview=25, previous_proof=None):
        raise AssertionError('product runner must not execute in contract preflight')

    def manifest(digest, *, previous_preview=26, previous_proof=None):
        source = capture.PREVIOUS_PROOF if previous_proof is None else previous_proof
        return dict(kind='published' if previous_proof is None else 'explicit_freeze', version=version(26),
                    binary_sha256=digest, document_sha256=capture._sha256(Path(source)))

    def rollback(digest, *, previous_proof=None, previous=None):
        source = capture.PREVIOUS_PROOF if previous_proof is None else previous_proof
        return dict(category='public_validation' if previous_proof is None else 'explicit_freeze_development',
                    version=version(26), binary_sha256=digest,
                    checks=[dict(sha256=capture._sha256(Path(source)))])

    modules = {name: SimpleNamespace(parse_args=Mock(side_effect=parse), validate_versions=Mock())
               for name in ('edge_history_ui_smoke', 'dock_appearance_smoke', 'performance_panel_smoke',
                            'music_lyrics_ui_smoke', 'update_panel_smoke', 'capture_panel_smoke')}
    edge = modules['edge_history_ui_smoke']
    edge.validate_pair = Mock()
    edge.EDGE_MENU_TITLE, edge.CLOSED_TABS_TITLE = 'Ctrl+H guidance', 'Ctrl+Shift+T guidance'
    edge.menu_contract = lambda _: dict(require_history=True, expected_history_title=edge.EDGE_MENU_TITLE,
                                       expected_closed_title=edge.CLOSED_TABS_TITLE)
    edge.history_target = lambda _: 'about:blank'
    modules['performance_panel_smoke'].required_checks = lambda _: {
        'previous_menu_164', 'previous_panel_opened', 'previous_closed_process_and_windows',
    }
    modules['update_panel_smoke'].run = update_run
    modules['update_panel_smoke'].previous_manifest = Mock(side_effect=manifest)
    modules['capture_panel_smoke'].validate_previous_hash = Mock(side_effect=rollback)
    return modules


class CaptureComposition(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='CaptureComposition-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.exe, self.old = self.root / '合成 候选27.exe', self.root / '合成 回退26.exe'
        self.exe.write_bytes(b'synthetic candidate fixture; never executable')
        self.old.write_bytes(b'synthetic rollback fixture; never executable')
        self.out = self.root / 'new-evidence'
        self.proof = self.root / 'synthetic-manifest.json'
        self.sha, self.oldsha = capture._sha256(self.exe), capture._sha256(self.old)
        self.manifest = {'version': version(26), 'binary_sha256': self.oldsha}
        self.proof.write_text(json.dumps(self.manifest), encoding='utf-8')
        self.manifest_before = self.proof.read_bytes(), self.proof.stat().st_mtime_ns
        self.modules = ready_modules()
        self.enterContext(patch.object(capture, 'PREVIOUS_PROOF', self.proof))
        self.probe = self.enterContext(patch.object(capture, '_read_version', side_effect=[version(27), version(26)]))
        self.enterContext(patch.object(capture.importlib, 'import_module', side_effect=self.modules.__getitem__))
        self.native = self.enterContext(patch.object(capture, 'desktop_suite', side_effect=self.fake_suite))

    def result(self):
        return dict(passed=True, exe_sha256=self.sha, previous_sha256=self.oldsha,
                    cases={name: dict(passed=True, exit_code=0, normal_exit=True, timed_out=False, stopped=True)
                           for name in capture.REQUIRED})

    def write_reports(self):
        self.out.mkdir(exist_ok=True)
        for name, (new_key, old_key, new_version, old_version, passed_key, passed_value) in capture.PAIR_REPORTS.items():
            report = {'exe_sha256': self.sha, 'previous_sha256': self.oldsha,
                      new_key: new_version, old_key: old_version, passed_key: passed_value}
            if name in ('appearance', 'performance_panel', 'music_lyrics'):
                report['previous_preview'] = 26
            elif name == 'edge_history':
                report.update(candidate_edge_menu_version='.27', previous_edge_menu_version='.26')
            elif name == 'capture_panel':
                report.update(run_scope='candidate_regression', release_qualification=False,
                              previous_evidence=self.modules['capture_panel_smoke'].validate_previous_hash.side_effect(self.oldsha),
                              previous_evidence_unchanged=True, binaries_unchanged=True)
            elif name == 'update_panel':
                report['previous_proof'] = self.modules['update_panel_smoke'].previous_manifest.side_effect(self.oldsha)
            (self.out / f'{name}.json').write_text(json.dumps(report), encoding='utf-8')

    def fake_suite(self, *_args, **_kwargs):
        self.write_reports()
        return self.result()

    def run_suite(self):
        return capture.suite(self.exe, self.old, self.out)

    def edit_report(self, name, key, value):
        path = self.out / f'{name}.json'
        report = json.loads(path.read_text(encoding='utf-8'))
        report[key] = value
        path.write_text(json.dumps(report), encoding='utf-8')

    def test_exact_30_case_composition_reaches_real_inherited_command_chain(self):
        actual = {}

        def capture_commands(exe, previous, out, cases):
            actual.update(cases)
            self.write_reports()
            return self.result()

        # Execute the real composition layers while replacing only the terminal
        # native dispatcher. No smoke script or product process is started.
        self.native.side_effect = None
        from qualify_desktop import suite as real_desktop_suite
        self.native.side_effect = real_desktop_suite
        with patch.object(qualify_tray_bookmarks, 'run_cases', side_effect=capture_commands):
            result = self.run_suite()
        self.assertTrue(result['passed'])
        self.assertEqual((result['inherited_case_count'], result['native_case_count']), (29, 30))
        self.assertEqual(set(actual), updates.REQUIRED | {'capture_panel'})
        self.assertEqual(len(actual), 30)
        self.assertEqual(actual['capture_panel'], ('capture_panel_smoke.py', '--previous', self.old))
        self.assertEqual(actual['edge_history'], ('edge_history_ui_smoke.py', '--previous', self.old,
                         '--candidate-edge-menu', '.27', '--previous-edge-menu', '.26'))
        for name in ('performance_panel', 'appearance', 'music_lyrics', 'update_panel'):
            self.assertEqual(actual[name][-2:], ('--previous-preview', '26'))
        self.assertIn('--previous-has-appearance', actual['appearance'])
        self.assertIn('--previous-has-lyrics', actual['music_lyrics'])
        for name in ('music_import', 'music_panel'):
            self.assertIn('--previous-has-queue', actual[name])
        self.assertIn('--previous-has-wallpaper', actual['wallpaper_panel'])
        self.assertIn('--previous-reads-preference', actual['startup'])
        self.assertIn('--linked-series', actual['calendar'])
        self.assertEqual(actual['resources'], ('widget_resources_smoke.py', '--panel', 'recurring'))
        self.assertEqual((self.proof.read_bytes(), self.proof.stat().st_mtime_ns), self.manifest_before)
        self.assertEqual(self.modules['capture_panel_smoke'].validate_previous_hash.call_count, 2)
        self.modules['capture_panel_smoke'].validate_previous_hash.assert_called_with(
            self.oldsha, previous_proof=None, previous=self.old)
        self.assertEqual(result['run_scope'], 'candidate_regression')
        self.assertIs(result['release_qualification'], False)

    def test_exact_versions_reject_cross_level_suffix_and_release_line(self):
        for new, old in ((version(27), version(25)), (version(26), version(26)), (version(28), version(26)),
                         (version(26), version(27)), (version(27) + '-dev', version(26)),
                         (version(27), version(26) + '+local'),
                         ('HarborDesk Dock 0.6.1-preview.27', 'HarborDesk Dock 0.6.1-preview.26')):
            with self.subTest(new=new, old=old), self.assertRaises(ValueError):
                capture.validate_versions(new, old)

    def test_other_24_commands_match_the_26_composition_exactly(self):
        from qualify_desktop import suite as real_desktop_suite
        plans = []

        def collect(exe, previous, out, cases):
            plans.append(cases)
            return {}

        with patch.object(qualify_tray_bookmarks, 'run_cases', side_effect=collect):
            real_desktop_suite(self.exe, self.old, self.out, previous_has_desktop=True,
                               candidate_edge_menu='.26', previous_edge_menu='.25',
                               additional=updates.extra_cases(self.old))
            real_desktop_suite(self.exe, self.old, self.out, previous_has_desktop=True,
                               candidate_edge_menu='.27', previous_edge_menu='.26',
                               additional=capture.capture_cases(self.old))
        baseline, current = plans
        changed = {'edge_history', 'appearance', 'performance_panel', 'music_lyrics', 'update_panel'}
        self.assertEqual(len(set(baseline) - changed), 24)
        for name in set(baseline) - changed:
            with self.subTest(case=name):
                self.assertEqual(current[name], baseline[name])

    def test_wrong_actual_versions_stop_before_native_dispatch(self):
        self.probe.side_effect = [version(27), version(25)]
        with self.assertRaises(ValueError):
            self.run_suite()
        self.native.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_missing_manifest_cannot_be_replaced_by_first_attempt(self):
        self.proof.unlink()
        with self.assertRaises(FileNotFoundError):
            self.run_suite()
        self.probe.assert_not_called(); self.native.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_wrong_hash_rejected_before_any_executable_probe(self):
        self.old.write_bytes(b'unsealed rollback fixture')
        with self.assertRaises(ValueError):
            self.run_suite()
        self.probe.assert_not_called(); self.native.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_bad_manifest_version_hash_type_and_rejected_attempt_fail_before_probe(self):
        for fields in ({'version': version(25)}, {'released': False}, {'binary_sha256': 'bad'},
                       {'binary_sha256': 'F' * 64}, {'binary_sha256': None}, {'version': version(26) + '-dev'}):
            with self.subTest(fields=fields):
                self.proof.write_text(json.dumps({**self.manifest, **fields}), encoding='utf-8')
                with self.assertRaises(ValueError):
                    self.run_suite()
        self.probe.assert_not_called(); self.native.assert_not_called()

    def test_duplicate_or_bad_json_manifest_is_rejected(self):
        for raw in ('{"version":"' + version(26) + '","version":"' + version(26) + '"}',
                    '{broken', '[]', '{"n":NaN}', '{"n":Infinity}'):
            with self.subTest(raw=raw):
                self.proof.write_text(raw, encoding='utf-8')
                with self.assertRaises(ValueError):
                    self.run_suite()
        self.probe.assert_not_called(); self.native.assert_not_called()

    def test_same_binary_is_rejected_before_version_probe(self):
        self.exe.write_bytes(self.old.read_bytes())
        with self.assertRaises(ValueError):
            self.run_suite()
        self.probe.assert_not_called(); self.native.assert_not_called()

    def test_existing_evidence_is_never_overwritten(self):
        self.out.mkdir()
        sentinel = self.out / 'summary.json'
        sentinel.write_bytes(b'existing evidence')
        with self.assertRaises(ValueError):
            self.run_suite()
        self.assertEqual(sentinel.read_bytes(), b'existing evidence')
        self.probe.assert_not_called(); self.native.assert_not_called()

    def test_pending_adapter_stops_before_any_native_case(self):
        self.modules['dock_appearance_smoke'].parse_args.side_effect = SystemExit(2)
        with self.assertRaises(capture.ContractsPending) as raised:
            self.run_suite()
        self.assertFalse(raised.exception.status['ready'])
        self.assertFalse(raised.exception.status['checks']['appearance']['ready'])
        self.assertTrue(raised.exception.status['checks']['capture_panel']['ready'])
        self.native.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_capture_owner_hash_must_agree_with_actual_manifest(self):
        self.modules['capture_panel_smoke'].validate_previous_hash.side_effect = ValueError('pin differs')
        with self.assertRaises(ValueError):
            self.run_suite()
        self.native.assert_not_called()

    def test_missing_extra_and_collision_cannot_silently_replace_inherited_case(self):
        for change in ('missing', 'collision'):
            rows = updates.extra_cases(self.old, previous_preview=26)
            if change == 'missing':
                del rows['music_transport']
            else:
                rows['capture_panel'] = ('not-capture.py',)
            with self.subTest(change=change), patch.object(capture, 'extra_cases', return_value=rows), \
                    self.assertRaises(ValueError):
                capture.capture_cases(self.old)
        with self.assertRaises(ValueError):
            capture._unique([('capture_panel', 1), ('capture_panel', 2)])

    def test_result_missing_extra_wrong_hash_or_nonboolean_cannot_pass(self):
        variants = []
        result = self.result(); del result['cases']['capture_panel']; variants.append(result)
        result = self.result(); del result['cases']['frames']; variants.append(result)
        result = self.result(); result['cases']['duplicate'] = {'passed': True}; variants.append(result)
        result = self.result(); result['exe_sha256'] = self.oldsha; variants.append(result)
        result = self.result(); result['previous_sha256'] = self.sha; variants.append(result)
        result = self.result(); result['passed'] = 1; variants.append(result)
        result = self.result(); result['cases']['capture_panel']['passed'] = 1; variants.append(result)
        result = self.result(); result['cases']['frames']['passed'] = False; variants.append(result)
        for result in variants:
            with self.subTest(result=result), self.assertRaises(ValueError):
                capture._validate_result(result, self.out, self.sha, self.oldsha)

    def test_timeout_nonzero_or_abnormal_exit_cannot_hide_behind_passed(self):
        for fields in ({'exit_code': 1}, {'exit_code': False}, {'exit_code': None},
                       {'timed_out': True}, {'normal_exit': False}, {'stopped': False}):
            result = self.result()
            result['cases']['capture_panel'].update(fields)
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                capture._validate_result(result, self.out, self.sha, self.oldsha)

    def test_failed_native_result_is_preserved_without_claiming_success(self):
        failed = self.result()
        failed['passed'] = failed['cases']['capture_panel']['passed'] = False
        failed['cases']['capture_panel']['exit_code'] = 1
        def failed_suite(*_args, **_kwargs):
            self.write_reports()
            return failed
        self.native.side_effect = failed_suite
        result = self.run_suite()
        self.assertFalse(result['passed'])
        self.assertEqual(result['cases'], failed['cases'])

    def test_every_sensitive_report_must_identify_the_actual_pair_and_pass(self):
        self.write_reports()
        for name, (new_key, old_key, _new_version, _old_version, passed_key, _value) in capture.PAIR_REPORTS.items():
            original = (self.out / f'{name}.json').read_bytes()
            changes = [(new_key, version(26)), (old_key, version(25)), ('exe_sha256', self.oldsha),
                       ('previous_sha256', self.sha), (passed_key, False)]
            for key, value in changes:
                with self.subTest(case=name, key=key):
                    self.edit_report(name, key, value)
                    with self.assertRaises(ValueError):
                        capture._validate_result(self.result(), self.out, self.sha, self.oldsha)
                    (self.out / f'{name}.json').write_bytes(original)

    def test_explicit_pair_metadata_cannot_be_absent_or_from_26_suite(self):
        self.write_reports()
        for name in ('appearance', 'performance_panel', 'music_lyrics'):
            original = (self.out / f'{name}.json').read_bytes()
            for value in (25, '26', None):
                self.edit_report(name, 'previous_preview', value)
                with self.subTest(case=name, value=value), self.assertRaises(ValueError):
                    capture._validate_result(self.result(), self.out, self.sha, self.oldsha)
            (self.out / f'{name}.json').write_bytes(original)
        self.edit_report('edge_history', 'candidate_edge_menu_version', '.26')
        with self.assertRaises(ValueError):
            capture._validate_result(self.result(), self.out, self.sha, self.oldsha)

    def test_sensitive_report_failure_flags_and_errors_cannot_hide_behind_ok(self):
        self.write_reports()
        path = self.out / 'capture_panel.json'
        original = path.read_bytes()
        for key, value in (('passed', False), ('status', 'failed'), ('errors', ['close failed']), ('ok', 1)):
            self.edit_report('capture_panel', key, value)
            with self.subTest(key=key), self.assertRaises(ValueError):
                capture._validate_result(self.result(), self.out, self.sha, self.oldsha)
            path.write_bytes(original)

    def test_missing_duplicate_or_nonobject_sensitive_reports_fail(self):
        self.write_reports()
        path = self.out / 'capture_panel.json'
        original = path.read_bytes()
        path.unlink()
        with self.assertRaises(FileNotFoundError):
            capture._validate_result(self.result(), self.out, self.sha, self.oldsha)
        for raw in (b'{broken', b'[]', b'{"ok":true,"ok":true}', b'{"n":NaN}'):
            path.write_bytes(raw)
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                capture._validate_result(self.result(), self.out, self.sha, self.oldsha)
        path.write_bytes(original)

    def test_binary_mutation_during_run_fails(self):
        def mutate(*args, **kwargs):
            self.write_reports()
            self.exe.write_bytes(b'changed executable fixture')
            return self.result()

        self.native.side_effect = mutate
        with self.assertRaises(ValueError):
            self.run_suite()


class ContractAudit(unittest.TestCase):
    def test_ready_adapters_are_checked_without_running_products(self):
        modules = ready_modules()
        with patch.object(capture.importlib, 'import_module', side_effect=modules.__getitem__):
            status = capture.contract_status()
        self.assertTrue(status['ready'])
        self.assertFalse(status['gui_started'])
        self.assertFalse(status['product_executed'])
        for name, module in modules.items():
            module.parse_args.assert_called_once()
            if name != 'edge_history_ui_smoke' and name != 'update_panel_smoke':
                module.validate_versions.assert_called_once()

    def test_audit_collects_all_errors_instead_of_hiding_later_scripts(self):
        modules = ready_modules()
        modules['edge_history_ui_smoke'].parse_args.side_effect = SystemExit(2)
        modules['dock_appearance_smoke'].validate_versions.side_effect = ValueError('old pair only')
        modules['performance_panel_smoke'].required_checks = lambda _: {'preview24_menu_164_absent'}
        modules['update_panel_smoke'].run = lambda exe, old, live=None: None
        with patch.object(capture.importlib, 'import_module', side_effect=modules.__getitem__):
            status = capture.contract_status()
        self.assertEqual({name for name, row in status['checks'].items() if not row['ready']},
                         {'edge_history', 'appearance', 'performance_panel', 'update_panel'})
        self.assertTrue(status['checks']['music_lyrics']['ready'])
        self.assertTrue(status['checks']['capture_panel']['ready'])

    def test_ast_fallback_reads_update_argparse_without_executing_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'never-import.py'
            script.write_text("raise RuntimeError('do not execute')\np.add_argument('--previous-preview', type=int, choices=(25,26))\n")
            module = SimpleNamespace(__name__='update_panel_smoke', __file__=str(script))
            capture._parse_contract(module, ['--previous-preview', '26'])
            for source in ("p.add_argument('--previous', required=True)\n",
                           "p.add_argument('--previous-preview', choices=(24,25))\n",
                           "p.add_argument('--previous-preview')\np.add_argument('--previous-preview')\n"):
                script.write_text(source)
                with self.subTest(source=source), self.assertRaises(ValueError):
                    capture._parse_contract(module, ['--previous-preview', '26'])

    def test_report_audit_errors_never_copy_raw_paths(self):
        modules = ready_modules()
        modules['music_lyrics_ui_smoke'].parse_args.side_effect = OSError(r'C:\private\music\name.exe')
        with patch.object(capture.importlib, 'import_module', side_effect=modules.__getitem__):
            text = json.dumps(capture.contract_status())
        self.assertNotIn('private', text)
        self.assertNotIn('name.exe', text)


class LegacyUpdates(unittest.TestCase):
    def test_original_extra_commands_remain_identical_and_expansion_is_explicit(self):
        old = Path('previous.exe')
        original = updates.extra_cases(old)
        self.assertEqual(original['update_panel'], ('update_panel_smoke.py', '--previous', old))
        self.assertEqual(original['music_lyrics'][-2:], ('--previous-preview', '25'))
        expanded = updates.extra_cases(old, previous_preview=26)
        self.assertEqual(set(expanded), set(original))
        for name in ('performance_panel', 'appearance', 'music_lyrics', 'update_panel'):
            self.assertEqual(expanded[name][-2:], ('--previous-preview', '26'))
        for invalid in (24, 27, '26', True, None):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                updates.extra_cases(old, previous_preview=invalid)

    def test_26_suite_still_rejects_27_pair_and_keeps_frozen_25_hash_gate(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            candidate, previous = root / 'new.exe', root / 'old.exe'
            candidate.write_bytes(b'fixture new'); previous.write_bytes(b'fixture old')
            proof = root / '25.json'
            proof.write_text(json.dumps({'version': version(25), 'binary_sha256': updates._sha256(previous)}))
            with patch.object(updates, 'PREVIOUS_PROOF', proof), patch.object(
                updates, '_read_version', side_effect=[version(27), version(26)]
            ), patch.object(updates, 'desktop_suite') as native, self.assertRaises(ValueError):
                updates.suite(candidate, previous, root / 'output')
            native.assert_not_called()
            previous.write_bytes(b'wrong frozen bytes')
            with patch.object(updates, 'PREVIOUS_PROOF', proof), patch.object(updates, '_read_version') as probe, \
                    self.assertRaises(ValueError):
                updates.suite(candidate, previous, root / 'output')
            probe.assert_not_called()


class CaptureCli(unittest.TestCase):
    def test_named_positional_unicode_and_explicit_manifest_parse_identically(self):
        paths = ['解压 桌面/27.exe', '实际 回退/26.exe', '新 证据']
        positional = capture.parse_args(paths)
        named = capture.parse_args([paths[0], '--previous', paths[1], '--out', paths[2],
                                    '--previous-proof', '现有 封存/freeze.json'])
        self.assertEqual((positional.exe, positional.previous, positional.out), tuple(map(Path, paths)))
        self.assertEqual((named.exe, named.previous, named.out), tuple(map(Path, paths)))
        self.assertEqual(named.previous_proof, Path('现有 封存/freeze.json'))

    def test_incomplete_or_duplicate_arguments_are_rejected(self):
        for flags in ([], ['new.exe'], ['new.exe', 'old.exe'],
                      ['new.exe', 'old.exe', 'out', '--previous', 'another.exe'],
                      ['new.exe', 'old.exe', 'out', '--out', 'another'],
                      ['new.exe', '--check-contracts'], ['--check-contracts', '--previous-proof', 'proof.json']):
            with self.subTest(flags=flags), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                capture.parse_args(flags)

    def test_check_contracts_returns_pending_json_without_calling_suite(self):
        status = {'ready': False, 'product_executed': False, 'gui_started': False}
        output = io.StringIO()
        with patch.object(capture, 'contract_status', return_value=status), patch.object(capture, 'suite') as suite, \
                contextlib.redirect_stdout(output):
            self.assertEqual(capture.main(['--check-contracts']), 1)
        self.assertEqual(json.loads(output.getvalue()), status)
        suite.assert_not_called()

    def test_main_preserves_failure_and_does_not_claim_qualification(self):
        for error in (FileNotFoundError(r'C:\private\manifest'), capture.ContractsPending({'ready': False})):
            output = io.StringIO()
            with self.subTest(error=type(error).__name__), patch.object(capture, 'suite', side_effect=error), \
                    contextlib.redirect_stdout(output):
                self.assertEqual(capture.main(['new.exe', 'old.exe', 'new-output']), 1)
            proof = json.loads(output.getvalue())
            self.assertFalse(proof['passed'])
            self.assertNotIn('private', output.getvalue())

    def test_main_forwards_manifest_and_success_only_from_suite_result(self):
        output = io.StringIO()
        with patch.object(capture, 'suite', return_value={'passed': True}) as suite, contextlib.redirect_stdout(output):
            self.assertEqual(capture.main(['new.exe', 'old.exe', 'new-output', '--previous-proof', 'freeze.json']), 0)
        suite.assert_called_once_with(Path('new.exe'), Path('old.exe'), Path('new-output'), previous_proof=Path('freeze.json'))
        self.assertTrue(json.loads(output.getvalue())['passed'])


if __name__ == '__main__':
    unittest.main(verbosity=2)
