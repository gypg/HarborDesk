import base64
import importlib.util
import json
import re
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

spec = importlib.util.spec_from_file_location("icon32_replay", Path(__file__).with_name("replay.py"))
replay = importlib.util.module_from_spec(spec)
spec.loader.exec_module(replay)
driver_spec = importlib.util.spec_from_file_location("icon32_native_check", Path(__file__).with_name("native_check.py"))
driver = importlib.util.module_from_spec(driver_spec)
driver_spec.loader.exec_module(driver)


def manifest(values):
    files = [dict(path=name, bytes=len(raw), sha256=replay.sha(raw), utf8_text=b"\0" not in raw)
             for name, raw in values.items()]
    return dict(files=files, tree_sha256=replay.tree_digest(files))


class ReplayContracts(unittest.TestCase):
    def test_durable_message_budget_does_not_relax_ordinary_queries(self):
        self.assertEqual(driver.message_timeout_ms(0xF5), 15000)
        self.assertEqual(driver.message_timeout_ms(0x10), 15000)
        for message in (0xD, 0xE, 0x112, 0x1E1, 0x111):
            self.assertEqual(driver.message_timeout_ms(message), 2000)

    def test_public_payload_and_full_fixed_manifests_are_intact(self):
        contract, old, new = replay.validate_package()
        self.assertEqual(len(old["files"]), 836)
        self.assertEqual(len(new["files"]), 855)
        self.assertEqual(contract["target_zip_sha256"], replay.TARGET_ZIP)
        self.assertEqual(len(set(replay.index_manifest(old)) - replay.CHANGED - replay.PORTABLE_FILES), 824)

    def test_portable_differences_are_pinned_nonproduct_files(self):
        policy = replay.portable_policy()
        self.assertEqual(policy["runtime_source_changes"], 0)
        self.assertEqual(len(policy["changes"]), 8)
        self.assertEqual({v["path"] for v in policy["changes"]}, replay.PORTABLE_FILES)
        self.assertEqual([v["path"] for v in policy["changes"] if "/src/" in v["path"]],
                         ["crates/wallpaper-core/src/tests.rs"])

    def test_replay_digest_matches_path_hash_json_contract(self):
        rows = manifest({"b": b"two", "a": b"one"})["files"]
        expected = replay.sha(json.dumps(sorted((v["path"], v["sha256"]) for v in rows),
                                         ensure_ascii=False, separators=(",", ":")).encode("utf8"))
        self.assertEqual(replay.replay_digest(reversed(rows)), expected)

    def test_public_payload_contains_no_account_or_development_root(self):
        patterns = [re.compile(rb"(?i)[A-Z]:[\\/]+" + b"Users" + rb"[\\/]+"),
                    re.compile(rb"(?i)[A-Z]:[\\/]+" + b"project" + rb"[\\/]+codex[\\/]+")]
        for path in replay.HERE.rglob("*"):
            if path.is_file() and "__pycache__" not in path.parts:
                with self.subTest(path=path.relative_to(replay.HERE).as_posix()):
                    self.assertFalse(any(pattern.search(path.read_bytes()) for pattern in patterns))

    def test_relative_paths_reject_traversal_devices_and_ambiguity(self):
        for value in ("", "/absolute", "../escape", "a/../b", "a//b", "a/./b", "C:/file", "a\\b", "a\0b"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                replay.relative(value)
        self.assertEqual(replay.relative("crates/中文/文件.rs"), "crates/中文/文件.rs")

    def test_manifest_duplicates_include_case_collisions(self):
        value = manifest({"a": b"one", "A": b"two"})
        with self.assertRaisesRegex(ValueError, "duplicate_manifest_path"):
            replay.index_manifest(value)

    def test_manifest_digest_includes_paths_sizes_bytes_and_sort_order(self):
        value = manifest({"b": b"two", "a": b"one"})
        self.assertEqual(replay.tree_digest(reversed(value["files"])), value["tree_sha256"])
        value["files"][0]["bytes"] += 1
        with self.assertRaisesRegex(ValueError, "manifest_tree_digest_mismatch"):
            replay.index_manifest(value)

    def test_duplicate_json_keys_are_not_silently_accepted(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "duplicate.json"
            path.write_bytes(b'{"schema":1,"schema":2}')
            with self.assertRaisesRegex(ValueError, "duplicate_json_key"):
                replay.read_json(path)

    def test_complete_tree_rejects_missing_and_extra_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            expected = manifest({"one.txt": b"one"})
            with self.assertRaisesRegex(ValueError, "complete_source_file_set_mismatch"):
                replay.validate_tree(root, expected)
            (root / "one.txt").write_bytes(b"one")
            replay.validate_tree(root, expected)
            (root / "extra.txt").write_bytes(b"extra")
            with self.assertRaisesRegex(ValueError, "complete_source_file_set_mismatch"):
                replay.validate_tree(root, expected)

    def test_content_change_cannot_be_excused_as_newlines(self):
        expected = manifest({"one.txt": b"correct\n"})["files"][0]
        with self.assertRaisesRegex(ValueError, "eol_only_normalization_cannot_match"):
            replay.normalize_to_expected(b"incorrect\r\n", expected, True)
        with self.assertRaisesRegex(ValueError, "source_file_hash_mismatch"):
            replay.normalize_to_expected(b"correct\r\n", expected, False)

    def test_eol_normalization_only_recovers_exact_pinned_bytes(self):
        for raw, canonical in ((b"a\r\nb\r\n", b"a\nb\n"), (b"a\nb\n", b"a\r\nb\r\n")):
            with self.subTest(canonical=canonical):
                expected = manifest({"one.txt": canonical})["files"][0]
                result, record = replay.normalize_to_expected(raw, expected, True)
                self.assertEqual(result, canonical)
                self.assertEqual(record["before_sha256"], replay.sha(raw))
                self.assertEqual(record["after_sha256"], expected["sha256"])

    def test_eol_validation_leaves_input_file_bytes_unchanged(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "one.txt"
            path.write_bytes(b"a\r\nb\r\n")
            before = path.stat().st_mtime_ns
            result = replay.validate_tree(root, manifest({"one.txt": b"a\nb\n"}), allow_eol=True)
            self.assertEqual(len(result["eol_normalizations"]), 1)
            self.assertEqual(path.read_bytes(), b"a\r\nb\r\n")
            self.assertEqual(path.stat().st_mtime_ns, before)

    def test_binary_files_never_enter_text_normalization(self):
        item = manifest({"binary": b"a\0b\n"})["files"][0]
        with self.assertRaisesRegex(ValueError, "source_file_hash_mismatch"):
            replay.normalize_to_expected(b"a\0b\r\n", item, True)

    def test_zip_reconstruction_includes_metadata_and_literal_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "中文.txt").write_bytes("合成\r\n内容".encode("utf8"))
            (root / "large.txt").write_bytes(b"\n".join(f"{i}: {i*i}".encode() for i in range(5000)))
            original, rebuilt = root / "original.zip", root / "rebuilt.zip"
            with zipfile.ZipFile(original, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
                entry = zipfile.ZipInfo("HarborDesk/中文.txt", (2026, 12, 12, 8, 0, 0))
                entry.create_system = 0
                entry.external_attr = 0o100644 << 16
                archive.writestr(entry, (root / "中文.txt").read_bytes(),
                                 compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
                archive.write(root / "large.txt", "HarborDesk/large.txt")
            with zipfile.ZipFile(original) as archive:
                entries = []
                for info in archive.infolist():
                    value = {field: getattr(info, field) for field in
                             ("filename", "date_time", "compress_type", "create_system", "create_version",
                              "extract_version", "reserved", "volume", "internal_attr", "external_attr")}
                    value.update(comment_b64=base64.b64encode(info.comment).decode(),
                                 extra_b64=base64.b64encode(info.extra).decode())
                    entries.append(value)
            replay.recreate_zip(root, dict(comment_b64="", entries=entries), rebuilt)
            self.assertEqual(rebuilt.read_bytes(), original.read_bytes())
            with self.assertRaisesRegex(ValueError, "archive_output_must_be_new"):
                replay.recreate_zip(root, dict(comment_b64="", entries=entries), rebuilt)

    def test_bad_payload_stops_before_source_or_process_work(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "synthetic").write_bytes(b"changed")
            value = dict(schema=1, baseline_exe_sha256=replay.BASE_EXE, baseline_zip_sha256=replay.BASE_ZIP,
                         target_zip_sha256=replay.TARGET_ZIP, patch_sha256=replay.PATCH_SHA,
                         mode="portable", frozen_patch_sha256=replay.FROZEN_PATCH_SHA,
                         payload=[dict(path="synthetic", sha256=replay.sha(b"original"))])
            (root / "contract.json").write_text(json.dumps(value), encoding="utf8")
            with patch.object(replay, "HERE", root), self.assertRaisesRegex(ValueError, "public_payload_hash_mismatch"):
                replay.validate_package()

    def test_existing_output_is_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "input").mkdir()
            (root / "output").mkdir()
            marker = root / "output/preserve"
            marker.write_bytes(b"original")
            with self.assertRaisesRegex(ValueError, "output_must_be_new"):
                replay.prepare(root / "input", root / "output")
            self.assertEqual(marker.read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()
