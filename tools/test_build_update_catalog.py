import copy
from pathlib import Path
import tempfile
import unittest

from build_update_catalog import ROOT, advance, catalog, load, order


class UpdatePublicationTests(unittest.TestCase):
    # A shipped receipt is public, offline test data, independent of the working candidate.
    def setUp(self):
        self.proof = load(ROOT/'docs/validation/portable-24.json')
        self.version = '0.6.0-preview.24'

    def test_real_pair_contains_only_pinned_commit_and_archive_digests(self):
        entry = catalog(self.version, self.proof)
        self.assertEqual(set(entry), {'schema','repository','channel','version','artifact_commit','portable_sha256','source_sha256'})
        self.assertEqual(entry['portable_sha256'], self.proof['extracted_portable']['archives'][f'HarborDock-{self.version}-windows-x64-candidate.zip'])
        self.assertEqual(entry['artifact_commit'], self.proof['public_anonymous_readback']['artifact_commit'])

    def test_reject_unpinned_root_unverified_rebuild_missing_archives(self):
        for keys, value in ((('public_anonymous_readback','url_root'), 'https://example.invalid/'),
                (('rebuild_from_public_source_zip','binary_identical'),False), (('extracted_portable','actual_extraction'),False),
                (('public_anonymous_readback','archives'),{}), (('rebuild_from_public_source_zip','rebuilt_exe_sha256'),'0'*64)):
            proof = copy.deepcopy(self.proof); proof[keys[0]][keys[1]] = value
            with self.subTest(keys=keys), self.assertRaises(ValueError):
                catalog(self.version, proof)

    def test_idempotent_downgrade_and_replaced_same_version_keep_original_bytes(self):
        entry = catalog(self.version,self.proof)
        with tempfile.TemporaryDirectory() as d:
            target = Path(d)/'catalog.json'
            self.assertTrue(advance(target,entry)); initial = target.read_bytes(); timestamp = target.stat().st_mtime_ns
            self.assertFalse(advance(target,entry)); self.assertEqual(timestamp,target.stat().st_mtime_ns)
            for change in ({'version':'0.6.0-preview.9'}, {'artifact_commit':'c'*40}):
                with self.assertRaises(ValueError):
                    advance(target, {**entry,**change})
                self.assertEqual(target.read_bytes(), initial)
            self.assertTrue(advance(target,{**entry, 'version':'0.6.0-preview.100'}))

    def test_always_compare_numeric_components(self):
        self.assertLess(order('0.6.0-preview.9'),order('0.6.0-preview.10'))
        for version in ('0.6.0-preview.009','0.6.0-preview.18446744073709551616','0.6.0','0.6.0-preview.9/path'):
            with self.assertRaises(ValueError):
                order(version)


if __name__ == '__main__':
    unittest.main()
