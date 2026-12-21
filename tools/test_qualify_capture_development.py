"""开发 freeze 与发布回退的文件/命令/回执正反测；合成 EXE，从不启动产品。"""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import capture_panel_smoke as panel
import qualify_capture as capture
import qualify_desktop
import qualify_tray_bookmarks
import test_qualify_capture as fixtures
import update_panel_smoke as update


class DevelopmentProofs(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='CaptureProof-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.exe, self.old = self.root / '候选 27.exe', self.root / '回退 26.exe'
        self.exe.write_bytes(b'synthetic candidate: never executable')
        self.old.write_bytes(b'synthetic previous: never executable')
        self.sha, self.oldsha = capture._sha256(self.exe), capture._sha256(self.old)
        self.out = self.root / 'new-evidence'
        self.freeze = self.root / '封存 证明' / 'freeze.json'
        self.public = self.root / 'docs/validation/preview-26.json'
        self.portable = self.public.with_name('portable-26.json')
        self.document = dict(version=capture.PREVIOUS_VERSION, binary_sha256=self.oldsha,
                             source_commit='a' * 40)
        self.write(self.freeze, self.document)
        self.write(self.public, {**self.document, 'released': True, 'product_source_commit': 'a' * 40})
        self.enterContext(patch.object(capture, 'PREVIOUS_PROOF', self.public))
        self.enterContext(patch.object(panel, 'PREVIOUS_PROOF', self.public))
        self.enterContext(patch.object(panel, 'PORTABLE_PREVIOUS_PROOF', self.portable))
        self.enterContext(patch.object(update, 'ROOT', self.root))
        self.modules = fixtures.ready_modules()
        self.modules['capture_panel_smoke'].validate_previous_hash = panel.validate_previous_hash
        self.modules['update_panel_smoke'].previous_manifest = update.previous_manifest
        self.enterContext(patch.object(capture.importlib, 'import_module', side_effect=self.modules.__getitem__))
        self.probe = self.enterContext(patch.object(capture, '_read_version', side_effect=lambda path:
            capture.CANDIDATE_VERSION if path == self.exe else capture.PREVIOUS_VERSION))
        self.native = self.enterContext(patch.object(capture, 'desktop_suite', side_effect=self.dispatch))
        self.commands = {}
        self.development = True
        self.raw = None

    @staticmethod
    def write(path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')

    def result(self):
        return dict(passed=True, exe_sha256=self.sha, previous_sha256=self.oldsha,
                    cases={name: dict(passed=True, exit_code=0, normal_exit=True, timed_out=False, stopped=True)
                           for name in capture.REQUIRED})

    def dispatch(self, *_args, **kwargs):
        self.commands.update(kwargs.get('additional', {}))
        self.out.mkdir(exist_ok=True)
        selected = self.freeze if self.development else None
        for name, (new_key, old_key, new_version, old_version, pass_key, pass_value) in capture.PAIR_REPORTS.items():
            report = dict(exe_sha256=self.sha, previous_sha256=self.oldsha)
            report.update({new_key: new_version, old_key: old_version, pass_key: pass_value})
            if name in ('appearance', 'performance_panel', 'music_lyrics'):
                report['previous_preview'] = 26
            elif name == 'edge_history':
                report.update(candidate_edge_menu_version='.27', previous_edge_menu_version='.26')
            elif name == 'capture_panel':
                report.update(capture._scope(selected), previous_evidence=panel.validate_previous_hash(
                    self.oldsha, previous_proof=selected, previous=self.old),
                    previous_evidence_unchanged=True, binaries_unchanged=True)
            elif name == 'update_panel':
                report['previous_proof'] = update.previous_manifest(self.oldsha, previous_preview=26, previous_proof=selected)
            self.write(self.out / f'{name}.json', report)
        result = self.result()
        self.raw = json.dumps(result).encode('utf-8')
        (self.out / 'summary.json').write_bytes(self.raw)
        return result

    def run_suite(self):
        return capture.suite(self.exe, self.old, self.out,
                             previous_proof=self.freeze if self.development else None)

    def edit_report(self, name, fields):
        path = self.out / f'{name}.json'
        self.write(path, {**capture._read_json(path), **fields})

    def test_real_cli_contracts_accept_the_same_unicode_freeze_without_running_products(self):
        capture._check_contract('capture_panel', panel, previous_proof=self.freeze)
        capture._check_contract('update_panel', update, previous_proof=self.freeze)
        self.native.assert_not_called()
        self.probe.assert_not_called()

    def test_development_reaches_all_30_real_composition_commands_with_one_absolute_proof(self):
        before = self.freeze.read_bytes(), self.freeze.stat().st_mtime_ns
        self.public.unlink()  # Development must work without a fabricated release receipt.
        def terminal(exe, old, out, cases):
            self.commands.update(cases)
            return self.dispatch()
        self.native.side_effect = qualify_desktop.suite
        with patch.object(qualify_tray_bookmarks, 'run_cases', side_effect=terminal):
            result = self.run_suite()
        self.assertEqual(set(self.commands), capture.REQUIRED)
        self.assertEqual(len(self.commands), 30)
        self.assertEqual({key for key, args in self.commands.items() if '--previous-proof' in args},
                         {'capture_panel', 'update_panel'})
        for key in ('capture_panel', 'update_panel'):
            args = self.commands[key]
            self.assertEqual(args.count('--previous-proof'), 1)
            self.assertEqual(args[args.index('--previous-proof') + 1], self.freeze.resolve(strict=True))
        self.assertTrue(result['passed'])
        self.assertEqual(result['run_scope'], 'development_regression')
        self.assertIs(result['release_qualification'], False)
        self.assertEqual(result['previous_evidence']['category'], 'explicit_freeze_development')
        self.assertEqual(result['previous_proof_sha256'], capture._sha256(self.freeze))
        self.assertEqual(result['input_checkpoints'], ['before_version_probes', 'after_version_probes',
                         'before_native_dispatch', 'after_native_dispatch', 'after_report_validation'])
        self.assertEqual((self.out / 'native-summary.json').read_bytes(), self.raw)
        self.assertEqual(capture._read_json(self.out / 'summary.json'), result)
        self.assertEqual((self.freeze.read_bytes(), self.freeze.stat().st_mtime_ns), before)

    def test_default_public_mode_does_not_forward_freeze_and_remains_candidate_regression(self):
        self.development = False
        result = self.run_suite()
        self.assertEqual(result['run_scope'], 'candidate_regression')
        self.assertIs(result['release_qualification'], False)
        self.assertEqual(result['previous_evidence']['category'], 'public_validation')
        self.assertTrue(all('--previous-proof' not in args for args in self.commands.values()))

    def test_default_missing_public_proof_never_falls_back_to_a_nearby_freeze(self):
        self.development = False
        self.public.unlink()
        with self.assertRaises(FileNotFoundError):
            self.run_suite()
        self.native.assert_not_called()
        self.probe.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_default_rejected_or_mismatched_public_proof_is_not_a_development_run(self):
        self.development = False
        for fields in ({'released': False}, {'released': 1}, {'binary_sha256': 'b' * 64},
                       {'version': capture.CANDIDATE_VERSION}):
            self.write(self.public, {**self.document, **fields})
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.run_suite()
        self.probe.assert_not_called()
        self.native.assert_not_called()

    def test_explicit_freeze_stays_development_even_when_public_proof_is_different(self):
        self.write(self.public, {**self.document, 'binary_sha256': 'b' * 64})
        result = self.run_suite()
        self.assertEqual(result['run_scope'], 'development_regression')
        self.assertFalse(result['previous_evidence']['publication_evidence_checked'])

    def test_explicit_released_field_cannot_promote_a_freeze_to_publication(self):
        self.write(self.freeze, {**self.document, 'released': True})
        result = self.run_suite()
        self.assertEqual(result['run_scope'], 'development_regression')
        self.assertIs(result['release_qualification'], False)

    def test_freeze_requires_the_exact_filename_and_full_commit(self):
        wrong_name = self.freeze.with_name('preview-26.json')
        self.write(wrong_name, self.document)
        with self.assertRaises(ValueError):
            capture.suite(self.exe, self.old, self.out, previous_proof=wrong_name)
        for commit in (None, '', 'a' * 8, 'g' * 40, 'A' * 40, 1, True):
            self.write(self.freeze, {**self.document, 'source_commit': commit})
            with self.subTest(commit=commit), self.assertRaises(ValueError):
                self.run_suite()
        self.probe.assert_not_called()
        self.native.assert_not_called()

    def test_freeze_bad_version_hash_rejected_release_and_wrong_binary_stop_before_probes(self):
        for fields in ({'version': capture.CANDIDATE_VERSION}, {'binary_sha256': 'b' * 64},
                       {'binary_sha256': 'A' * 64}, {'binary_sha256': True}, {'released': False}, {'released': 1}):
            self.write(self.freeze, {**self.document, **fields})
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.run_suite()
        self.probe.assert_not_called()
        self.native.assert_not_called()

    def test_missing_directory_oversized_duplicate_and_invalid_freeze_are_rejected(self):
        self.freeze.unlink()
        with self.assertRaises(FileNotFoundError):
            self.run_suite()
        self.freeze.mkdir()
        with self.assertRaises(OSError):
            self.run_suite()
        self.freeze.rmdir()
        for raw in (b'[]', b'{broken', b'{"version":1,"version":2}', b'{"n":NaN}', b'\xff'):
            self.freeze.write_bytes(raw)
            with self.subTest(raw=raw), self.assertRaises((ValueError, UnicodeError)):
                self.run_suite()
        self.freeze.write_bytes(b' ' * (capture.REPORT_LIMIT + 1))
        with self.assertRaises(ValueError):
            self.run_suite()
        self.native.assert_not_called()
        self.probe.assert_not_called()

    def test_available_published_portable_receipt_must_match(self):
        self.development = False
        self.write(self.portable, {'extracted_portable': {'actual_extraction': True, 'exe_sha256': 'b' * 64}})
        with self.assertRaises(panel.Failure):
            self.run_suite()
        self.native.assert_not_called()

    def test_matching_portable_and_packaged_receipts_are_checked_and_unchanged(self):
        self.development = False
        receipt = dict(actual_extraction=True, exe_sha256=self.oldsha, product_commit='a' * 40)
        self.write(self.portable, dict(extracted_portable=receipt,
            extracted_cli={'--version': capture.PREVIOUS_VERSION}, rebuild_from_public_source_zip=dict(
                version=capture.PREVIOUS_VERSION, distributed_exe_sha256=self.oldsha,
                rebuilt_exe_sha256=self.oldsha, passed=True, binary_identical=True, product_source_commit='a' * 40)))
        self.write(self.old.parent / 'portable-receipt.json', receipt)
        result = self.run_suite()
        self.assertTrue(result['previous_evidence']['publication_evidence_checked'])
        self.assertEqual([row['kind'] for row in result['previous_evidence']['checks']],
                         ['repository_validation', 'published_portable_validation', 'extracted_portable_receipt'])

    def test_changed_proof_during_version_probes_stops_before_native_dispatch(self):
        def mutate(path):
            self.freeze.write_bytes(self.freeze.read_bytes() + b'\n')
            return capture.CANDIDATE_VERSION if path == self.exe else capture.PREVIOUS_VERSION
        self.probe.side_effect = mutate
        with self.assertRaisesRegex(ValueError, 'proof changed'):
            self.run_suite()
        self.native.assert_not_called()

    def test_changed_binary_during_version_probes_stops_before_native_dispatch(self):
        def mutate(path):
            self.old.write_bytes(b'changed binary')
            return capture.CANDIDATE_VERSION if path == self.exe else capture.PREVIOUS_VERSION
        self.probe.side_effect = mutate
        with self.assertRaisesRegex(ValueError, 'executable changed'):
            self.run_suite()
        self.native.assert_not_called()

    def test_proof_changed_by_contract_preflight_stops_before_native_dispatch(self):
        def audit(**_kwargs):
            self.freeze.write_bytes(self.freeze.read_bytes() + b'\n')
            return {'ready': True}
        with patch.object(capture, 'contract_status', side_effect=audit), self.assertRaisesRegex(ValueError, 'preflight proof differs'):
            self.run_suite()
        self.native.assert_not_called()

    def test_changed_proof_after_dispatch_preserves_raw_and_marks_development_failure(self):
        def mutate(*args, **kwargs):
            result = self.dispatch(*args, **kwargs)
            self.freeze.write_bytes(self.freeze.read_bytes() + b'\n')
            return result
        self.native.side_effect = mutate
        with self.assertRaisesRegex(ValueError, 'proof changed'):
            self.run_suite()
        result = capture._read_json(self.out / 'summary.json')
        self.assertFalse(result['passed'])
        self.assertEqual(result['run_scope'], 'development_regression')
        self.assertIs(result['release_qualification'], False)
        self.assertEqual((self.out / 'native-summary.json').read_bytes(), self.raw)

    def test_changed_rollback_after_dispatch_is_rejected(self):
        def mutate(*args, **kwargs):
            result = self.dispatch(*args, **kwargs)
            self.old.write_bytes(b'changed after dispatch')
            return result
        self.native.side_effect = mutate
        with self.assertRaisesRegex(ValueError, 'executable changed'):
            self.run_suite()
        self.assertFalse(capture._read_json(self.out / 'summary.json')['passed'])

    def test_missing_explicit_cli_or_runner_contract_stops_before_any_native_case(self):
        self.modules['capture_panel_smoke'].parse_args.side_effect = SystemExit(2)
        status = capture.contract_status(previous_proof=self.freeze)
        self.assertFalse(status['ready'])
        with self.assertRaises(capture.ContractsPending):
            self.run_suite()
        self.native.assert_not_called()
        self.modules['capture_panel_smoke'] = panel
        self.modules['update_panel_smoke'].run = lambda exe, old, *, previous_preview=25: None
        self.assertFalse(capture.contract_status(previous_proof=self.freeze)['ready'])

    def test_development_reports_cannot_claim_public_proof_or_release_qualification(self):
        def tamper(*args, **kwargs):
            result = self.dispatch(*args, **kwargs)
            self.edit_report('capture_panel', dict(run_scope='candidate_regression', release_qualification=True))
            return result
        self.native.side_effect = tamper
        with self.assertRaisesRegex(ValueError, 'scope differs'):
            self.run_suite()
        result = capture._read_json(self.out / 'summary.json')
        self.assertFalse(result['passed'])
        self.assertIs(result['release_qualification'], False)

    def test_both_child_reports_must_pin_the_selected_document_even_if_binary_is_same(self):
        self.dispatch()
        evidence = panel.validate_previous_hash(self.oldsha, previous_proof=self.freeze, previous=self.old)
        kwargs = dict(previous_evidence=evidence, previous_proof_sha256=capture._sha256(self.freeze), development=True)
        for name, key, change in (
            ('capture_panel', 'previous_evidence', {**evidence, 'checks': [dict(sha256='b' * 64)]}),
            ('capture_panel', 'previous_evidence_unchanged', False),
            ('capture_panel', 'release_qualification', 0),
            ('update_panel', 'previous_proof', dict(kind='published', version=capture.PREVIOUS_VERSION,
                binary_sha256=self.oldsha, document_sha256=capture._sha256(self.freeze))),
            ('update_panel', 'previous_proof', dict(kind='explicit_freeze', version=capture.PREVIOUS_VERSION,
                binary_sha256=self.oldsha, document_sha256='b' * 64)),
        ):
            path = self.out / f'{name}.json'
            original = path.read_bytes()
            self.edit_report(name, {key: change})
            with self.subTest(name=name, key=key), self.assertRaises(ValueError):
                capture._validate_result(self.result(), self.out, self.sha, self.oldsha, **kwargs)
            path.write_bytes(original)

    def test_failed_other_case_does_not_skip_proof_validation_of_passing_children(self):
        def tamper(*args, **kwargs):
            result = self.dispatch(*args, **kwargs)
            result['passed'] = result['cases']['frames']['passed'] = False
            self.edit_report('capture_panel', {'previous_evidence': {}})
            return result
        self.native.side_effect = tamper
        with self.assertRaisesRegex(ValueError, 'different rollback proof'):
            self.run_suite()

    def test_cli_preflight_failure_retains_the_explicit_development_classification(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            code = capture.main([str(self.exe), str(self.old), str(self.out),
                                 '--previous-proof', str(self.freeze.with_name('missing.json'))])
        self.assertEqual(code, 1)
        result = json.loads(output.getvalue())
        self.assertEqual(result['run_scope'], 'development_regression')
        self.assertIs(result['release_qualification'], False)
        self.assertFalse(result['passed'])
        self.native.assert_not_called()


if __name__ == '__main__':
    unittest.main(verbosity=2)
