"""Positive and negative regression tests for the offline night9 kit packager."""

from __future__ import annotations

import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package_night9_field_kit as pack


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def make_zip(files: dict[str, bytes], comment: str = "") -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_STORED) as archive:
        archive.comment = comment.encode("ascii")
        for name, data in sorted(files.items()):
            archive.writestr(name, data)
    return buffer.getvalue()


def rewrite_kit(source: Path, destination: Path, mutate) -> None:
    files = pack.zip_files(source.read_bytes(), "test fixture")
    mutate(files)
    if pack.SUMS_NAME in files:
        files[pack.SUMS_NAME] = pack.make_sums({k: v for k, v in files.items() if k != pack.SUMS_NAME})
    with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_STORED) as archive:
        for name, data in sorted(files.items()):
            archive.writestr(name, data)


class Night9FieldKitTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="night9-kit-test-")
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.repo = self.base / "workspace"
        (self.repo / "tools").mkdir(parents=True)
        (self.repo / "docs").mkdir()
        (self.repo / "tools" / pack.CHECKER_NAME.rsplit("/", 1)[-1]).write_bytes(b"#requires -Version 5.1\n")
        (self.repo / pack.PACKAGER_NAME).write_bytes(b"packager fixture\n")
        (self.repo / "docs" / "field-kit-19.md").write_text(
            "Windows 11 手工现场验收未验；物理设备验收未验。\n", encoding="utf-8"
        )
        patcher = patch.object(pack, "ROOT", self.repo)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.release18, self.receipt18 = self.make_release(18)
        self.release19, self.receipt19 = self.make_release(19)
        self.output = self.base / "HarborDock-night9-test-kit.zip"

    def make_release(self, version: int) -> tuple[Path, Path]:
        version_text = f"0.6.0-preview.{version}"
        root = self.base / f"release-{version}"
        portable_dir = root / "portable"
        (portable_dir / "docs").mkdir(parents=True)
        (portable_dir / "licenses" / "cargo").mkdir(parents=True)
        product_commit = f"{version:040x}"
        verify_commit = f"{version + 100:040x}"
        exe = f"fixture exe for {version}".encode()
        exe_sha = digest(exe)
        proof = {
            "distribution": "candidate",
            "version": f"HarborDesk Dock {version_text}",
            "product_source_commit": product_commit,
            "binary_sha256": exe_sha,
            "source_archive_sha256": digest(f"source archive {version}".encode()),
        }
        source_prefix = f"HarborDesk-{version_text}/"
        source_files = {
            source_prefix + "crates/dock-preview/Cargo.toml": f'[package]\nversion = "{version_text}"\n'.encode(),
            source_prefix + "docs/verification.json": json.dumps(proof, sort_keys=True).encode(),
            source_prefix + "README.md": b"source fixture\n",
        }
        source_zip = make_zip(source_files, verify_commit)
        portable_files = {
            "HarborDock.exe": exe,
            "docs/verification.json": json.dumps(proof, sort_keys=True).encode(),
            "使用说明.md": b"test guide\n",
            "LICENSE": b"AGPL text\n",
            "NOTICE.md": b"notices\n",
            "desktop/lume/LICENSE": b"Lume license\n",
            "desktop/lume/SOURCE-REVISION.txt": b"rev\n",
            "desktop/lume/THIRD-PARTY.md": b"third party\n",
            "licenses/cargo/INDEX.md": b"- [fixture](fixture/)\n",
            "licenses/cargo/fixture/LICENSE-MIT": b"MIT\n",
            "licenses/sample-MIT.txt": b"sample\n",
        }
        portable_zip = make_zip(portable_files, verify_commit)
        names = {
            f"HarborDock-{version_text}-source-candidate.zip": source_zip,
            f"HarborDock-{version_text}-windows-x64-candidate.zip": portable_zip,
        }
        for name, data in names.items():
            (root / name).write_bytes(data)
        (root / pack.SUMS_NAME).write_text(
            "".join(f"{digest(data)}  {name}\n" for name, data in sorted(names.items())),
            encoding="ascii",
        )
        for name, data in portable_files.items():
            path = portable_dir / Path(name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        receipt = {
            "verification_commit": verify_commit,
            "product_commit": product_commit,
            "exe_sha256": exe_sha,
            "archives": {name: digest(data) for name, data in names.items()},
            "actual_extraction": True,
            "tested_previous_sha256": digest(b"previous candidate") if version == 18 else self.exe_hash_for(18),
            "passed_cases": sorted(pack.REQUIRED_CASES[version]),
        }
        receipt_path = self.base / f"receipt-{version}.json"
        receipt_path.write_text(json.dumps(receipt, indent=2), encoding="utf-8")
        return root, receipt_path

    def exe_hash_for(self, version: int) -> str:
        version_text = f"0.6.0-preview.{version}"
        root = self.base / f"release-{version}"
        with zipfile.ZipFile(root / f"HarborDock-{version_text}-windows-x64-candidate.zip") as archive:
            return digest(archive.read("HarborDock.exe"))

    def build(self, output: Path | None = None) -> Path:
        output = output or self.output
        files = pack.build_files(self.release18, self.receipt18, self.release19, self.receipt19)
        pack.publish_new_zip(output, files)
        return output

    def test_build_verify_utf8_names_and_rebuild_are_deterministic(self):
        kit = self.build()
        report = pack.verify_kit(kit)
        self.assertTrue(report["field_check_script_included"])
        self.assertEqual(report["exe_sha256"]["0.6.0-preview.18"], self.exe_hash_for(18))
        self.assertIn("使用说明.md".encode("utf-8"), pack.zip_files(kit.read_bytes(), "kit")[pack.SUMS_NAME])
        self.assertIn("验收清单.md".encode("utf-8"), pack.zip_files(kit.read_bytes(), "kit")[pack.SUMS_NAME])
        rebuilt = self.base / "rebuilt.zip"
        pack.rebuild_from_kit(kit, rebuilt)
        self.assertEqual(kit.read_bytes(), rebuilt.read_bytes())
        self.assertEqual(pack.verify_kit(rebuilt)["zip_sha256"], report["zip_sha256"])

    def test_existing_output_is_never_overwritten(self):
        kit = self.build()
        before = kit.read_bytes()
        with self.assertRaises(FileExistsError):
            self.build(kit)
        self.assertEqual(kit.read_bytes(), before)

    def test_missing_field_checker_rejects_build(self):
        checker = self.repo / pack.CHECKER_NAME
        checker.unlink()
        with self.assertRaises(ValueError):
            pack.build_files(self.release18, self.receipt18, self.release19, self.receipt19)

    def test_receipt_hash_tamper_rejects_build(self):
        receipt = json.loads(self.receipt19.read_text(encoding="utf-8"))
        receipt["exe_sha256"] = digest(b"substituted EXE")
        self.receipt19.write_text(json.dumps(receipt), encoding="utf-8")
        with self.assertRaises(ValueError):
            pack.build_files(self.release18, self.receipt18, self.release19, self.receipt19)

    def test_unsafe_zip_paths_and_case_aliases_are_rejected(self):
        with self.assertRaises(ValueError):
            pack.zip_files(make_zip({"../outside": b"bad"}), "unsafe")
        with self.assertRaises(ValueError):
            pack.zip_files(make_zip({"A/file": b"a", "a/FILE": b"b"}), "alias")
        with self.assertRaises(ValueError):
            pack.zip_files(make_zip({"NUL.txt": b"bad"}), "device")

    def test_missing_nested_receipt_script_or_member_is_rejected(self):
        kit = self.build()
        cases = [
            lambda entries: entries.pop(pack.CHECKER_NAME),
            lambda entries: entries.pop("receipts/preview18-extraction-retest.json"),
            lambda entries: entries.pop("packages/HarborDock-0.6.0-preview.19-source-candidate.zip"),
        ]
        for index, mutate in enumerate(cases):
            bad = self.base / f"missing-{index}.zip"
            rewrite_kit(kit, bad, mutate)
            with self.subTest(index=index), self.assertRaises(ValueError):
                pack.verify_kit(bad)

    def test_manifest_tamper_is_detected_even_with_recomputed_outer_sums(self):
        kit = self.build()
        bad = self.base / "manifest-tamper.zip"

        def mutate(entries):
            manifest = json.loads(entries[pack.MANIFEST_NAME])
            manifest["artifacts"][1]["exe_sha256"] = digest(b"false hash")
            entries[pack.MANIFEST_NAME] = pack.json_bytes(manifest)

        rewrite_kit(kit, bad, mutate)
        with self.assertRaises(ValueError):
            pack.verify_kit(bad)

    def test_nested_archive_tamper_is_detected_even_with_recomputed_outer_sums(self):
        kit = self.build()
        bad = self.base / "nested-tamper.zip"

        def mutate(entries):
            name = "packages/HarborDock-0.6.0-preview.19-windows-x64-candidate.zip"
            entries[name] = entries[name] + b"tamper"

        rewrite_kit(kit, bad, mutate)
        with self.assertRaises(ValueError):
            pack.verify_kit(bad)

    def test_kit_zip_with_unsafe_extra_member_is_rejected(self):
        kit = self.build()
        bad = self.base / "unsafe-member.zip"
        files = pack.zip_files(kit.read_bytes(), "kit")
        with zipfile.ZipFile(bad, "x") as archive:
            for name, data in files.items():
                archive.writestr(name, data)
            archive.writestr("../escape", b"outside")
        with self.assertRaises(ValueError):
            pack.verify_kit(bad)


if __name__ == "__main__":
    unittest.main(verbosity=2)
