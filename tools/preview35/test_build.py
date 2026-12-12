"""Small deterministic contracts for .35 reconstruction."""
import json
from pathlib import Path
import tempfile
import unittest

import build


class VersionReconstruction(unittest.TestCase):
    def fixture(self, root):
        (root / 'crates/dock-preview').mkdir(parents=True)
        (root / 'crates/dock-preview/Cargo.toml').write_text(
            '[package]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.34"\n', encoding='utf-8')
        (root / 'Cargo.lock').write_text('[[package]]\nname = "harbor-dock-preview"\n'
            'version = "0.6.0-preview.34"\n\n[[package]]\nname = "unchanged"\nversion = "1.0.0"\n',
            encoding='utf-8')

    def test_manifest_and_only_matching_lock_package_change(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            self.fixture(root)
            build.bump_version(root)
            self.assertIn('version = "0.6.0-preview.35"',
                          (root / 'crates/dock-preview/Cargo.toml').read_text('utf-8'))
            lock = (root / 'Cargo.lock').read_text('utf-8')
            self.assertEqual(lock.count('0.6.0-preview.35'), 1)
            self.assertIn('name = "unchanged"\nversion = "1.0.0"', lock)
            self.assertFalse(list(root.rglob('*.preview35-new')))

    def test_unexpected_manifest_version_is_rejected_before_writing(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            self.fixture(root)
            manifest = root / 'crates/dock-preview/Cargo.toml'
            manifest.write_text('[package]\nversion = "unexpected"\n', encoding='utf-8')
            before = manifest.read_bytes()
            with self.assertRaisesRegex(ValueError, 'Unexpected Dock version'):
                build.bump_version(root)
            self.assertEqual(manifest.read_bytes(), before)

    def test_wrong_original_source_is_rejected_before_copying(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            source, out = root / 'wrong-source', root / 'out'
            source.mkdir()
            out.mkdir()
            (source / 'Cargo.toml').write_bytes(b'wrong source')
            with self.assertRaisesRegex(ValueError, 'exact 875-file'):
                build.prepare(source, out, {})
            self.assertEqual(list(out.iterdir()), [])

    def test_actual_patch_and_fixture_manifest_match_the_pins(self):
        pins = json.loads((build.HERE / 'source-pins.json').read_text('utf-8'))
        self.assertEqual(build.sha(build.HERE / 'appearance.patch'), pins['appearance_patch_sha256'])
        self.assertEqual(build.sha(build.HERE.parent / 'ci34-replay/manifest.json'),
                         pins['ime_manifest_sha256'])
        self.assertEqual(pins['files'], 882)
        self.assertEqual(len(pins['changes_from_34']), 27)


if __name__ == '__main__':
    unittest.main()
