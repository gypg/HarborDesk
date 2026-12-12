"""Tests for the public .34 source identity and output guards."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import rebuild_source as replay


ARCHIVE = (Path(__file__).resolve().parents[2] / 'docs' / 'downloads'
           / 'HarborDock-cumulative34-development-source-1.zip')


class PublicArchive(unittest.TestCase):
    def test_archive_inventory_and_changed_file(self):
        with TemporaryDirectory() as tmp:
            out = Path(tmp) / 'new'
            src = replay.unpack(ARCHIVE, out)
            self.assertEqual(replay.inventory(src), (replay.FILES, replay.TREE_SHA))
            self.assertTrue((src / 'Cargo.lock').is_file())
            (src / 'Cargo.toml').write_bytes(b'changed')
            self.assertNotEqual(replay.inventory(src), (replay.FILES, replay.TREE_SHA))

    def test_same_size_tamper_refused_before_output(self):
        with TemporaryDirectory() as tmp:
            raw = bytearray(ARCHIVE.read_bytes())
            raw[len(raw) // 2] ^= 1
            archive = Path(tmp) / 'changed.zip'
            out = Path(tmp) / 'new'
            archive.write_bytes(raw)
            with self.assertRaisesRegex(ValueError, 'SHA-256'):
                replay.unpack(archive, out)
            self.assertFalse(out.exists())

    def test_existing_output_is_untouched(self):
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            marker = out / 'keep'
            marker.write_bytes(b'original')
            with self.assertRaises(FileExistsError):
                replay.unpack(ARCHIVE, out)
            self.assertEqual(list(out.iterdir()), [marker])
            self.assertEqual(marker.read_bytes(), b'original')


if __name__ == '__main__':
    unittest.main()
