"""Small byte fixtures test transactions; real .33/.34 trees have separate receipts."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import music_fix as fix
import music_cumulative_contract as contract


class ApplyIntoTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="music-cumulative-test-")
        self.root = Path(self.temp.name).resolve()
        self.assertTrue(self.root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
        self.assertTrue(self.root.name.startswith("music-cumulative-test-"))
        self.addCleanup(self.temp.cleanup)
        self.source = self.root / "新累积源码"
        self.source.mkdir()
        public_patch = contract.public_files(["music-hidden-only.patch"])["music-hidden-only.patch"]
        self.before, self.after = {}, {}
        for name, (old, new) in fix._patch_parts(public_patch).items():
            self.before[name] = b"fixture-prefix\n" + old + b"fixture-tail\n"
            self.after[name] = b"fixture-prefix\n" + new + b"fixture-tail\n"
            target = self.source / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(self.before[name])
        self.product = self.source / "crates/dock-preview/Cargo.toml"
        self.product.parent.mkdir(parents=True)
        self.product.write_bytes(b'[package]\nname="fixture"\nversion="0.6.0-preview.34+taskbar-entry.1"\n')
        for name in ("Cargo.lock", "Cargo.toml", "邻接文件.txt"):
            (self.source / name).write_bytes(b"original neighbor\r\n")
        # Only fixture hash vectors are substituted. The real patch hash and
        # public-kit verification remain active, and real-tree tests use pins.
        for attr, rows in (("BEFORE", self.before), ("AFTER", self.after)):
            change = patch.object(fix, attr, {n: contract.digest(b) for n, b in rows.items()})
            change.start()
            self.addCleanup(change.stop)
        self.original = fix.inventory(self.source)

    def test_public_contract_pins_original31_inputs(self):
        baseline = json.loads(contract.public_files(["baselines.json"])["baselines.json"])
        self.assertEqual(contract.BEFORE, baseline["versions"]["0.6.0-preview.31"]["before"])
        self.assertEqual(contract.AFTER, baseline["versions"]["0.6.0-preview.31"]["after"])

    def test_dry_run_writes_nothing_and_predicts_actual_tree(self):
        stamps = {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in self.source.rglob("*")}
        siblings = list(self.root.iterdir())
        planned = fix.apply_into(self.source, dry_run=True)
        self.assertTrue(planned["dry_run"])
        self.assertFalse(planned["applied"])
        self.assertEqual(fix.inventory(self.source), self.original)
        self.assertEqual(stamps, {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in stamps})
        self.assertEqual(list(self.root.iterdir()), siblings)
        actual = fix.apply_into(self.source)
        self.assertEqual(planned["after_source_digest"], actual["after_source_digest"])

    def test_only_two_files_change_and_neighbors_keep_identity(self):
        neighbors = {p: (p.read_bytes(), p.stat().st_ino, p.stat().st_mtime_ns)
                     for p in self.source.rglob("*") if p.is_file()
                     and p.relative_to(self.source).as_posix() not in fix.BEFORE}
        result = fix.apply_into(self.source)
        self.assertTrue(result["applied"])
        self.assertEqual(result["changed_files"], sorted(self.before))
        self.assertEqual(result["source_version"], "0.6.0-preview.34+taskbar-entry.1")
        for name, data in self.after.items():
            self.assertEqual((self.source / name).read_bytes(), data)
        for p, stamp in neighbors.items():
            self.assertEqual((p.read_bytes(), p.stat().st_ino, p.stat().st_mtime_ns), stamp)
        self.assertEqual(list(self.root.iterdir()), [self.source])
        self.assertNotIn(str(self.root), json.dumps(result))

    def test_unknown_missing_and_already_fixed_inputs_are_refused(self):
        target = self.source / next(iter(self.before))
        original = target.read_bytes()
        for mode in ("tamper", "missing"):
            with self.subTest(mode=mode):
                if mode == "missing":
                    target.unlink()
                else:
                    target.write_bytes(original + b"tamper")
                snapshot = fix.inventory(self.source)
                with self.assertRaises((ValueError, FileNotFoundError)):
                    fix.apply_into(self.source)
                self.assertEqual(fix.inventory(self.source), snapshot)
                target.write_bytes(original)
        fix.apply_into(self.source)
        snapshot = fix.inventory(self.source)
        with self.assertRaisesRegex(ValueError, "input SHA256"):
            fix.apply_into(self.source)
        self.assertEqual(fix.inventory(self.source), snapshot)

    def test_second_replace_failure_rolls_back_first(self):
        original_replace, calls = fix._replace, []
        def replace(source, destination):
            calls.append(source.name)
            if source.name == "new-1":
                raise OSError("injected second replacement failure")
            original_replace(source, destination)
        with patch.object(fix, "_replace", side_effect=replace):
            with self.assertRaisesRegex(OSError, "second replacement"):
                fix.apply_into(self.source)
        self.assertEqual(calls, ["new-0", "new-1", "old-0"])
        self.assertEqual(fix.inventory(self.source), self.original)
        self.assertEqual(list(self.root.iterdir()), [self.source])

    def test_concurrent_neighbor_change_is_detected_and_not_overwritten(self):
        original_replace = fix._replace
        neighbor = self.source / "邻接文件.txt"
        def replace(source, destination):
            original_replace(source, destination)
            if source.name == "new-0":
                neighbor.write_bytes(b"concurrent writer")
        with patch.object(fix, "_replace", side_effect=replace):
            with self.assertRaisesRegex(ValueError, "source changed"):
                fix.apply_into(self.source)
        self.assertEqual(neighbor.read_bytes(), b"concurrent writer")
        for name, data in self.before.items():
            self.assertEqual((self.source / name).read_bytes(), data)

    def test_rollback_does_not_destroy_a_new_writer_on_replaced_file(self):
        original_replace = fix._replace
        first = self.source / next(iter(fix.BEFORE))
        def replace(source, destination):
            original_replace(source, destination)
            if source.name == "new-1":
                first.write_bytes(b"new owner")
        with patch.object(fix, "_replace", side_effect=replace):
            with self.assertRaisesRegex(ValueError, "rollback refused"):
                fix.apply_into(self.source)
        self.assertEqual(first.read_bytes(), b"new owner")
        second = list(fix.BEFORE)[1]
        self.assertEqual((self.source / second).read_bytes(), self.before[second])

    def test_tampered_patch_cannot_touch_source(self):
        with patch.object(fix, "public_files", return_value={"music-hidden-only.patch": b"untrusted"}):
            with self.assertRaisesRegex(ValueError, "untrusted music patch"):
                fix.apply_into(self.source)
        self.assertEqual(fix.inventory(self.source), self.original)

    def test_public_helper_tamper_is_rejected_by_original_summary(self):
        kit = self.root / "public-kit"
        (kit / "receipts").mkdir(parents=True)
        (kit / "receipts/public-summary.json").write_bytes(
            (contract.PUBLIC / "receipts/public-summary.json").read_bytes())
        (kit / "music-hidden-only.patch").write_bytes(b"changed")
        with patch.object(contract, "PUBLIC", kit):
            with self.assertRaisesRegex(ValueError, "helper SHA256"):
                fix.apply_into(self.source)
        self.assertEqual(fix.inventory(self.source), self.original)

    def test_hardlinks_and_directory_junction_are_refused(self):
        external = self.root / "external.txt"
        target = self.source / next(iter(fix.BEFORE))
        os.link(target, external)
        try:
            with self.assertRaisesRegex(ValueError, "one link"):
                fix.apply_into(self.source)
        finally:
            external.unlink()
        outside, link = self.root / "outside", self.source / "junction"
        outside.mkdir()
        (outside / "sentinel").write_bytes(b"unchanged")
        if os.name == "nt":
            import _winapi
            _winapi.CreateJunction(str(outside), str(link))
        else:
            link.symlink_to(outside, target_is_directory=True)
        try:
            with self.assertRaisesRegex(ValueError, "reparse point or symlink"):
                fix.apply_into(self.source)
            self.assertEqual((outside / "sentinel").read_bytes(), b"unchanged")
        finally:
            if os.name == "nt":
                os.rmdir(link)
            else:
                link.unlink()

    def test_non_boolean_dry_run_is_refused(self):
        with self.assertRaisesRegex(ValueError, "dry_run must be bool"):
            fix.apply_into(self.source, dry_run="false")
        self.assertEqual(fix.inventory(self.source), self.original)

    def test_invalid_product_version_is_refused_before_writing(self):
        self.product.write_text('[package]\nversion="C:/private/path"\n', "utf-8")
        snapshot = fix.inventory(self.source)
        with self.assertRaisesRegex(ValueError, "invalid source product version"):
            fix.apply_into(self.source)
        self.assertEqual(fix.inventory(self.source), snapshot)


if __name__ == "__main__":
    unittest.main()
