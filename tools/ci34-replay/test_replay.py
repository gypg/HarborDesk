"""Offline contract tests. Native boundary probes live in test_private_desktop.py."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from audit_counts import summarize
from catalog_targets import parse_artifacts
from report import clean_run, verified_run
from replay import (EXPECTED_TREE, apply_patches, inventory, passed, public_audit,
                    tree_digest, verify_baseline, write_json)


class Counts(unittest.TestCase):
    def audit(self, lines, targets=1):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'stdout.log').write_text('\n'.join(lines), encoding='utf-8')
            (root / 'stderr.log').write_text(''.join(
                f'     Running unittests src/lib.rs (C:/private/suite{i}.exe)\n'
                for i in range(targets)), encoding='utf-8')
            return summarize(root)

    def test_child_stdout_is_not_double_counted(self):
        audit = self.audit(['running 15 tests', 'running 1 test',
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s',
            'test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s'])
        self.assertEqual(audit['top_level_summary']['passed'], 15)
        self.assertEqual(audit['nested_summary']['passed'], 1)
        self.assertEqual(audit['raw_summary']['passed'], 16)

    def test_completed_child_does_not_hide_hung_parent(self):
        audit = self.audit(['running 15 tests', 'running 1 test',
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s'])
        self.assertEqual(audit['top_level_completed_targets'], 0)
        self.assertFalse(audit['all_reported_targets_completed'])

    def test_missing_target_is_incomplete(self):
        audit = self.audit(['running 0 tests',
            'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'], 2)
        self.assertFalse(audit['all_reported_targets_completed'])

    def test_no_started_tests_is_not_complete(self):
        self.assertFalse(self.audit([], 0)['all_reported_targets_completed'])

    def test_inconsistent_count_rejected(self):
        with self.assertRaisesRegex(ValueError, 'count mismatch'):
            self.audit(['running 2 tests',
                'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'])

    def test_failure_and_ignored_names_preserved(self):
        audit = self.audit(['running 2 tests', 'test broken ... FAILED',
            'test physical_only ... ignored',
            'test result: FAILED. 0 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s'])
        self.assertEqual(audit['failed_tests'][0]['name'], 'broken')
        self.assertEqual(audit['top_level_ignored'][0]['name'], 'physical_only')
        self.assertEqual(audit['top_level_summary']['failed'], 1)

    def test_public_counts_omit_machine_paths(self):
        audit = self.audit(['running 0 tests',
            'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'])
        self.assertNotIn('C:/private', json.dumps(public_audit(audit)))
        self.assertNotIn('executable', json.dumps(public_audit(audit)))

    def test_doctest_targets_are_counted_separately(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'stdout.log').write_text('running 1 test\ntest src/lib.rs - (line 3) ... ok\n'
                'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n', encoding='utf-8')
            (root / 'stderr.log').write_text('   Doc-tests harbor_fixture\n', encoding='utf-8')
            audit = summarize(root)
            self.assertTrue(audit['all_reported_targets_completed'])
            self.assertEqual(audit['reported_target_labels'], ['Doc-tests harbor_fixture'])


class Integrity(unittest.TestCase):
    def test_wrong_input_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'unrelated.rs').write_text('wrong', encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'exact 875-file'):
                verify_baseline(root)

    def test_inventory_algorithm_is_canonical(self):
        files = {'b.rs': 'b', 'a中文.rs': 'a'}
        expected = hashlib.sha256(json.dumps(sorted(files.items()), ensure_ascii=False,
                                 separators=(',', ':')).encode('utf-8')).hexdigest()
        self.assertEqual(tree_digest(files), expected)
        self.assertEqual(tree_digest(files), tree_digest(dict(reversed(list(files.items())))))

    def test_changed_tree_is_not_equal(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            path = root / 'source.rs'
            path.write_bytes(b'original')
            before = inventory(root)
            path.write_bytes(b'changed')
            self.assertNotEqual(before, inventory(root))

    def test_evidence_is_create_only(self):
        with tempfile.TemporaryDirectory() as name:
            path = Path(name) / 'receipt.json'
            write_json(path, {'old': 1})
            with self.assertRaises(FileExistsError):
                write_json(path, {'new': 2})
            self.assertEqual(json.loads(path.read_text('utf-8')), {'old': 1})

    def test_wrong_patch_hash_rejected_before_apply(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'change.patch').write_bytes(b'invalid')
            write_json(root / 'manifest.json', {'baseline_tree': EXPECTED_TREE,
                'baseline_files': 875, 'patches': [
                    {'path': 'change.patch', 'sha256': '0' * 64}]})
            with patch('replay.tree_digest', return_value=EXPECTED_TREE):
                with self.assertRaisesRegex(ValueError, 'Patch hash mismatch'):
                    apply_patches(root, root / 'manifest.json')

    def test_wrong_patch_baseline_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            write_json(root / 'manifest.json', {'baseline_tree': '0' * 64,
                                                'baseline_files': 875, 'patches': []})
            with self.assertRaisesRegex(ValueError, 'baseline mismatch'):
                apply_patches(root, root / 'manifest.json')

    def test_patch_path_escape_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            write_json(root / 'manifest.json', {'baseline_tree': EXPECTED_TREE,
                'baseline_files': 875, 'patches': [{'path': '../escape.patch', 'sha256': '0' * 64}]})
            with patch('replay.tree_digest', return_value=EXPECTED_TREE):
                with self.assertRaisesRegex(ValueError, 'Unsafe patch path'):
                    apply_patches(root, root / 'manifest.json')

    def test_incomplete_target_reports_observed_events_separately(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'stdout.log').write_text('running 2 tests\ntest before_hang ... ok\n', encoding='utf-8')
            (root / 'stderr.log').write_text('     Running unittests src/lib.rs (own.exe)\n', encoding='utf-8')
            audit = summarize(root)
            self.assertEqual(audit['top_level_summary']['passed'], 0)
            self.assertEqual(audit['observed_top_level_events']['ok'], 1)
            self.assertEqual(audit['unfinished_target_observed_events'][0]['name'], 'before_hang')


class Decision(unittest.TestCase):
    def test_artifact_catalog_separates_built_examples_from_test_harnesses(self):
        rows = [
            {'reason': 'compiler-artifact', 'target': {'name': 'fixture', 'kind': ['lib']},
             'profile': {'test': True}, 'executable': 'target/fixture.exe'},
            {'reason': 'compiler-artifact', 'target': {'name': 'example', 'kind': ['example']},
             'profile': {'test': False}, 'executable': 'target/example.exe'},
            {'reason': 'compiler-artifact', 'target': {'name': 'dependency', 'kind': ['lib']},
             'profile': {'test': False}, 'executable': None},
        ]
        tests, built = parse_artifacts('\n'.join(map(json.dumps, rows)))
        self.assertEqual(list(tests), ['fixture.exe'])
        self.assertEqual(list(built), ['example.exe'])

    def test_clean_run_requires_all_independent_gates(self):
        run = {'test_command_passed': True, 'natural_exit': True, 'isolation_checks_passed': True}
        audit = {'all_reported_targets_completed': True, 'top_level_completed_targets': 1,
                 'top_level_summary': {'failed': 0}}
        self.assertTrue(passed(run, audit, True))
        for key in run:
            with self.subTest(key=key):
                self.assertFalse(passed(dict(run, **{key: False}), audit, True))
        self.assertFalse(passed(run, audit, False))
        self.assertFalse(passed(run, dict(audit, all_reported_targets_completed=False), True))
        self.assertFalse(passed(run, dict(audit, top_level_completed_targets=0), True))
        self.assertFalse(passed(run, dict(audit, top_level_summary={'failed': 1}), True))

    def test_reviewed_manifest_matches_patches_and_baseline(self):
        here = Path(__file__).resolve().parent
        manifest = json.loads((here / 'manifest.json').read_text('utf-8'))
        self.assertEqual(manifest['baseline_tree'], EXPECTED_TREE)
        self.assertEqual(manifest['baseline_files'], 875)
        self.assertEqual(len(manifest['patches']), 8)
        self.assertEqual(len(manifest['files']), 23)
        for row in manifest['patches']:
            self.assertEqual(hashlib.sha256((here / row['path']).read_bytes()).hexdigest(), row['sha256'])


class EvidenceReadback(unittest.TestCase):
    def fixture(self, root):
        (root / 'stdout.log').write_text('running 1 test\ntest owned_case ... ok\n'
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n', encoding='utf-8')
        (root / 'stderr.log').write_text('     Running unittests src/lib.rs (own.exe)\n', encoding='utf-8')
        audit = summarize(root)
        receipt = {'logs': {name: hashlib.sha256((root / name).read_bytes()).hexdigest()
                           for name in ('stdout.log', 'stderr.log')},
                   'audit': public_audit(audit), 'passed': True, 'tested_tree_preserved': True,
                   'execution': {'exit_code': 0, 'natural_exit': True,
                       'test_command_passed': True, 'isolation_checks_passed': True,
                       'job_empty_before_close': True, 'job_empty_after_cleanup': True}}
        write_json(root / 'receipt.json', receipt)
        return receipt, audit

    def test_raw_log_readback_accepts_unchanged_success(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            self.fixture(root)
            receipt, audit = verified_run(root)
            self.assertTrue(clean_run(receipt, audit))

    def test_changed_log_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            self.fixture(root)
            (root / 'stdout.log').write_text('changed', encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'log hash mismatch'):
                verified_run(root)

    def test_forged_count_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            receipt, audit = self.fixture(root)
            receipt['audit']['top_level_summary']['passed'] = 99
            (root / 'receipt.json').write_text(json.dumps(receipt), encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'counts disagree'):
                verified_run(root)

    def test_zero_exit_with_lingering_child_is_not_clean(self):
        with tempfile.TemporaryDirectory() as name:
            receipt, audit = self.fixture(Path(name))
            receipt['execution']['natural_exit'] = False
            self.assertFalse(clean_run(receipt, audit))

    def test_forged_completion_events_and_labels_are_rejected(self):
        changes = {
            'all_reported_targets_completed': False,
            'pending_suites': [{'top_index': 1, 'declared_tests': 1}],
            'observed_top_level_events': {'ok': 99, 'FAILED': 0, 'ignored': 0},
            'reported_target_labels': ['different.exe'],
            'new_guard_tests_passed': 99,
            'failed_tests': ['invented_failure'],
        }
        for key, value in changes.items():
            with self.subTest(field=key), tempfile.TemporaryDirectory() as name:
                root = Path(name)
                receipt, _ = self.fixture(root)
                receipt['audit'][key] = value
                (root / 'receipt.json').write_text(json.dumps(receipt), encoding='utf-8')
                with self.assertRaisesRegex(ValueError, 'counts disagree'):
                    verified_run(root)

    def test_clean_run_rejects_zero_targets_even_if_saved_flags_say_complete(self):
        with tempfile.TemporaryDirectory() as name:
            receipt, audit = self.fixture(Path(name))
            audit['top_level_completed_targets'] = 0
            self.assertFalse(clean_run(receipt, audit))

    def test_zero_target_legacy_completion_claim_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'stdout.log').write_bytes(b'')
            (root / 'stderr.log').write_bytes(b'')
            audit = public_audit(summarize(root))
            audit['all_reported_targets_completed'] = True
            write_json(root / 'receipt.json', {
                'logs': {name: hashlib.sha256((root / name).read_bytes()).hexdigest()
                         for name in ('stdout.log', 'stderr.log')}, 'audit': audit})
            with self.assertRaisesRegex(ValueError, 'counts disagree'):
                verified_run(root)


if __name__ == '__main__':
    unittest.main()
