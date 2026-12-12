"""Delivery contracts with actual pinned package members and owned temp files."""
import base64
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import zipfile
from unittest.mock import patch
import config
import package
import rebuild_source


class PackageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.expected = package.members(config.Q / "product43-1", config.Q / "product42-1/HarborDock.exe")

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="pc41-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def test_actual_products_are_pinned(self):
        self.assertEqual(config.digest(self.expected["43/HarborDock.exe"]), config.NEW_SHA)
        self.assertEqual(config.digest(self.expected["42/HarborDock.exe"]), config.OLD_SHA)

    def test_two_host_coverage_counts_include_every_route_and_negative(self):
        self.assertEqual(package.coverage_counts(), {
            "direct": 20, "cmd": 20, "tamper_rejections": 76, "processes": 117,
        })

    def test_source_archive_metadata_names_the_frozen_43_input(self):
        self.assertEqual(package.SOURCE_ARCHIVE_KIND, "frozen_preview43_source_archive")

    def test_all_product_routes_and_checks_have_commands(self):
        for version in ("42", "43"):
            for name in config.CHECKS:
                if name in config.ROUTES:
                    self.assertIn(name + "-" + version + ".cmd", self.expected)
                self.assertIn(name + "-Check-" + version + ".cmd", self.expected)
        self.assertIn("Start-43.cmd", self.expected)
        self.assertIn("Rollback-42.cmd", self.expected)

    def test_runner_keeps_two_distinct_settings_results(self):
        text = self.expected["Start-Trial.ps1"].decode("utf-8-sig")
        self.assertIn(config.CHECKS["Settings"][1], text)
        self.assertIn(config.OLD_SETTINGS_CHECK, text)
        self.assertNotRegex(text, r"@[A-Z_]+@")

    def test_runner_hash_guard_precedes_process_start(self):
        text = self.expected["Start-Trial.ps1"].decode("utf-8-sig")
        self.assertLess(text.index("unexpected_trial_executable"), text.index("[Diagnostics.Process]::Start"))
        self.assertIn("[IO.FileShare]::Read", text)
        self.assertIn("unexpected_link_in_trial", text)

    def test_runner_bounds_wait_and_pipe_completion(self):
        text = self.expected["Start-Trial.ps1"].decode("utf-8-sig")
        self.assertIn("if($WidgetStyleCheck){540000}else{300000}", text)
        self.assertIn("$stdout.Wait(5000)", text)
        self.assertIn("check_output_timeout", text)

    def test_manifest_covers_every_other_member(self):
        rows = dict((line[66:], line[:64]) for line in self.expected["SHA256SUMS"].decode().splitlines())
        self.assertEqual(set(rows), self.expected.keys() - {"SHA256SUMS"})
        self.assertTrue(all(config.digest(self.expected[name]) == value for name, value in rows.items()))

    def test_CMD_uses_environment_for_special_paths_and_host(self):
        for name, data in self.expected.items():
            if name.endswith(".cmd"):
                text = data.decode("ascii")
                self.assertIn('set "HARBOR_TRIAL_DIRECTORY=%~dp0"', text)
                encoded = text.split('-EncodedCommand ', 1)[1].splitlines()[0]
                boot = base64.b64decode(encoded).decode('utf-16le')
                self.assertIn("$env:HARBOR_TRIAL_DIRECTORY", boot)
                self.assertLess(boot.index('[Console]::OutputEncoding='), boot.index('$env:HARBOR_TRIAL_DIRECTORY'))
                self.assertIn("HARBOR_TRIAL_HOST", text)
                self.assertNotIn("cd /d", text.lower())

    def test_zip_extract_preserves_actual_bytes(self):
        z = self.root / "a.zip"
        files = {"43/HarborDock.exe": b"owned", "中文 [] &.txt": "原字节".encode()}
        package.write_zip(files, z)
        package.extract(z, files, self.root / "中文 [] &")
        self.assertEqual((self.root / "中文 [] &/中文 [] &.txt").read_bytes(), files["中文 [] &.txt"])

    def test_zip_inventory_rejects_extra(self):
        z = self.root / "a.zip"
        package.write_zip({"a": b"a", "extra": b"e"}, z)
        with self.assertRaisesRegex(ValueError, "inventory"):
            package.extract(z, {"a": b"a"}, self.root / "out")

    def test_zip_member_tamper_rejected(self):
        z = self.root / "a.zip"
        package.write_zip({"a": b"changed"}, z)
        with self.assertRaisesRegex(ValueError, "bytes"):
            package.extract(z, {"a": b"original"}, self.root / "out")

    def test_traversal_rejected(self):
        z = self.root / "a.zip"
        package.write_zip({"../escape": b"owned"}, z)
        with self.assertRaisesRegex(ValueError, "member"):
            package.extract(z, {"../escape": b"owned"}, self.root / "out")
        self.assertFalse((self.root / "escape").exists())

    def test_unexpected_check_output_is_rejected(self):
        (self.root / "a").write_bytes(b"a")
        (self.root / "unexpected").write_bytes(b"x")
        with self.assertRaisesRegex(ValueError, "unexpected_trial_check_output"):
            package.preserved_members(self.root, {"a": b"a"})

    def test_check_output_allowlist_keeps_other_profile_files_out(self):
        self.assertTrue(package.permitted_check_output("profile/temp/oabc/result.json"))
        self.assertTrue(package.permitted_check_output("profile/common/Microsoft/Windows/Caches/cversions.2.db"))
        self.assertTrue(package.permitted_check_output("Microsoft/Windows/PowerShell/ModuleAnalysisCache"))
        self.assertFalse(package.permitted_check_output("Microsoft/Windows/PowerShell/other.txt"))
        self.assertFalse(package.permitted_check_output("profile/roaming/user.txt"))

    def test_rebuild_rejects_wrong_archive_before_output(self):
        z = self.root / "wrong.zip"
        z.write_bytes(b"wrong source")
        with self.assertRaisesRegex(ValueError, "identity"):
            rebuild_source.unpack(z, self.root / "out")
        self.assertFalse((self.root / "out").exists())

    def test_source_tree_serialization_matches_frozen_identity(self):
        files = config.inventory(config.Q / "product43-1/source")
        self.assertEqual(len(files), 979)
        self.assertEqual(config.tree_digest(files), config.TREE)
        raw = (config.Q / 'product43-1/workspace/stdout.log').read_text('utf-8')
        self.assertEqual(rebuild_source.top_level_counts(raw), (102, (1219, 0, 5, 0, 0)))

    def test_settings_output_requires_all_real_cases(self):
        text = (config.Q / 'product43-1/settings-native/settings-product.stdout.log').read_text('utf-8')
        self.assertEqual(config.check_output('Settings', 43, text)['native_cases'], 13)
        with self.assertRaisesRegex(ValueError, 'cases_failed'):
            config.check_output('Settings', 43, text.replace('"status":"PASS"', '"status":"FAIL"', 1))

    def test_settings_output_requires_native_cleanup(self):
        text = (config.Q / 'product43-1/settings-native/settings-product.stdout.log').read_text('utf-8')
        with self.assertRaisesRegex(ValueError, 'lifecycle_failed'):
            config.check_output('Settings', 43, text.replace('"private_desktop_closed":true', '"private_desktop_closed":false'))

    def test_settings_output_rejects_production_startup_write(self):
        text = (config.Q / 'product43-1/settings-native/settings-product.stdout.log').read_text('utf-8')
        with self.assertRaisesRegex(ValueError, 'HKCU_guard_failed'):
            config.check_output('Settings', 43, text.replace('"real_run_written":false', '"real_run_written":true', 1))


if __name__ == "__main__":
    unittest.main(verbosity=2)
