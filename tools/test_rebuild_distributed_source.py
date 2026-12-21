"""Lightweight package and report tests for distributed-source rebuilding."""

import hashlib
import json
from pathlib import Path
import stat
import tempfile
import unittest
from unittest.mock import patch
import warnings
import zipfile

import rebuild_distributed_source as rebuild


COMMIT = "1234567890abcdef1234567890abcdef12345678"
PRODUCT_COMMIT = "abcdef0123456789abcdef0123456789abcdef01"
VERSION = "0.6.0-preview.20"
TITLE = f"HarborDesk Dock {VERSION}"
EXE_BYTES = b"fixture executable bytes"
EXE_SHA = hashlib.sha256(EXE_BYTES).hexdigest()
PREFIX = f"HarborDesk-{VERSION}/"


class DistributedSourceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source_zip = self.root / "source.zip"
        self.exe = self.root / "HarborDock.exe"
        self.exe.write_bytes(EXE_BYTES)
        self.output = self.root / "new-output"
        self.write_archive()

    def source_files(self, **overrides):
        files = {
            "Cargo.toml": (
                '[workspace]\nresolver = "2"\nmembers = ["crates/dock-preview"]\n'
                'default-members = ["crates/dock-preview"]\n'
            ).encode(),
            "Cargo.lock": (
                f'version = 3\n\n[[package]]\nname = "harbor-dock-preview"\nversion = "{VERSION}"\n'
            ).encode(),
            "crates/dock-preview/Cargo.toml": (
                f'[package]\nname = "harbor-dock-preview"\nversion = "{VERSION}"\n'
            ).encode(),
            "crates/dock-preview/src/main.rs": b"fn main() {}\n",
            "tools/build-public.ps1": b"param([switch]$Offline)\n",
            "docs/verification.json": json.dumps(
                {
                    "distribution": "candidate",
                    "version": TITLE,
                    "product_source_commit": PRODUCT_COMMIT,
                    "binary_sha256": EXE_SHA,
                    "clean_source_binary_identical": True,
                    # The proof was recorded after the immutable build archive was made.
                    "source_archive_sha256": "a" * 64,
                }
            ).encode(),
        }
        files.update(overrides)
        return files

    def write_archive(self, *, files=None, comment=COMMIT, extra=()):
        with zipfile.ZipFile(self.source_zip, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.comment = comment.encode("ascii")
            for name, data in (files or self.source_files()).items():
                archive.writestr(PREFIX + name, data)
            for name, data in extra:
                archive.writestr(name, data)

    def inspect(self):
        return rebuild.inspect_source_zip(
            self.source_zip,
            hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
            COMMIT,
            EXE_SHA,
        )

    def run_rebuild(self):
        built = self.root / "mock-built.exe"

        def mock_build(source_root, target_dir):
            self.assertEqual(
                (source_root / "tools/build-public.ps1").read_bytes(),
                b"param([switch]$Offline)\n",
            )
            built.write_bytes(EXE_BYTES)
            return built

        with patch.object(rebuild, "run_offline_build", side_effect=mock_build), patch.object(
            rebuild, "executable_version", return_value=TITLE
        ):
            return rebuild.rebuild(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                self.exe,
                self.output,
            )

    def test_rebuild_verifies_archive_and_executable_and_writes_sanitized_receipt(self):
        report = self.run_rebuild()

        self.assertTrue(report["passed"])
        self.assertEqual(report["verification_commit"], COMMIT)
        self.assertEqual(report["product_source_commit"], PRODUCT_COMMIT)
        self.assertNotEqual(report["verification_commit"], report["product_source_commit"])
        self.assertEqual(report["distribution"], "candidate")
        self.assertEqual(report["version"], TITLE)
        self.assertEqual(report["distributed_exe_sha256"], EXE_SHA)
        self.assertEqual(report["rebuilt_exe_sha256"], EXE_SHA)
        receipt = self.output / "rebuild-report.json"
        self.assertTrue(receipt.is_file())
        self.assertEqual((self.output / "source.zip").read_bytes(), self.source_zip.read_bytes())
        contents = receipt.read_text(encoding="utf-8")
        self.assertNotIn(str(self.root), contents)
        self.assertNotIn(str(self.source_zip), contents)
        self.assertEqual(json.loads(contents), report)

    def test_rejects_untrusted_archive_hash_without_creating_output(self):
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            rebuild.rebuild(self.source_zip, "0" * 64, COMMIT, self.exe, self.output)
        self.assertFalse(self.output.exists())

    def test_rejects_wrong_commit_comment(self):
        self.write_archive(comment="0" * 40)
        with self.assertRaisesRegex(ValueError, "commit"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

    def test_rejects_multiple_roots_and_traversal_paths(self):
        self.write_archive(extra=(("Other-root/file.txt", b"x"),))
        with self.assertRaisesRegex(ValueError, "root"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

    def test_rejects_duplicate_paths_and_symlinks(self):
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            self.write_archive(extra=((PREFIX + "Cargo.lock", b"replacement"),))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

        link = zipfile.ZipInfo(PREFIX + "link")
        link.create_system = 3
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        self.write_archive(extra=((link, b"target"),))
        with self.assertRaisesRegex(ValueError, "link"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

        self.write_archive(extra=((PREFIX + "../escape.txt", b"x"),))
        with self.assertRaisesRegex(ValueError, "path"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

    def test_rejects_workspace_missing_a_declared_manifest(self):
        files = self.source_files()
        del files["crates/dock-preview/Cargo.toml"]
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "workspace"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

    def test_requires_build_guard_only_when_new_launcher_imports_it(self):
        launcher = b"Import-Module (Join-Path $PSScriptRoot 'BuildGuard.psm1') -Force\n"
        files = self.source_files(**{"tools/build-public.ps1": launcher})
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "BuildGuard"):
            self.inspect()

        files["tools/BuildGuard.psm1"] = b"function Test-Guard {}\n"
        self.write_archive(files=files)
        self.assertEqual(self.inspect()["version"], VERSION)

    def test_accepts_legacy_launcher_without_build_guard(self):
        self.assertEqual(self.inspect()["version"], VERSION)

    def test_rejects_verification_or_version_mismatch(self):
        files = self.source_files()
        proof = json.loads(files["docs/verification.json"])
        proof["binary_sha256"] = "b" * 64
        files["docs/verification.json"] = json.dumps(proof).encode()
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "EXE"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

        files = self.source_files()
        proof = json.loads(files["docs/verification.json"])
        proof["distribution"] = ["candidate"]
        files["docs/verification.json"] = json.dumps(proof).encode()
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "distribution"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

        files = self.source_files()
        proof = json.loads(files["docs/verification.json"])
        proof["version"] = "HarborDesk Dock 9.9.9"
        files["docs/verification.json"] = json.dumps(proof).encode()
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "version"):
            rebuild.inspect_source_zip(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                EXE_SHA,
            )

    def test_refuses_existing_output_without_changing_it(self):
        self.output.mkdir()
        sentinel = self.output / "existing.bin"
        sentinel.write_bytes(b"preserve")
        with self.assertRaises(FileExistsError):
            self.run_rebuild()
        self.assertEqual(sentinel.read_bytes(), b"preserve")

    def test_rejects_comparison_executable_version_before_build(self):
        with patch.object(rebuild, "executable_version", return_value="HarborDesk Dock 9.9.9"), patch.object(
            rebuild, "run_offline_build"
        ) as build:
            with self.assertRaisesRegex(ValueError, "version"):
                rebuild.rebuild(
                    self.source_zip,
                    hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                    COMMIT,
                    self.exe,
                    self.output,
                )
        build.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_rejects_invalid_executable_hash_before_build(self):
        files = self.source_files()
        proof = json.loads(files["docs/verification.json"])
        proof["binary_sha256"] = "c" * 64
        files["docs/verification.json"] = json.dumps(proof).encode()
        self.write_archive(files=files)
        with self.assertRaisesRegex(ValueError, "EXE"):
            rebuild.rebuild(
                self.source_zip,
                hashlib.sha256(self.source_zip.read_bytes()).hexdigest(),
                COMMIT,
                self.exe,
                self.output,
            )
        self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
