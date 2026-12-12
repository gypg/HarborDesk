"""Package/launcher contracts using owned synthetic files; no product is executed."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package
import pair

TEST_ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="package-", dir=TEST_ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        if not self.root.is_relative_to(TEST_ROOT) or self.root == TEST_ROOT:
            raise ValueError("package test cleanup escaped registered QA directory")
        self.addCleanup(self.temp.cleanup)
        self.product = self.root / "product"
        self.product.mkdir()
        self.source = self.product / "source"
        self.source.mkdir()
        for name, data in {"Cargo.toml": b"owned source fixture\n", "crates/a/src/lib.rs": b"pub fn owned() {}\n"}.items():
            path = self.source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        current = self.product / "HarborDock.exe"
        current.write_bytes(b"owned unit-test executable bytes; never executed\n")
        self.old = self.root / "old36.exe"
        self.old.write_bytes(b"owned previous unit-test executable bytes; never executed\n")
        self.old_sha = package.sha(self.old)
        files = package.inventory(self.source)
        self.proof = dict(passed=True, version=package.VERSION_TEXT, files=len(files), tree=package.tree_digest(files),
            exe_sha256=package.sha(current), stages={"workspace": {"passed": True}, "doctests": {"passed": True}},
            component_tests={"harbor-capture-editor": 46, "harbor-capture-panel": 23})
        self.save_proof()

    def save_proof(self):
        (self.product / "verified.json").write_text(json.dumps(self.proof) + "\n", encoding="utf8")

    def members(self):
        with patch.object(package, "OLD_SHA", self.old_sha):
            return package.members(self.product, self.old)

    def test_exact_trial_inventory(self):
        members = self.members()
        self.assertEqual(len(members), 19)
        self.assertIn("Capture-37.cmd", members)
        self.assertIn("Capture-Check-37.cmd", members)
        self.assertIn("Countdown-37.cmd", members)
        self.assertIn("Rollback-36.cmd", members)

    def test_every_trial_member_is_checksummed(self):
        members = self.members()
        rows = dict((line.split("  ", 1)[1], line.split("  ", 1)[0])
                    for line in members["SHA256SUMS"].decode().splitlines())
        self.assertEqual(rows, {name: package.digest(data) for name, data in members.items() if name != "SHA256SUMS"})

    def test_trial_evidence_retains_qualification_gap(self):
        gap = dict(id="clipboard-native", status="pending_execution_conditions", condition="Station error 5",
                   evidence=[dict(label="observed failure", sha256="a" * 64)])
        self.proof.update(verification_scope="core_development", pending_qualifications=[gap])
        self.save_proof()
        evidence = json.loads(self.members()["evidence.json"])
        self.assertEqual(evidence["pending_qualifications"], [gap])
        self.assertEqual(evidence["verification_scope"], "core_development")
        self.assertFalse(evidence["release_qualification"])

    def test_wrong_product_proof_rejected(self):
        self.proof["passed"] = False
        self.save_proof()
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_modified_product_rejected(self):
        (self.product / "HarborDock.exe").write_bytes(b"changed unit-test bytes")
        with self.assertRaisesRegex(ValueError, "product bytes"):
            self.members()

    def test_modified_rollback_rejected(self):
        with self.assertRaisesRegex(ValueError, "product bytes"):
            package.members(self.product, self.old)

    def test_launcher_has_fixed_identity_and_modes(self):
        text = self.members()["Start-Trial.ps1"].decode("utf-8-sig")
        self.assertIn("[ValidateSet('36','37')]", text)
        self.assertIn("'37'='" + self.proof["exe_sha256"] + "'", text)
        self.assertIn("'36'='" + self.old_sha + "'", text)
        self.assertIn("[switch]$CaptureCheck", text)
        self.assertIn("'--capture-check'", text)
        self.assertIn("'--capture'", text)
        self.assertIn("conflicting_modes", text)
        self.assertIn("$expected", text)
        self.assertNotIn("[ValidateSet('24','25')]", text)

    def test_cmd_keeps_adjacent_path_argument(self):
        raw = package.command("-Version '37' -CaptureCheck")
        self.assertIn(b"setlocal DisableDelayedExpansion", raw)
        self.assertIn(b"WildcardPattern]::Escape", raw)
        self.assertIn(b"-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START))", raw)
        self.assertIn(b"-Version '37' -CaptureCheck", raw)

    def test_source_zip_matches_every_file(self):
        archive = self.root / "source.zip"
        receipt = package.source_archive(self.product, archive)
        self.assertEqual(receipt["files"], 2)
        with zipfile.ZipFile(archive) as source:
            self.assertEqual(set(source.namelist()), {"HarborDesk/Cargo.toml", "HarborDesk/crates/a/src/lib.rs"})
            self.assertEqual(source.read("HarborDesk/Cargo.toml"), (self.source / "Cargo.toml").read_bytes())

    def test_source_archive_retains_existing_zip(self):
        archive = self.root / "source.zip"
        package.source_archive(self.product, archive)
        before = archive.read_bytes()
        package.source_archive(self.product, archive, existing=True)
        self.assertEqual(archive.read_bytes(), before)
        with self.assertRaises(FileExistsError):
            package.source_archive(self.product, archive)

    def test_changed_source_rejected(self):
        (self.source / "Cargo.toml").write_bytes(b"changed owned source")
        with self.assertRaisesRegex(ValueError, "source tree"):
            package.source_archive(self.product, self.root / "source.zip")

    def test_changed_source_zip_rejected(self):
        archive = self.root / "source.zip"
        package.source_archive(self.product, archive)
        changed = self.root / "changed.zip"
        package.write_zip({"HarborDesk/Cargo.toml": b"changed", "HarborDesk/crates/a/src/lib.rs": b"changed"}, changed, 6)
        with self.assertRaisesRegex(ValueError, "member bytes"):
            package.source_archive(self.product, changed, existing=True)

    def test_standalone_script_binds_current_source_and_components(self):
        receipt = package.source_archive(self.product, self.root / "source.zip")
        destination = self.root / "rebuild_source.py"
        package.rebuild_script(receipt, self.product, destination)
        text = destination.read_text("utf8")
        compile(text, str(destination), "exec")
        self.assertIn(receipt["zip_sha256"], text)
        self.assertIn(receipt["tree"], text)
        self.assertIn("FILES = 2", text)
        self.assertIn("0.6.0-preview.37", text)
        self.assertIn("('harbor-capture-editor', ['--all-targets'], 46)", text)
        self.assertIn("('harbor-capture-panel', ['--all-targets'], 23)", text)
        with self.assertRaisesRegex(ValueError, "existing"):
            package.rebuild_script(receipt, self.product, destination)

    def test_deterministic_trial_zip(self):
        members = self.members()
        first, second = self.root / "trial1.zip", self.root / "trial2.zip"
        package.write_zip(members, first, 6)
        package.write_zip(members, second, 6)
        self.assertEqual(first.read_bytes(), second.read_bytes())
        with zipfile.ZipFile(first) as z:
            self.assertEqual(len(z.infolist()), 19)
            self.assertTrue(all(z.read(name) == data for name, data in members.items()))

    def test_native_pair_preserves_seeded_profile_fingerprints(self):
        for kind, count in (("empty", 5), ("legacy", 7), ("future", 6)):
            profile = self.root / kind
            protected = pair.seed(profile, kind)
            self.assertEqual(len(protected), count)
            self.assertTrue(all(pair.fingerprint(profile / name) == value for name, value in protected.items()))


if __name__ == "__main__":
    unittest.main(verbosity=2)
