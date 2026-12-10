"""Offline contract tests for tools/candidate_rollback.py."""

import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import candidate_rollback as rollback


class CandidateInputTests(unittest.TestCase):
    def test_requires_explicit_hash_for_each_candidate_artifact(self):
        with self.assertRaisesRegex(ValueError, "must be supplied together"):
            rollback.validate_candidate_sources(Path("candidate.exe"), None, None, None)
        with self.assertRaisesRegex(ValueError, "must be supplied together"):
            rollback.validate_candidate_sources(None, None, Path("candidate.zip"), None)
        with self.assertRaisesRegex(ValueError, "supply a .9 candidate"):
            rollback.validate_candidate_sources(None, None, None, None)

    def test_rejects_non_sha256_hashes(self):
        with self.assertRaisesRegex(ValueError, "64 hexadecimal"):
            rollback.validate_candidate_sources(
                Path("candidate.exe"), "abc", None, None
            )

    def test_report_guard_rejects_host_local_paths(self):
        with self.assertRaisesRegex(ValueError, "host-local filesystem path"):
            rollback.assert_path_free_report(
                {"unexpected": str(Path.home() / "private")}
            )

    def test_prepackage_exe_is_pinned_and_report_contains_no_input_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = root / "candidate.exe"
            content = b"candidate executable bytes"
            exe.write_bytes(content)
            expected = hashlib.sha256(content).hexdigest()
            with patch.object(
                rollback,
                "observed_version",
                return_value="HarborDesk Dock 0.6.0-preview.9",
            ):
                selected, info = rollback.prepare_candidate(
                    root, exe, expected, None, None
                )

            self.assertEqual(selected, exe.resolve())
            self.assertEqual(info["version"], "0.6.0-preview.9")
            self.assertEqual(info["exe_sha256"], expected)
            self.assertIsNone(info["zip_sha256"])
            self.assertEqual(info["input_modes"], ["prepackage_exe"])
            self.assertNotIn(str(root), json.dumps(info))

    def test_postpackage_zip_is_hash_pinned_and_binary_matches_record(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / "candidate.zip"
            binary = b"packaged candidate executable"
            binary_hash = hashlib.sha256(binary).hexdigest()
            record = {
                "distribution": "candidate",
                "version": "HarborDesk Dock 0.6.0-preview.9",
                "binary_sha256": binary_hash,
            }
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as package:
                package.writestr("HarborDock.exe", binary)
                package.writestr("docs/verification.json", json.dumps(record))
            archive_hash = hashlib.sha256(archive.read_bytes()).hexdigest()

            with patch.object(
                rollback,
                "observed_version",
                return_value="HarborDesk Dock 0.6.0-preview.9",
            ):
                selected, info = rollback.prepare_candidate(
                    root, None, None, archive, archive_hash
                )

            self.assertEqual(selected.read_bytes(), binary)
            self.assertEqual(info["version"], "0.6.0-preview.9")
            self.assertEqual(info["exe_sha256"], binary_hash)
            self.assertEqual(info["zip_sha256"], archive_hash)
            self.assertEqual(info["input_modes"], ["portable_zip"])
            self.assertNotIn(str(root), json.dumps(info))

    def test_both_candidate_forms_must_identify_identical_exe_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            direct = root / "candidate.exe"
            direct.write_bytes(b"direct candidate")
            binary = b"different packaged candidate"
            record = {
                "distribution": "candidate",
                "version": "HarborDesk Dock 0.6.0-preview.9",
                "binary_sha256": hashlib.sha256(binary).hexdigest(),
            }
            archive = root / "candidate.zip"
            with zipfile.ZipFile(archive, "w") as package:
                package.writestr("HarborDock.exe", binary)
                package.writestr("docs/verification.json", json.dumps(record))
            with (
                patch.object(
                    rollback,
                    "observed_version",
                    return_value="HarborDesk Dock 0.6.0-preview.9",
                ),
                self.assertRaisesRegex(
                    ValueError, "differs from the separately hashed"
                ),
            ):
                rollback.prepare_candidate(
                    root,
                    direct,
                    hashlib.sha256(direct.read_bytes()).hexdigest(),
                    archive,
                    hashlib.sha256(archive.read_bytes()).hexdigest(),
                )


if __name__ == "__main__":
    unittest.main()
