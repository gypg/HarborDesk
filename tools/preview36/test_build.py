"""Contracts for the reviewed .36 overlay and atomic integration."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import build


class BuildContracts(unittest.TestCase):
    def test_overlay_has_exact_seven_paths_and_unique_sha256(self):
        self.assertEqual(len(build.OVERLAY), 7)
        self.assertEqual(sum(old is None for old, _ in build.OVERLAY.values()), 3)
        self.assertEqual(len({new for _, new in build.OVERLAY.values()}), 7)
        for old, new in build.OVERLAY.values():
            self.assertRegex(new, r"^[0-9a-f]{64}$")
            if old is not None:
                self.assertRegex(old, r"^[0-9a-f]{64}$")

    def test_atomic_replace_is_exact_and_leaves_no_temporary_file(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "nested/config.json"
            build.atomic_bytes(path, b"first\n")
            build.atomic_bytes(path, b"second\n")
            self.assertEqual(path.read_bytes(), b"second\n")
            self.assertEqual(list(path.parent.iterdir()), [path])

    def test_version_bump_requires_both_exact_35_anchors(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root)
            manifest = source / "crates/dock-preview/Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text('version = "0.6.0-preview.35"\n', encoding="utf8")
            (source / "Cargo.lock").write_text('name = "harbor-dock-preview"\nversion = "0.6.0-preview.35"\n', encoding="utf8")
            build.bump_version(source)
            self.assertIn(build.VERSION, manifest.read_text("utf8"))
            self.assertIn(build.VERSION, (source / "Cargo.lock").read_text("utf8"))
            with self.assertRaisesRegex(ValueError, "Unexpected version anchor"):
                build.bump_version(source)

    def test_changed_frozen_baseline_is_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            with self.assertRaisesRegex(ValueError, "frozen .35"):
                build.check_overlay(Path(root), Path(root))

    def test_outside_whitelist_change_is_rejected_before_preparation(self):
        with tempfile.TemporaryDirectory() as root:
            base, candidate = Path(root) / "base", Path(root) / "candidate"
            base.mkdir()
            candidate.mkdir()
            (base / "keep.txt").write_bytes(b"frozen")
            (candidate / "keep.txt").write_bytes(b"changed")
            before = build.inventory(base)
            with patch.object(build, "BASE_FILES", 1), patch.object(build, "BASE_TREE", build.tree_digest(before)), patch.object(build, "OVERLAY", {}):
                with self.assertRaisesRegex(ValueError, "Outside-whitelist"):
                    build.check_overlay(base, candidate)

    def test_unreviewed_overlay_bytes_are_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            base, candidate = Path(root) / "base", Path(root) / "candidate"
            base.mkdir()
            candidate.mkdir()
            (candidate / "new.rs").write_bytes(b"changed")
            with patch.object(build, "BASE_FILES", 0), patch.object(build, "BASE_TREE", build.tree_digest({})), patch.object(build, "OVERLAY", {"new.rs": (None, hashlib.sha256(b"reviewed").hexdigest())}):
                with self.assertRaisesRegex(ValueError, "Unreviewed overlay"):
                    build.check_overlay(base, candidate)


if __name__ == "__main__":
    unittest.main()
