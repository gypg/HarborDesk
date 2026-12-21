"""Offline contract tests; importing the runner does not create a window/device."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import development as dev
import native_smoke as qa


class NativeContract(unittest.TestCase):
    def test_transient_graph_capture_retries_with_same_budget_and_never_becomes_pass(self):
        s = qa.Session.__new__(qa.Session)
        s.guard = lambda: None
        calls = []
        def eventually():
            calls.append(1)
            if len(calls) == 1:
                raise qa.Pending("private_graph_readback_not_observable")
            return True
        s.wait(eventually, "failed", seconds=.1)
        self.assertEqual(len(calls), 2)
        def never():
            raise qa.Pending("private_graph_readback_not_observable")
        with self.assertRaises(qa.Pending):
            s.wait(never, "failed", seconds=0)

    def test_system_ok_dialog_can_use_idcancel_and_still_requires_ownership(self):
        class Native:
            owner = 34
            def GetDlgItem(self, hwnd, id_):
                return 56 if id_ == 2 else 0
            def GetParent(self, child):
                return 12
            def pid(self, child):
                return self.owner
            def GetClassNameW(self, child, text, length):
                text.value = "Button"
        n = Native()
        self.assertEqual(qa.message_box_button(n, 12, 34), 56)
        n.owner = 90
        self.assertIsNone(qa.message_box_button(n, 12, 34))

    def test_child_requires_job_membership_and_exact_executable(self):
        for in_job, actual in [(False, "same"), (True, "other"), (False, "other")]:
            with self.assertRaisesRegex(qa.Failure, "foreign_process"):
                qa.valid_owner(in_job, actual, "same")
        qa.valid_owner(True, "same", "same")

    def test_readiness_waits_for_all_controls_and_checks_parent_and_pid(self):
        class Native:
            absent = 4706
            foreign_parent = None
            foreign_pid = None
            def GetDlgItem(self, hwnd, id_):
                return id_ if id_ != self.absent else 0
            def GetParent(self, child):
                return 99 if child == self.foreign_parent else 12
            def pid(self, child):
                return 98 if child == self.foreign_pid else 34
        n = Native()
        self.assertEqual(qa.validate_controls(n, 12, 34), [4706])
        n.absent = None
        self.assertEqual(qa.validate_controls(n, 12, 34), [])
        n.foreign_parent, n.foreign_pid = 4701, 4702
        self.assertEqual(qa.validate_controls(n, 12, 34), [4701, 4702])

    def test_native_receipt_rejects_missing_failure_and_cleanup_cases(self):
        names = ["initial_idle", "start_stop", "hidden_minimized", "no_endpoint", "route_loss",
                 "inflight_close", "injected_gain", "zero_pcm", "no_packets"]
        lines = ["SPECTRUM_CASE " + name + " ok=true" for name in names]
        lines += [f"SPECTRUM_CASE owned_close active={active} loop_exited=true worker_joined=true" for active in ("false", "true")]
        lines += ["PASS hidden native spectrum: fixtures"]
        self.assertEqual(len(qa.required_native_markers("\n".join(lines))), 11)
        for line in lines:
            with self.assertRaises(qa.Failure):
                qa.required_native_markers("\n".join(s for s in lines if s != line))

    def test_fixture_profile_is_unique_and_read_snapshot_detects_mtime(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            a, b = root / "a", root / "b"
            env_a, env_b = qa.profile(a), qa.profile(b)
            self.assertNotEqual(env_a["LOCALAPPDATA"], env_b["LOCALAPPDATA"])
            self.assertNotEqual(qa.snapshot(a), qa.snapshot(b))
            before = qa.snapshot(a)
            sentinel = a / "local/qa-sentinel.bin"
            sentinel.write_bytes(b"modified")
            self.assertNotEqual(before, qa.snapshot(a))

    def test_profile_does_not_inherit_external_harbor_qa_overrides(self):
        with tempfile.TemporaryDirectory() as temporary:
            with patch.dict(qa.os.environ, {"HARBOR_THEME_QA_DESKTOP": "external", "HARBORDOCK_FRAME_TRACE": "external"}):
                env = qa.profile(Path(temporary) / "profile")
            self.assertFalse(any(key.upper().startswith("HARBOR") for key in env))
            self.assertEqual(env["TEMP"], env["TMP"])
            self.assertTrue(Path(env["TEMP"]).is_dir())

    def test_menu_id_keeps_theme_commands_reserved(self):
        self.assertEqual(qa.MENU_ID, 173)
        self.assertNotIn(qa.MENU_ID, (169, 170, 171, 172))


class BasePairing(unittest.TestCase):
    def test_patch_rejects_recursive_rustfmt_changes_to_unrelated_modules(self):
        dev.check_patch_scope(["Cargo.toml", "crates/dock-preview/src/main.rs", "tools/spectrum30-native/native_smoke.py"])
        for name in ("crates/dock-preview/src/scene.rs", "crates/dock-preview/src/window/pin_qa.rs",
                     "crates/dock-preview/src/window/pin_ui.rs", "crates/todo-core/src/lib.rs"):
            with self.assertRaisesRegex(RuntimeError, "unrelated file"):
                dev.check_patch_scope([name])

    def fixture(self, root):
        theme = root / "theme"
        theme.mkdir()
        base = root / "base29-source"
        base.mkdir()
        (base / "one.rs").write_text("// exact\n", encoding="utf-8")
        (root / "baseline29").mkdir()
        (root / "baseline29/HarborDock.exe").write_bytes(b"test-exe")
        manifest = {"files": [{"path": "one.rs", "sha256": dev.sha(base / "one.rs"), "bytes": (base / "one.rs").stat().st_size}]}
        dev.write_json(root / "base29-source-manifest.json", manifest)
        proof = {"binary_sha256": dev.sha(root / "baseline29/HarborDock.exe"),
                 "source_manifest_sha256": dev.sha(root / "base29-source-manifest.json")}
        dev.write_json(root / "baseline29/freeze.json", proof)
        receipt = {"candidate_sha256": proof["binary_sha256"], "candidate_proof_sha256": dev.sha(root / "baseline29/freeze.json"),
                   "passed": True, "status": "DEVELOPMENT_PASS"}
        dev.write_json(theme / "theme-native-final.json", receipt)
        return theme, receipt

    def test_binary_receipt_and_source_all_match(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            theme, _ = self.fixture(root)
            dev.verify_base(root, theme)
            self.assertEqual(json.loads((root / "base-pairing-verified.json").read_text())["source_files_matched"], 1)

    def test_old_report_cannot_qualify_new_executable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            theme, receipt = self.fixture(root)
            receipt["candidate_sha256"] = "0" * 64
            dev.write_json(theme / "theme-native-final.json", receipt)
            with self.assertRaisesRegex(RuntimeError, "pairing differs"):
                dev.verify_base(root, theme)

    def test_source_modified_after_freeze_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            theme, _ = self.fixture(root)
            (root / "base29-source/one.rs").write_text("// stale\n", encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "baseline source differs"):
                dev.verify_base(root, theme)


if __name__ == "__main__":
    unittest.main(verbosity=2)
