"""Contract tests for source lineage and raw-artifact report readback."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

from audit_counts import summarize
from replay import inventory, public_audit, sha, tree_digest, write_json
from report import fixture_teardown, verified_fixture_source, verified_target_catalog


class FixtureTeardown(unittest.TestCase):
    def test_natural_empty_job_is_reported_as_success(self):
        receipt = {'execution': {'natural_exit': True, 'job_empty_before_close': True,
            'remaining_owned_processes': 0, 'remaining_owned_image_names': []}}
        result = fixture_teardown(Path('new-fixtures'), receipt)
        self.assertEqual(result['status'], 'natural_exit_with_empty_job')
        self.assertEqual(result['attribution'], 'not_applicable')
        self.assertEqual(result['remaining_owned_processes'], 0)

    def test_residual_owned_process_identity_is_preserved(self):
        receipt = {'execution': {'natural_exit': False, 'job_empty_before_close': False,
            'remaining_owned_processes': 1, 'remaining_owned_image_names': ['owned_child.exe']}}
        result = fixture_teardown(Path('failed-fixtures'), receipt)
        self.assertEqual(result['status'], 'failed_job_not_empty_after_5s')
        self.assertEqual(result['remaining_process_identity'], 'recorded_owned_image_names')
        self.assertEqual(result['remaining_owned_image_names'], ['owned_child.exe'])
        self.assertEqual(result['attribution'], 'undetermined')

    def test_timeout_does_not_invent_a_lingering_child(self):
        receipt = {'execution': {'natural_exit': False, 'job_empty_before_close': True,
            'termination_reason': 'log_idle_timeout', 'remaining_owned_processes': 0}}
        result = fixture_teardown(Path('timeout-fixtures'), receipt)
        self.assertEqual(result['status'], 'terminated_log_idle_timeout')
        self.assertEqual(result['remaining_process_identity'], 'no_remaining_owned_processes')


class FixtureProvenance(unittest.TestCase):
    def fixture(self, root):
        folder = root / 'fixtures'
        source = folder / 'source'
        (source / 'src').mkdir(parents=True)
        (source / 'src/lib.rs').write_bytes(b'unchanged product source\n')
        baseline = inventory(source)
        (source / 'src/test_thread.rs').write_bytes(b'new test-only guard\n')
        actual = inventory(source)
        patch = root / 'patches/001.patch'
        patch.parent.mkdir()
        patch.write_bytes(b'reviewed test-only patch bytes\n')
        spec = {'baseline_tree': tree_digest(baseline), 'baseline_files': len(baseline),
            'after_tree': tree_digest(actual), 'after_files': len(actual),
            'patches': [{'path': 'patches/001.patch', 'sha256': sha(patch)}],
            'files': [{'path': 'src/test_thread.rs', 'before_sha256': None,
                       'after_sha256': actual['src/test_thread.rs']}]}
        manifest = root / 'manifest.json'
        write_json(manifest, spec)
        receipt = {'patches': copy.deepcopy(spec), 'baseline_tree': spec['baseline_tree'],
            'baseline_preserved': True, 'tested_tree_preserved': True,
            'tested_tree': spec['after_tree'], 'tested_files': spec['after_files']}
        return baseline, folder, receipt, manifest

    def test_exact_source_and_reviewed_patch_are_accepted(self):
        with tempfile.TemporaryDirectory() as name:
            baseline, folder, receipt, manifest = self.fixture(Path(name))
            spec = verified_fixture_source(baseline, folder, receipt, manifest)
            self.assertEqual(spec['after_files'], 2)
            self.assertEqual(len(spec['files']), 1)

    def test_changed_test_source_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            baseline, folder, receipt, manifest = self.fixture(Path(name))
            (folder / 'source/src/test_thread.rs').write_bytes(b'changed guard\n')
            with self.assertRaisesRegex(ValueError, 'recorded tested tree'):
                verified_fixture_source(baseline, folder, receipt, manifest)

    def test_forged_manifest_or_changed_patch_are_rejected(self):
        for changed_patch in (False, True):
            with self.subTest(changed_patch=changed_patch), tempfile.TemporaryDirectory() as name:
                root = Path(name)
                baseline, folder, receipt, manifest = self.fixture(root)
                if changed_patch:
                    (root / 'patches/001.patch').write_bytes(b'changed patch bytes\n')
                else:
                    receipt['patches']['files'] = []
                with self.assertRaisesRegex(ValueError, 'reviewed manifest|patch hash mismatch'):
                    verified_fixture_source(baseline, folder, receipt, manifest)


class TargetReadback(unittest.TestCase):
    def fixture(self, root):
        observed, catalog = root / 'observed', root / 'catalog'
        observed.mkdir()
        catalog.mkdir()
        (observed / 'stdout.log').write_text('running 1 test\ntest owned_case ... ok\n'
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n',
            encoding='utf-8')
        (observed / 'stderr.log').write_text(
            '     Running unittests src/lib.rs (owned_fixture.exe)\n', encoding='utf-8')
        audit = summarize(observed)
        execution = {'test_command_passed': True, 'isolation_checks_passed': True,
                     'natural_exit': True, 'job_empty_before_close': True}
        receipt = {'audit': public_audit(audit), 'execution': execution}
        write_json(observed / 'receipt.json', receipt)
        artifact = {'reason': 'compiler-artifact', 'target': {'name': 'owned_fixture', 'kind': ['lib']},
            'profile': {'test': True}, 'executable': 'target/owned_fixture.exe'}
        (catalog / 'stdout.log').write_text(json.dumps(artifact) + '\n', encoding='utf-8')
        (catalog / 'stderr.log').write_bytes(b'')
        saved = {'observed_receipt_sha256': sha(observed / 'receipt.json'),
            'log_sha256': {name: sha(catalog / name) for name in ('stdout.log', 'stderr.log')},
            'execution': execution, 'source_preserved': True,
            'expected_test_targets': 1, 'reported_test_targets': 1, 'completed_test_targets': 1,
            'not_started': [], 'unexpected': [], 'duplicates': [],
            'test_targets': [{'name': 'owned_fixture', 'kind': ['lib'],
                             'executable_name': 'owned_fixture.exe'}],
            'build_only_targets': [], 'all_expected_targets_completed': True}
        write_json(catalog / 'target-audit.json', saved)
        return observed, catalog, receipt, audit, saved

    def test_raw_artifacts_match_the_completed_target(self):
        with tempfile.TemporaryDirectory() as name:
            observed, catalog, receipt, audit, _ = self.fixture(Path(name))
            result = verified_target_catalog(catalog, observed, receipt, audit)
            self.assertTrue(result['all_expected_targets_completed'])
            self.assertEqual(result['completed_test_targets'], 1)

    def test_forged_target_count_is_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            observed, catalog, receipt, audit, saved = self.fixture(Path(name))
            saved['expected_test_targets'] = 99
            (catalog / 'target-audit.json').write_text(json.dumps(saved), encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'raw artifacts: expected_test_targets'):
                verified_target_catalog(catalog, observed, receipt, audit)

    def test_forged_target_labels_and_completion_are_rejected(self):
        changes = {'not_started': ['missing.exe'], 'duplicates': ['owned_fixture.exe'],
                   'test_targets': [], 'all_expected_targets_completed': False}
        for key, value in changes.items():
            with self.subTest(field=key), tempfile.TemporaryDirectory() as name:
                observed, catalog, receipt, audit, saved = self.fixture(Path(name))
                saved[key] = value
                (catalog / 'target-audit.json').write_text(json.dumps(saved), encoding='utf-8')
                with self.assertRaisesRegex(ValueError, 'raw artifacts: ' + key):
                    verified_target_catalog(catalog, observed, receipt, audit)


if __name__ == '__main__':
    unittest.main()
