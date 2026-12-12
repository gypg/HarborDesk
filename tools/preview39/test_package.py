"""Pure organizer packaging contracts; mock products are never executed."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package
import pair
from config import CONTROL_IDS

ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="organizer39-contract-", dir=ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        if not self.root.is_relative_to(ROOT) or self.root == ROOT:
            raise ValueError("Package fixture outside registered output")
        self.addCleanup(self.temp.cleanup)
        self.product = self.root / "product"
        self.source = self.product / "source"
        self.source.mkdir(parents=True)
        (self.source / "Cargo.toml").write_bytes(b"owned source mock\n")
        (self.product / "HarborDock.exe").write_bytes(b"owned new mock; never execute")
        self.old = self.root / "old38.exe"
        self.old.write_bytes(b"owned old mock; never execute")
        files = package.inventory(self.source)
        self.proof = dict(passed=True, version=package.VERSION_TEXT, files=len(files), tree=package.tree_digest(files),
                          exe_sha256=package.sha(self.product / "HarborDock.exe"), stages={"workspace": {}, "doctests": {}},
                          pending_qualifications=[{"id": "clipboard-native"}],
                          functional_parity_remaining=["Organizer multiwindow remains"], verification_scope="core_development")
        self.save()

    def save(self):
        (self.product / "verified.json").write_text(json.dumps(self.proof), encoding="utf8")

    def members(self):
        with patch.object(package, "OLD_SHA", package.sha(self.old)):
            return package.members(self.product, self.old)

    def test_exact_inventory(self):
        members = self.members()
        self.assertEqual(len(members), 23)
        for name in ("39/HarborDock.exe", "38/HarborDock.exe", "Organizer-39.cmd", "Organizer-Check-39.cmd",
                     "Calendar-39.cmd", "Capture-39.cmd", "Rollback-38.cmd"):
            self.assertIn(name, members)

    def test_launcher_routes_and_identities(self):
        text = self.members()["Start-Trial.ps1"].decode("utf-8-sig")
        for anchor in ("[ValidateSet('38','39')]", "$Version='39'", "[switch]$OrganizerCheck",
                       "[string]$CollectionsDirectory", "--icon-collections-check", "--icon-collections",
                       "profile/temp/organizer-", package.ORGANIZER_CHECK, "conflicting_modes",
                       "collections_directory_requires_organizer", "90000", "StandardOutputEncoding=[Text.UTF8Encoding]",
                       "[Console]::OutputEncoding=[Text.UTF8Encoding]", "'39'='" + self.proof["exe_sha256"]):
            self.assertIn(anchor, text)
        self.assertNotIn("[ValidateSet('36','37')]", text)

    def test_checksum_all_original_members(self):
        members = self.members()
        rows = {line.split("  ", 1)[1]: line.split("  ", 1)[0] for line in members["SHA256SUMS"].decode().splitlines()}
        self.assertEqual(rows, {name: package.digest(data) for name, data in members.items() if name != "SHA256SUMS"})

    def test_open_items_retained(self):
        evidence = json.loads(self.members()["evidence.json"])
        self.assertEqual(evidence["pending_qualifications"], self.proof["pending_qualifications"])
        self.assertEqual(evidence["functional_parity_remaining"], self.proof["functional_parity_remaining"])
        self.assertFalse(evidence["release_qualification"])

    def test_failed_proof_rejected(self):
        self.proof["passed"] = False
        self.save()
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_changed_new_executable_rejected(self):
        (self.product / "HarborDock.exe").write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_wrong_old_executable_rejected(self):
        with self.assertRaisesRegex(ValueError, "product bytes"):
            package.members(self.product, self.old)

    def test_frozen_source_archive(self):
        archive = self.root / "source.zip"
        proof = package.source_archive(self.product, archive)
        self.assertEqual(proof["kind"], "complete39_source_archive")
        self.assertEqual(proof["version"], "0.6.0-preview.39")
        with zipfile.ZipFile(archive) as source:
            self.assertEqual(source.read("HarborDesk/Cargo.toml"), (self.source / "Cargo.toml").read_bytes())

    def test_existing_archive_unchanged(self):
        archive = self.root / "source.zip"
        package.source_archive(self.product, archive)
        before = archive.read_bytes()
        package.source_archive(self.product, archive, existing=True)
        self.assertEqual(archive.read_bytes(), before)
        with self.assertRaises(FileExistsError):
            package.source_archive(self.product, archive)

    def test_changed_frozen_source_rejected(self):
        (self.source / "Cargo.toml").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "source tree"):
            package.source_archive(self.product, self.root / "source.zip")

    def test_rebuild_pins_source_and_organizer(self):
        source = package.source_archive(self.product, self.root / "source.zip")
        destination = self.root / "rebuild.py"
        package.rebuild_script(source, self.product, destination)
        text = destination.read_text("utf8")
        compile(text, str(destination), "exec")
        for anchor in (source["tree"], source["zip_sha256"], "FILES = 1", "0.6.0-preview.39",
                       "('harbor-icon-collections', ['--all-targets'], 21)", "owned-organizer-qa", package.ORGANIZER_CHECK):
            self.assertIn(anchor, text)
        with self.assertRaises(FileExistsError):
            package.rebuild_script(source, self.product, destination)

    def test_pair_fixtures_byte_preserved(self):
        for kind, count in (("empty", 4), ("persisted", 4), ("nested", 4), ("future", 5), ("corrupt", 5)):
            protected = pair.seed(self.root / (kind + "-profile"), self.root / kind, kind)
            self.assertEqual(len(protected), count)
            self.assertTrue(all(pair.fingerprint(Path(name)) == value for name, value in protected.items()))

    def test_named_native_controls(self):
        self.assertEqual(len(CONTROL_IDS), 17)
        self.assertEqual(len(set(CONTROL_IDS)), 17)
        self.assertIn(101, CONTROL_IDS)
        self.assertIn(102, CONTROL_IDS)

    def test_future_fixture_uses_actual_wire_header(self):
        root = self.root / "future-wire"
        pair.seed(self.root / "future-wire-profile", root, "future")
        self.assertEqual(json.loads((root / ".HarborDock39/collections.json").read_bytes())["version"], 99)

    def test_shell_cache_names_are_explicit(self):
        self.assertTrue(package.permitted_check_output("profile/common/Microsoft/Windows/Caches/cversions.2.db"))
        self.assertTrue(package.permitted_check_output(
            "profile/common/Microsoft/Windows/Caches/{6AF0698E-D558-4F6E-9B3C-3716689AF493}.2.ver0x0000000000000001.db"))
        self.assertFalse(package.permitted_check_output("profile/common/other.db"))
        self.assertFalse(package.permitted_check_output("profile/common/Microsoft/Windows/Caches/any.exe"))

    def test_owned_qa_extra_files_permitted(self):
        root = self.root / "extracted"
        root.mkdir()
        expected = {"Start-Trial.ps1": b"owned original"}
        for name, data in expected.items():
            (root / name).write_bytes(data)
        extra = root / "profile/temp/organizer-a/result.json"
        extra.parent.mkdir(parents=True)
        extra.write_bytes(b"owned real check output")
        self.assertEqual(package.preserved_members(root, expected), 1)

    def test_other_extra_files_rejected(self):
        (self.root / "original").write_bytes(b"original")
        with self.assertRaisesRegex(ValueError, "Unexpected trial"):
            package.preserved_members(self.root, {"original": b"original"})


if __name__ == "__main__":
    unittest.main(verbosity=2)
