from pathlib import Path
import unittest
from run_candidate import candidate_identity


class IdentityTests(unittest.TestCase):
    def proof(self):
        return dict(passed=True, version='HarborDesk Dock 0.6.0-preview.35',
                    exe_sha256='a' * 64, source_files=882, source_tree_sha256='b' * 64)

    def test_verified_public_rebuild_identity(self):
        self.assertEqual(candidate_identity(self.proof(), 'a' * 64), 'HarborDesk Dock 0.6.0-preview.35')

    def test_bare_next_version_is_supported(self):
        p = self.proof()
        p['version'] = '0.6.0-preview.36'
        self.assertEqual(candidate_identity(p, 'a' * 64), 'HarborDesk Dock 0.6.0-preview.36')

    def test_changed_binary_rejected(self):
        with self.assertRaisesRegex(ValueError, 'verified_candidate'):
            candidate_identity(self.proof(), 'c' * 64)

    def test_failed_or_missing_source_rejected(self):
        for key, value in (('passed', False), ('source_files', 0), ('source_tree_sha256', None),
                           ('source_tree_sha256', 'x' * 64)):
            with self.subTest(key=key, value=value):
                p = self.proof()
                p[key] = value
                with self.assertRaises(ValueError):
                    candidate_identity(p, 'a' * 64)

    def test_diagnostic_version_cannot_be_a_candidate(self):
        p = self.proof()
        p['version'] += ' DOCK-FRAME-ACTIVE diagnostic'
        with self.assertRaisesRegex(ValueError, 'verified_candidate'):
            candidate_identity(p, 'a' * 64)

    def test_original_26_can_be_read_without_rewriting_history(self):
        p = self.proof()
        p['version'] = 'HarborDesk Dock 0.6.0-preview.26'
        self.assertEqual(candidate_identity(p, 'a' * 64), p['version'])


if __name__ == '__main__':
    unittest.main()
