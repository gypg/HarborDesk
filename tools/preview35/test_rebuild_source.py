"""Check the public .35 source identity, tamper rejection and output preservation."""
from pathlib import Path
from tempfile import TemporaryDirectory
import os
import unittest
from unittest.mock import patch

import rebuild_source as replay


ARCHIVE = (Path(__file__).resolve().parents[2] / 'docs' / 'downloads'
           / 'HarborDock-preview35-development-source-1.zip')


class PublicArchive(unittest.TestCase):
    def test_build_environment_pins_parallelism_and_removes_inherited_ports(self):
        with TemporaryDirectory() as temporary, patch.dict(os.environ, {
            'RUST_TEST_THREADS': '64', 'CARGO_BUILD_JOBS': '64',
            'RUSTFLAGS': 'inherited', 'HARBOR_APPEARANCE_TEST_MODE': 'inherited',
        }):
            root = Path(temporary)
            env = replay.build_environment(root)
            self.assertEqual(env['RUST_TEST_THREADS'], '2')
            self.assertEqual(env['CARGO_BUILD_JOBS'], '2')
            self.assertNotIn('RUSTFLAGS', env)
            self.assertNotIn('HARBOR_APPEARANCE_TEST_MODE', env)
            for key in ('APPDATA', 'LOCALAPPDATA', 'TEMP'):
                self.assertTrue(Path(env[key]).is_dir())
                self.assertEqual(Path(env[key]).parent, root)

    def test_archive_inventory_and_changed_file(self):
        with TemporaryDirectory() as temporary:
            source = replay.unpack(ARCHIVE, Path(temporary) / 'new')
            self.assertEqual(replay.inventory(source), (replay.FILES, replay.TREE_SHA))
            manifest = (source / 'crates/dock-preview/Cargo.toml').read_text('utf-8')
            self.assertIn('version = "0.6.0-preview.35"', manifest)
            (source / 'Cargo.toml').write_bytes(b'changed')
            self.assertNotEqual(replay.inventory(source), (replay.FILES, replay.TREE_SHA))

    def test_same_size_tamper_refused_before_output(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            raw = bytearray(ARCHIVE.read_bytes())
            raw[len(raw) // 2] ^= 1
            archive, output = root / 'changed.zip', root / 'new'
            archive.write_bytes(raw)
            with self.assertRaisesRegex(ValueError, 'SHA-256'):
                replay.unpack(archive, output)
            self.assertFalse(output.exists())

    def test_existing_output_is_untouched(self):
        with TemporaryDirectory() as temporary:
            output = Path(temporary)
            marker = output / 'keep'
            marker.write_bytes(b'original')
            with self.assertRaises(FileExistsError):
                replay.unpack(ARCHIVE, output)
            self.assertEqual(list(output.iterdir()), [marker])
            self.assertEqual(marker.read_bytes(), b'original')


if __name__ == '__main__':
    unittest.main()
