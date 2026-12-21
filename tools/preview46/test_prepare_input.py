"""Workspace/lock and current-payload adapter contracts."""
import unittest
import tomllib
import prepare_input as P


class Contracts(unittest.TestCase):
    def test_helper_uses_same_owned_profile_with_extended_environment_path(self):
        original = b'"""Real .38 clock on an owned non-input Desktop; bounded helper .39 handoff."""\nfrom pathlib import Path\nimport os\ndef main():\n    profile=Path("owned-profile")\n    env=os.environ.copy();env.update(LOCALAPPDATA=str(profile),APPDATA=str(profile),PYTHONUTF8="1")\n'
        changed = P.adapt_helper_profile(original)
        namespace = {}
        exec(compile(changed, 'helper-profile-adapter', 'exec'), namespace)
        class Resolved:
            def __init__(self, value):
                self.value = value
            def resolve(self):
                return self.value
        spell = namespace['profile_environment_path']
        self.assertEqual(spell(Resolved(r'C:\owned\deep-profile')), '\\\\?\\C:\\owned\\deep-profile')
        self.assertEqual(spell(Resolved(r'\\server\share\profile')), '\\\\?\\UNC\\server\\share\\profile')
        self.assertEqual(spell(Resolved(r'\\?\C:\owned\profile')), r'\\?\C:\owned\profile')
        self.assertIn(b'profile=Path("owned-profile")', changed)
        self.assertIn(b'LOCALAPPDATA=profile_value,APPDATA=profile_value', changed)
        self.assertIn(b'Real .45 clock', changed)
        with self.assertRaises(ValueError):
            P.adapt_helper_profile(changed)

    def test_original_worker_package_optimizations_are_manifest_only(self):
        original = [{'name': 'tests', 'program': 'cargo', 'args': ['test', '--workspace'], 'timeout_seconds': 1800},
                    {'name': 'native', 'program': 'python', 'args': ['batch_check.py'], 'timeout_seconds': 600}]
        result = P.configure_cargo_stages(original)
        self.assertEqual(original[0]['args'], ['test', '--workspace'])
        self.assertEqual(result[0]['args'], ['test', '--config', 'profile.dev.package.sha2.opt-level=3',
                         '--config', 'profile.dev.package.miniz_oxide.opt-level=3', '--workspace'])
        self.assertEqual(result[0]['timeout_seconds'], 1800)
        self.assertEqual(result[1], original[1])

    def test_only_installer_workspace_member_changes(self):
        original = b'[workspace]\nmembers = [\n    "crates/update-panel",\n]\ndefault-members = ["crates/update-panel"]\n[workspace.package]\nversion = "0.6.0-preview.45"\n'
        value = tomllib.loads(P.merge_workspace(original).decode())
        self.assertEqual(value['workspace']['members'], ['crates/update-panel', 'crates/update-installer'])
        self.assertEqual(value['workspace']['default-members'], ['crates/update-panel'])
        self.assertEqual(value['workspace']['package']['version'], '0.6.0-preview.45')
        with self.assertRaises(ValueError):
            P.merge_workspace(P.merge_workspace(original))

    def test_lock_merge_preserves_old_packages(self):
        header = '# lock\nversion = 4\n\n'
        old = header + '[[package]]\nname = "harbor-update-panel"\nversion = "0.1.0"\ndependencies = ["shared"]\n\n[[package]]\nname = "shared"\nversion = "1.0.0"\nchecksum = "stable"\n\n'
        new = header + '[[package]]\nname = "harbor-update-panel"\nversion = "0.1.0"\ndependencies = ["shared", "harbor-update-installer"]\n\n[[package]]\nname = "shared"\nversion = "1.0.0"\nchecksum = "stable"\n\n[[package]]\nname = "harbor-update-installer"\nversion = "0.1.0"\ndependencies = ["shared"]\n\n'
        merged, added = P.merge_lock(old.encode(), new.encode(), [('harbor-update-installer', '0.1.0')])
        self.assertEqual(added, [('harbor-update-installer', '0.1.0')])
        self.assertIn('checksum = "stable"', merged.decode())
        with self.assertRaises(ValueError):
            P.merge_lock(old.encode(), new.encode(), [])

    def test_current_versions_are_adapted_without_algorithm_changes(self):
        original = b'let old = "0.6.0-preview.38"; let new = "0.6.0-preview.39"; let bytes = hash_file(input)?;'
        result = P.adapt_qa_versions(original, 'crates/update-panel/src/loopback_qa.rs')
        self.assertEqual(result, b'let old = "0.6.0-preview.45"; let new = "0.6.0-preview.46"; let bytes = hash_file(input)?;')
        with self.assertRaises(ValueError):
            P.adapt_qa_versions(result, 'crates/update-panel/src/loopback_qa.rs')

    def test_old_worker_dock_version_does_not_replace_cumulative_version(self):
        header = '# lock\nversion = 4\n\n'
        panel = '[[package]]\nname = "harbor-update-panel"\nversion = "0.1.0"\ndependencies = []\n\n'
        old = header + panel + '[[package]]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.45"\n\n'
        worker = header + panel + '[[package]]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.39"\n\n'
        merged, added = P.merge_lock(old.encode(), worker.encode(), [])
        self.assertEqual(added, [])
        self.assertIn('0.6.0-preview.45', merged.decode())
        self.assertNotIn('0.6.0-preview.39', merged.decode())
        with self.assertRaises(ValueError):
            P.merge_lock(old.encode(), worker.replace('0.6.0-preview.39', '0.6.0-preview.37').encode(), [])


if __name__ == '__main__':
    unittest.main()
