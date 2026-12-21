import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(file))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


prepare = load("icons_prepare", "prepare.py")
smoke = load("icons_integrated_smoke", "smoke.py")
finalizer = load("icons_integrated_finalizer", "finalize.py")
exporter = load("icons_integrated_exporter", "export.py")


class OverlayContracts(unittest.TestCase):
    def test_historical30_contract_is_retained(self):
        self.assertEqual(smoke.BASE_SHA, prepare.BASE_EXE)
        self.assertEqual(smoke.VERSION, "HarborDesk Dock 0.6.0-preview.30")
        self.assertEqual(len(prepare.BASE_ZIP), 64)

    def test_exact31_pair_has_explicit_versions_and_manifest(self):
        spec = prepare.BASELINES[31]
        self.assertEqual(spec["exe_sha"], "e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e")
        self.assertEqual(spec["version"], "0.6.0-preview.31")
        self.assertEqual(spec["current_version"], "0.6.0-preview.32")
        self.assertEqual(spec["files"], 836)
        self.assertEqual(len(spec["manifest_sha"]), 64)

    def test_32_31_menus_both_preserve_live_island(self):
        old = [(165, "检查更新", False), (168, "截图与标注", False), (169, "统一设置", False),
               (173, "音频频谱", False), (174, "活动小岛", False)]
        new = old + [(175, "桌面图标管理", False)]
        smoke.verify_menu(old, old=True, baseline=31)
        smoke.verify_menu(new, baseline=31)
        for entries in (new[:-2] + new[-1:], new + [(174, "活动小岛", False)],
                        new[:-2] + [(174, "错误标题", False), new[-1]],
                        new[:-2] + [(174, "活动小岛", True), new[-1]]):
            with self.assertRaises(AssertionError):
                smoke.verify_menu(entries, baseline=31)
        with self.assertRaises(AssertionError):
            smoke.verify_menu(new, old=True, baseline=31)

    def test_wrong31_hash_cannot_create_native_output_or_load_helpers(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fake = root / "synthetic.exe"
            fake.write_bytes(b"not-the-frozen31-exe")
            output = root / "native-result"
            with self.assertRaisesRegex(AssertionError, "wrong_frozen_baseline"):
                smoke.suite(fake, fake, fake, fake, root / "absent-support", output, baseline=31)
            self.assertFalse(output.exists())

    def test_cli_versions_and_complete_flags_are_strict_for_each_pair(self):
        island = "--activity-island | --activity-island-check"
        icons = "--desktop-icons | --desktop-icons-check"
        for revision, old, new in ((30, "30", "30"), (31, "31", "32")):
            for overlay in (False, True):
                version = "HarborDesk Dock 0.6.0-preview." + (new if overlay else old)
                help_text = (island if revision == 31 else "") + (" | " + icons if overlay else "")
                smoke.verify_cli(version, help_text, baseline=revision, overlay=overlay)
                for bad_version, bad_help in ((version + "-wrong", help_text),
                                              (version, help_text.replace("--desktop-icons-check", "") if overlay
                                               else help_text + " | --desktop-icons-check")):
                    with self.assertRaises(AssertionError):
                        smoke.verify_cli(bad_version, bad_help, baseline=revision, overlay=overlay)
        with self.assertRaisesRegex(AssertionError, "activity_island_help_changed"):
            smoke.verify_cli("HarborDesk Dock 0.6.0-preview.32", icons, baseline=31, overlay=True)

    def test_native_menu_is_unique_and_preserves_adjacent_ids(self):
        entries = [(165, "检查更新", False), (168, "截图与标注", False),
                   (169, "统一设置", False), (173, "音频频谱", False), (175, "桌面图标管理", False)]
        smoke.verify_menu(entries)
        for wrong in (entries + [(174, "错误占用", False)], entries + [entries[-1]],
                      [*entries[:-1], (175, "错误标题", False)],
                      [*entries[:-1], (175, "桌面图标管理", True)]):
            with self.assertRaises(AssertionError):
                smoke.verify_menu(wrong)
        smoke.verify_menu(entries[:-1], old=True)
        with self.assertRaises(AssertionError):
            smoke.verify_menu(entries, old=True)

    def test_archive_traversal_duplicate_and_drive_paths_are_refused(self):
        for names in (("HarborDesk/../escape",), ("HarborDesk/C:/escape",),
                      ("HarborDesk/a", "HarborDesk/A"), ("HarborDesk/a\\b",)):
            with self.subTest(names=names), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                archive = root / "input.zip"
                with zipfile.ZipFile(archive, "w") as output:
                    for name in names:
                        entry = zipfile.ZipInfo(name)
                        entry.filename = name  # Bypass Windows writer normalization for this malformed fixture.
                        output.writestr(entry, "synthetic")
                with self.assertRaises(ValueError):
                    prepare.extract(archive, root / "output", "HarborDesk/")

    def test_git_patch_adds_files_and_retains_exact_line_endings(self):
        for ending in (b"\n", b"\r\n", b""):
            with self.subTest(ending=ending), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                old = root / "existing.txt"
                before, after = b"before" + ending, b"after" + ending
                added = "synthetic/中文.txt"
                raw = "本地合成".encode("utf8") + ending
                old.write_bytes(before)
                patch = (exporter.file_patch("existing.txt", before, after, exists=True)
                         + exporter.file_patch(added, b"", raw, exists=False)).encode("utf8")
                for flags in (["--check"], []):
                    run = subprocess.run(["git", "apply", *flags], input=patch, cwd=root, capture_output=True)
                    self.assertEqual(run.returncode, 0, run.stderr.decode("utf8", errors="replace"))
                self.assertEqual(old.read_bytes(), after)
                self.assertEqual((root / added).read_bytes(), raw)

    def test_extract_uses_only_selected_prefix_and_exact_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with zipfile.ZipFile(root / "input.zip", "w") as output:
                output.writestr("other/file", b"skip")
                output.writestr("HarborDesk/a/b.txt", b"synthetic\r\nbytes")
            values = prepare.extract(root / "input.zip", root / "output", "HarborDesk/")
            self.assertEqual(set(values), {"a/b.txt"})
            self.assertEqual((root / "output/a/b.txt").read_bytes(), b"synthetic\r\nbytes")

    def test_profile_entry_has_no_implicit_global_environment_mutation(self):
        self.assertIn('root.join("HarborDesk").join("DesktopIcons")', prepare.DESKTOP_ICONS_RS)
        self.assertIn('#[cfg(feature = "desktop-icons-qa")]', prepare.DESKTOP_ICONS_RS)
        self.assertNotIn("set_var", prepare.DESKTOP_ICONS_RS)
        self.assertNotIn("Music", prepare.DESKTOP_ICONS_RS)

    def test_required_evidence_levels_remain_separate(self):
        self.assertGreaterEqual(len(smoke.REQUIRED), 21)
        for key in ("native_shell_unavailable", "old_new_old_wal", "fixture_registration_rejected",
                    "preserve_unrelated_parameters", "dock_live_menu_keyboard", "native_cli_readonly_close"):
            self.assertIn(key, smoke.REQUIRED)

    def test_stamp_detects_content_and_time_changes(self):
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "synthetic.json"
            self.assertIsNone(smoke.stamp(file))
            file.write_bytes(b'{"version":8}')
            before = smoke.stamp(file)
            file.write_bytes(b'{"version":9}')
            self.assertNotEqual(before["sha256"], smoke.stamp(file)["sha256"])

    def test_wrong_binary_hash_stops_before_creating_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = root / "base"
            (base / "development30-final3").mkdir(parents=True)
            (base / "development30-final3/HarborDock.exe").write_bytes(b"synthetic-unqualified-exe")
            output = root / "new-output"
            with self.assertRaisesRegex(ValueError, "frozen_input_hash_mismatch"):
                prepare.prepare(base, root / "module", output)
            self.assertFalse(output.exists())

    def test_preparation_preserves_existing_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            marker = root / "marker"
            marker.write_bytes(b"preserve")
            with self.assertRaisesRegex(ValueError, "output_must_be_new"):
                prepare.prepare(root / "base", root / "module", root)
            self.assertEqual(marker.read_bytes(), b"preserve")

    def test_failed_native_run_cannot_become_a_final_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, value in (("native.json", {"passed": False, "run_scope": "development_integration_on_30"}),
                                ("patch-readback.json", {}), ("prepared.json", {})):
                (root / name).write_text(json.dumps(value), encoding="utf8")
            with self.assertRaisesRegex(ValueError, "complete_native_development_run_required"):
                finalizer.finalize(root, root / "native.json", root / "rust.log", root / "python.log", root / "probe.json")
            self.assertFalse((root / "development.json").exists())


if __name__ == "__main__":
    unittest.main()
