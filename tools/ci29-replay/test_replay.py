"""Regression checks for nested counting, incomplete runs, and archive traversal."""
from pathlib import Path
import tempfile
import unittest
import zipfile

from audit_counts import summarize
from replay import extract_base, verify_tree


class Counts(unittest.TestCase):
    def report(self, lines, targets=1):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'stdout.log').write_text('\n'.join(lines), encoding='utf-8')
            (root / 'stderr.log').write_text(''.join(
                f'     Running unittests src/lib.rs (target/suite{i}.exe)\n'
                for i in range(targets)), encoding='utf-8')
            return summarize(root)

    def test_inherited_child_stdout_is_counted_separately(self):
        result = self.report([
            'running 15 tests', 'running 1 test',
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s',
            'test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s'])
        self.assertEqual(result['top_level_summary']['passed'], 15)
        self.assertEqual(result['nested_summary']['passed'], 1)
        self.assertEqual(result['raw_summary']['passed'], 16)
        self.assertEqual(result['top_level_summary']['filtered_out'], 0)
        self.assertTrue(result['all_reported_targets_completed'])

    def test_completed_child_does_not_hide_hung_parent(self):
        result = self.report([
            'running 15 tests', 'running 1 test',
            'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s'])
        self.assertEqual(result['top_level_completed_targets'], 0)
        self.assertEqual(result['nested_summary']['passed'], 1)
        self.assertFalse(result['all_reported_targets_completed'])

    def test_missing_target_is_incomplete_even_with_clean_summary(self):
        result = self.report([
            'running 0 tests',
            'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'],
            targets=2)
        self.assertFalse(result['all_reported_targets_completed'])

    def test_inconsistent_declared_count_is_rejected(self):
        with self.assertRaises(ValueError):
            self.report(['running 2 tests',
                'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'])


class BaselineIntegrity(unittest.TestCase):
    def test_archive_cannot_escape_baseline(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            archive = root / 'input.zip'
            with zipfile.ZipFile(archive, 'w') as stream:
                stream.writestr('repo/../outside.txt', 'unexpected')
            baseline = root / 'baseline'
            baseline.mkdir()
            with self.assertRaises(ValueError):
                extract_base(archive, baseline)
            self.assertFalse((root / 'outside.txt').exists())

    def test_unlisted_files_are_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / 'unexpected.rs').write_text('changed', encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'unexpected.rs'):
                verify_tree(root, {})


if __name__ == '__main__':
    unittest.main()
