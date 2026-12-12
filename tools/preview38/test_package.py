"""Pure calendar package contracts; no product or GUI is executed."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package
import pair

ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="calendar-package-", dir=ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        if not self.root.is_relative_to(ROOT) or self.root == ROOT:
            raise ValueError("Calendar package fixture escaped registered output")
        self.addCleanup(self.temp.cleanup)
        self.product = self.root / "product"
        self.source = self.product / "source"
        self.source.mkdir(parents=True)
        (self.source / "Cargo.toml").write_bytes(b"owned source fixture\n")
        (self.product / "HarborDock.exe").write_bytes(b"owned mock new product; never executed")
        self.old = self.root / "old37.exe"
        self.old.write_bytes(b"owned mock old product; never executed")
        files = package.inventory(self.source)
        self.proof = dict(passed=True, version=package.VERSION_TEXT, files=len(files), tree=package.tree_digest(files),
            exe_sha256=package.sha(self.product / "HarborDock.exe"), stages={"workspace": {}, "doctests": {}},
            component_tests={"harbor-calendar-widget": 92}, pending_qualifications=[{"id": "clipboard-native"}],
            functional_parity_remaining=["Timed calendar board fields"], verification_scope="core_development")
        self.save()

    def save(self):
        (self.product / "verified.json").write_text(json.dumps(self.proof), encoding="utf8")

    def members(self):
        with patch.object(package, "OLD_SHA", package.sha(self.old)):
            return package.members(self.product, self.old)

    def test_exact_calendar_trial_inventory(self):
        members = self.members()
        self.assertEqual(len(members), 21)
        self.assertIn("38/HarborDock.exe", members)
        self.assertIn("37/HarborDock.exe", members)
        self.assertIn("Calendar-38.cmd", members)
        self.assertIn("Calendar-Check-38.cmd", members)

    def test_launcher_pins_versions_and_calendar_modes(self):
        text = self.members()["Start-Trial.ps1"].decode("utf-8-sig")
        for anchor in ("[ValidateSet('37','38')]", "$Version='38'", "[switch]$CalendarCheck", "'--calendar-check'",
                       "'--calendar'", package.CALENDAR_CHECK, "conflicting_modes", "'38'='" + self.proof["exe_sha256"]):
            self.assertIn(anchor, text)
        self.assertNotIn("[ValidateSet('36','37')]", text)

    def test_every_member_is_checksummed(self):
        members = self.members()
        rows = {line.split("  ", 1)[1]: line.split("  ", 1)[0] for line in members["SHA256SUMS"].decode().splitlines()}
        self.assertEqual(rows, {name: package.digest(data) for name, data in members.items() if name != "SHA256SUMS"})

    def test_evidence_retains_two_kinds_of_open_items(self):
        evidence = json.loads(self.members()["evidence.json"])
        self.assertEqual(evidence["pending_qualifications"], self.proof["pending_qualifications"])
        self.assertEqual(evidence["functional_parity_remaining"], self.proof["functional_parity_remaining"])
        self.assertFalse(evidence["release_qualification"])

    def test_modified_new_product_rejected(self):
        (self.product / "HarborDock.exe").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_wrong_old_product_rejected(self):
        with self.assertRaisesRegex(ValueError, "product bytes"):
            package.members(self.product, self.old)

    def test_failed_product_rejected(self):
        self.proof["passed"] = False
        self.save()
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_archive_matches_frozen_source(self):
        archive = self.root / "source.zip"
        proof = package.source_archive(self.product, archive)
        self.assertEqual(proof["kind"], "complete38_source_archive")
        self.assertEqual(proof["version"], "0.6.0-preview.38")
        with zipfile.ZipFile(archive) as source:
            self.assertEqual(source.read("HarborDesk/Cargo.toml"), (self.source / "Cargo.toml").read_bytes())

    def test_existing_archive_is_kept_exactly(self):
        archive = self.root / "source.zip"
        package.source_archive(self.product, archive)
        original = archive.read_bytes()
        package.source_archive(self.product, archive, existing=True)
        self.assertEqual(original, archive.read_bytes())
        with self.assertRaises(FileExistsError):
            package.source_archive(self.product, archive)

    def test_standalone_entry_binds_calendar_tests(self):
        source = package.source_archive(self.product, self.root / "source.zip")
        destination = self.root / "rebuild_source.py"
        package.rebuild_script(source, self.product, destination)
        text = destination.read_text("utf8")
        compile(text, str(destination), "exec")
        self.assertIn("FILES = 1", text)
        self.assertIn(source["tree"], text)
        self.assertIn(source["zip_sha256"], text)
        self.assertIn("('harbor-calendar-widget', ['--all-targets'], 92)", text)
        self.assertIn("('calendar-check', '" + package.CALENDAR_CHECK + "')", text)
        with self.assertRaises(FileExistsError):
            package.rebuild_script(source, self.product, destination)

    def test_native_pair_fixtures_are_valid_and_unchanged(self):
        for kind, count in (("empty", 3), ("legacy", 4), ("future", 4), ("corrupt", 4), ("persisted", 3)):
            profile = self.root / kind
            protected = pair.seed(profile, kind)
            self.assertEqual(len(protected), count)
            self.assertTrue(all(pair.fingerprint(profile / name) == value for name, value in protected.items()))
        legacy = json.loads((self.root / "legacy/HarborDesk/Calendar/calendar-v1.json").read_bytes())
        self.assertEqual((legacy["year"], legacy["month"], legacy["day"]), (2028, 2, 29))

    def test_control_id_sets_are_stable_and_distinct(self):
        self.assertEqual(len(pair.BASE_IDS), len(set(pair.BASE_IDS)))
        self.assertEqual(len(pair.NEW_IDS), len(set(pair.NEW_IDS)))
        self.assertEqual(len(pair.BASE_IDS), 58)
        self.assertEqual(len(pair.NEW_IDS), 70)
        self.assertTrue(set(pair.BASE_IDS).issubset(pair.NEW_IDS))


if __name__ == "__main__":
    unittest.main(verbosity=2)
