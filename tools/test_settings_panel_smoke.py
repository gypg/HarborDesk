"""纯解析/证明/流程门槛测试；产品原生证据由 settings_panel_smoke 另外生成。

  python -B -X utf8 -m unittest discover -s tools -p test_settings_panel_smoke.py -v
这些测试不创建原生窗口，不抓屏，不运行产品程序。
"""

from __future__ import annotations

import contextlib
import copy
import ctypes
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import settings_panel_smoke as s


def receipt(version=s.PREVIOUS_VERSION, digest="a" * 64):
    return {"version": version, "binary_sha256": digest, "clean_source_binary_identical": True,
            "product_source_commit": "b" * 40, "workspace_tests": {"passed": 40, "failed": 0},
            "native_suite": {"passed": True, "exe_sha256": digest,
                             "cases": {"settings_predecessor": {"passed": True, "exit_code": 0}}}}


class JsonTests(unittest.TestCase):
    def test_strict_utf8_object(self):
        self.assertEqual(s.decode_json(b'\xef\xbb\xbf{"version":1}'), {"version": 1})

    def test_reject_bad_and_ambiguous_json(self):
        for data in (b'[]', b'{', b'{"v":NaN}', b'{"v":Infinity}', b'{"v":1,"v":2}',
                     b'{"v":{"a":1,"a":2}}', b'\xff', b'{}garbage', b' ' * (s.LIMIT + 1)):
            with self.subTest(data=data[:40]), self.assertRaises(s.Failure):
                s.decode_json(data)

    def test_limited_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "too-large.json"
            with path.open("wb") as stream:
                stream.truncate(s.LIMIT + 10)
            with self.assertRaisesRegex(s.Failure, "json_too_large"):
                s.read_json(path)


class ReceiptTests(unittest.TestCase):
    def test_existing_receipt_shape(self):
        s.validate_receipt(receipt(), s.PREVIOUS_VERSION, "a" * 64)
        for preview in (24, 25):
            version = f"HarborDesk Dock 0.6.0-preview.{preview}"
            s.validate_receipt(receipt(version), version, "a" * 64)

    def test_wrong_version_and_binary_rejected(self):
        for field, value in (("version", s.CURRENT_VERSION), ("binary_sha256", "c" * 64),
                             ("binary_sha256", "A" * 64), ("binary_sha256", "short")):
            proof = receipt()
            proof[field] = value
            with self.subTest(field=field, value=value), self.assertRaises(s.Failure):
                s.validate_receipt(proof, s.PREVIOUS_VERSION, "a" * 64)

    def test_freeze_is_not_release_acceptance(self):
        freeze = {"version": s.PREVIOUS_VERSION, "binary_sha256": "a" * 64}
        with self.assertRaises(s.Failure):
            s.validate_receipt(freeze, s.PREVIOUS_VERSION, "a" * 64)
        freeze.update(source_commit="b" * 40)
        s.validate_receipt(freeze, s.PREVIOUS_VERSION, "a" * 64, development=True)
        freeze.update(proof_kind="development-freeze", frozen=True, released=False)
        s.validate_receipt(freeze, s.PREVIOUS_VERSION, "a" * 64, development=True)
        with self.assertRaises(s.Failure):
            s.validate_receipt(freeze, s.PREVIOUS_VERSION, "a" * 64)

    def test_development_must_be_explicit_frozen(self):
        for updates in ({}, {"proof_kind": "development-freeze"}, {"proof_kind": "development-freeze", "frozen": 1},
                        {"proof_kind": "settings-runner-freeze", "frozen": True}):
            proof = receipt()
            proof["source_commit"] = "b" * 40
            proof.update(updates)
            if not updates:
                s.validate_receipt(proof, s.PREVIOUS_VERSION, "a" * 64, development=True)
            else:
                with self.subTest(updates=updates), self.assertRaises(s.Failure):
                    s.validate_receipt(proof, s.PREVIOUS_VERSION, "a" * 64, development=True)
        for commit in (None, "b" * 39, "B" * 40):
            proof = dict(receipt(), source_commit=commit)
            with self.assertRaises(s.Failure):
                s.validate_receipt(proof, s.PREVIOUS_VERSION, "a" * 64, development=True)

    def test_each_failure_bit_prevents_acceptance(self):
        variants = []
        for field, value in (("released", False), ("rejected", True), ("passed", False), ("ok", False),
                             ("clean_source_binary_identical", False), ("product_source_commit", "x")):
            bad = receipt()
            bad[field] = value
            variants.append(bad)
        for section, field, value in (("workspace_tests", "failed", 1), ("workspace_tests", "failed", False),
                                      ("workspace_tests", "passed", 0), ("native_suite", "passed", False),
                                      ("native_suite", "exe_sha256", "c" * 64), ("native_suite", "cases", {})):
            bad = receipt()
            bad[section][field] = value
            variants.append(bad)
        for field, value in (("passed", False), ("exit_code", 3), ("exit_code", False), ("timed_out", True)):
            bad = receipt()
            bad["native_suite"]["cases"]["settings_predecessor"][field] = value
            variants.append(bad)
        for index, proof in enumerate(variants):
            with self.subTest(index=index), self.assertRaises(s.Failure):
                s.validate_receipt(proof, s.PREVIOUS_VERSION, "a" * 64)


class RunnerProofTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        for name in ("Cargo.toml", "Cargo.lock"):
            (self.root / name).write_text("test source", encoding="utf-8")
        for name in s.RUNNER_CRATES:
            root = self.root / "crates" / name
            (root / "src").mkdir(parents=True)
            (root / "Cargo.toml").write_text("test source", encoding="utf-8")
            (root / "src" / ("main.rs" if name == "settings-ui-runner" else "lib.rs")).write_text("fn source() {}")
        for name in ("win32.rs", "model.rs", "profile.rs"):
            (self.root / "crates/settings-panel/src" / name).write_text("source")
        self.proof = {"proof_kind": "settings-runner-freeze", "version": s.RUNNER_VERSION,
                      "private_ime_policy": "runner_verified_noninput_thread_disabled",
                      "binary_sha256": "a" * 64, "sources": s.source_inventory(self.root)}

    def test_complete_source_binding(self):
        result = s.validate_runner(self.proof, "a" * 64, self.root)
        self.assertRegex(result, r"^[0-9a-f]{64}$")

    def test_missing_or_changed_source_rejected(self):
        for action in ("changed", "new", "missing"):
            with self.subTest(action=action):
                path = self.root / "crates/settings-panel/src" / ("extra.rs" if action == "new" else "model.rs")
                before = path.read_bytes() if path.exists() else None
                if action == "missing":
                    path.unlink()
                else:
                    path.write_text("changed")
                with self.assertRaises(s.Failure):
                    s.validate_runner(self.proof, "a" * 64, self.root)
                if before is None:
                    path.unlink()
                else:
                    path.write_bytes(before)

    def test_incomplete_or_duplicate_source_list_rejected(self):
        for rows in ([], self.proof["sources"][:-1], self.proof["sources"] * 2):
            proof = dict(self.proof, sources=rows)
            with self.assertRaises(s.Failure):
                s.validate_runner(proof, "a" * 64, self.root)

    def test_no_source_path_escape(self):
        for name in ("../outside.rs", "/absolute", "C:/private", "crates\\wrong", "./Cargo.toml", ""):
            proof = copy.deepcopy(self.proof)
            proof["sources"][0]["path"] = name
            with self.subTest(name=name), self.assertRaises(s.Failure):
                s.validate_runner(proof, "a" * 64, self.root)

    def test_different_binary_rejected(self):
        with self.assertRaisesRegex(s.Failure, "runner_proof_wrong_binary"):
            s.validate_runner(self.proof, "c" * 64, self.root)


class ContractTests(unittest.TestCase):
    def test_remote_edit_text_uses_timed_gettext_messages(self):
        native = object.__new__(s.Native)
        calls = []
        def msg(hwnd, code, wp=0, lp=0):
            calls.append(code)
            if code == 0xE:
                return 4
            self.assertEqual((code, wp), (0xD, 6))
            value = ctypes.cast(lp, ctypes.POINTER(ctypes.c_wchar))
            for index, char in enumerate("只读状态\0"):
                value[index] = char
            return 4
        native.msg = msg
        self.assertEqual(native.text(123), "只读状态")
        self.assertEqual(calls, [0xE, 0xD])

    def test_empty_private_desktop_is_not_enumeration_error(self):
        s.enumeration_succeeded(False, 0)
        s.enumeration_succeeded(True, 0)
        with self.assertRaisesRegex(s.Failure, "private_desktop_enumeration_failed"):
            s.enumeration_succeeded(False, 5)

    def test_actual_versions(self):
        s.validate_versions(s.CURRENT_VERSION, s.PREVIOUS_VERSION, "release", 27)
        s.validate_versions(s.CURRENT_VERSION, s.PREVIOUS_VERSION, "development-freeze", 27)
        for preview in (24, 25):
            s.validate_versions(s.RUNNER_VERSION, f"HarborDesk Dock 0.6.0-preview.{preview}", "development-runner", preview)

    def test_reject_nonadjacent_or_runner_masquerade(self):
        for candidate, previous, mode, preview in (
            (s.CURRENT_VERSION, "HarborDesk Dock 0.6.0-preview.25", "release", 27),
            (s.RUNNER_VERSION, s.PREVIOUS_VERSION, "release", 27),
            (s.CURRENT_VERSION, s.PREVIOUS_VERSION, "development-runner", 27),
            (s.CURRENT_VERSION, "HarborDesk Dock 0.6.0-preview.25", "development-runner", 25),
            (s.CURRENT_VERSION + "\nPASS", s.PREVIOUS_VERSION, "release", 27),
        ):
            with self.subTest(candidate=candidate, mode=mode), self.assertRaises(s.Failure):
                s.validate_versions(candidate, previous, mode, preview)

    def test_all_required_checks_are_mandatory(self):
        for mode in ("release", "development-freeze", "development-runner"):
            checks = {name: True for name in s.required_checks(mode)}
            result = s.complete({"mode": mode, "checks": checks})
            self.assertTrue(result["passed"])
            self.assertEqual(result["release_qualification"], mode == "release")
            self.assertEqual(bool(result["pending"]), mode != "release")
            for name in checks:
                for value in (False, 1, None):
                    bad = dict(checks, **{name: value})
                    with self.subTest(mode=mode, name=name, value=value), self.assertRaises(s.Failure):
                        s.complete({"mode": mode, "checks": bad})
                bad = dict(checks)
                del bad[name]
                with self.assertRaises(s.Failure):
                    s.complete({"mode": mode, "checks": bad})

    def test_menu_label_and_unique_id(self):
        s.check_settings_menu([(169, "统一设置", 0)], present=True)
        s.check_settings_menu([(164, "系统性能", 0)], present=False)
        for rows in ([], [(169, "其他", 0)], [(169, "统一设置", 0)] * 2):
            with self.assertRaises(s.Failure):
                s.check_settings_menu(rows, present=True)
        with self.assertRaises(s.Failure):
            s.check_settings_menu([(169, "统一设置", 0)], present=False)

    def test_inherited_panel_ids_include_performance_updates_and_capture(self):
        labels = {164: "系统性能", 165: "检查更新", 168: "截图与标注", 169: "统一设置"}
        old = [(ident, labels.get(ident, "既有面板"), 0) for ident in s.INHERITED_PANELS]
        s.check_inherited_panels(old, settings=False)
        s.check_inherited_panels(old + [(s.MENU, "统一设置", 0)], settings=True)
        self.assertEqual(s.INHERITED_PANELS, (*range(151, 166), 168))

    def test_missing_duplicate_reordered_or_disabled_inherited_panel_fails(self):
        labels = {164: "系统性能", 165: "检查更新", 168: "截图与标注", 169: "统一设置"}
        rows = [(ident, labels.get(ident, "既有面板"), 0) for ident in (*s.INHERITED_PANELS, s.MENU)]
        variants = [rows[:-1], rows + [rows[-1]], list(reversed(rows))]
        for ident in (164, 165, 168):
            variants.append([row for row in rows if row[0] != ident])
            for replacement in ((ident, "错误名称", 0), (ident, labels[ident], 1),
                                (ident, labels[ident], 2)):
                variants.append([replacement if row[0] == ident else row for row in rows])
        for index, variant in enumerate(variants):
            with self.subTest(index=index), self.assertRaises(s.Failure):
                s.check_inherited_panels(variant, settings=True)
        with self.assertRaises(s.Failure):
            s.check_inherited_panels(rows, settings=False)

    def test_product_evidence_requires_original_capture_and_real_dock_roundtrip(self):
        for mode in ("release", "development-freeze"):
            needed = s.required_checks(mode)
            self.assertEqual(len(needed), 29)
            self.assertTrue({"dock_menu_169", "capture168_opens_without_capture",
                             "capture_native_self_check", "inherited_panel_commands",
                             "candidate_real_dock_and_clock", "foreground_unchanged"} <= needed)
        self.assertNotIn("dock_menu_169", s.required_checks("development-runner"))

    def test_saved_schema_and_fingerprint(self):
        with tempfile.TemporaryDirectory() as tmp:
            local = Path(tmp)
            self.assertEqual(s.states(local), (None, None, None))
            s.seed(local, s.expected())
            s.check_saved(local, s.expected())
            before = s.states(local)
            s.unchanged(local, before)
            path = local / s.CONFIGS[0]
            stat = path.stat()
            os.utime(path, ns=(stat.st_atime_ns, stat.st_mtime_ns + 1_000_000_000))
            with self.assertRaises(s.Failure):
                s.unchanged(local, before)


class ArgvTests(unittest.TestCase):
    def test_position_and_named_cli(self):
        positional = s.parse_args(["new.exe", "old.exe", "report.json"])
        for flags in (("--report",), ("--out",)):
            named = s.parse_args(["new.exe", "--previous", "old.exe", flags[0], "report.json"])
            self.assertEqual((named.exe, named.previous, named.report), (positional.exe, positional.previous, positional.report))
            self.assertEqual(named.mode, "release")

    def test_runner_requires_both_proofs_and_exact_old_version(self):
        base = ["new.exe", "old.exe", "report.json", "--mode", "development-runner", "--previous-preview", "25",
                "--previous-proof", "old.json", "--candidate-proof", "runner.json", "--runner-source", "source"]
        self.assertEqual(s.parse_args(base).previous_preview, 25)
        for flag in ("--previous-proof", "--candidate-proof", "--runner-source", "--previous-preview"):
            args = list(base)
            index = args.index(flag)
            del args[index:index + 2]
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                s.parse_args(args)

    def test_reject_ambiguous_missing_or_inapplicable_arguments(self):
        for args in (["new.exe"], ["new.exe", "old.exe", "report.json", "--previous", "twice.exe"],
                     ["new.exe", "old.exe", "report.json", "--out", "twice.json"],
                     ["new.exe", "--previous", "old.exe", "--previous", "twice.exe", "--report", "report.json"],
                     ["new.exe", "--previous", "old.exe", "--report", "report.json", "--out", "twice.json"],
                     ["new.exe", "old.exe", "report.json", "--previous-preview", "25"],
                     ["new.exe", "old.exe", "report.json", "--mode", "development-freeze"],
                     ["new.exe", "old.exe", "report.json", "--runner-source", "source"]):
            with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                s.parse_args(args)

    def test_real_argparse_subprocess_rejects_wrong_receipt_before_native(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            new, old = root / "new.exe", root / "old.exe"
            new.write_bytes(b"not executed new")
            old.write_bytes(b"not executed old")
            proof = root / "proof.json"
            proof.write_text(json.dumps(receipt("HarborDesk Dock 0.6.0-preview.25", s.sha256(old))))
            for style in ("position", "named"):
                report = root / (style + ".json")
                argv = [str(new), str(old), str(report)] if style == "position" else [
                    str(new), "--previous", str(old), "--out", str(report)]
                proc = subprocess.run([sys.executable, "-B", "-X", "utf8", str(Path(s.__file__)), *argv,
                                       "--previous-proof", str(proof)], capture_output=True, timeout=15)
                self.assertEqual(proc.returncode, 1)
                result = json.loads(proc.stdout)
                self.assertEqual(result["reason"], "previous_proof_wrong_version")
                self.assertFalse(result["release_qualification"])
                self.assertEqual(json.loads(report.read_text()), result)
                self.assertNotIn(str(root), proc.stdout.decode())
                self.assertEqual(proc.stderr, b"")

    def test_existing_output_is_never_overwritten_or_product_launched(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "existing.json"
            report.write_bytes(b"original receipt")
            with patch.object(s, "suite", side_effect=AssertionError("must not launch")) as run:
                with contextlib.redirect_stdout(io.StringIO()) as output:
                    code = s.main(["missing.exe", "old.exe", str(report)])
                self.assertEqual(code, 1)
                self.assertEqual(json.loads(output.getvalue())["reason"], "new_report_unavailable")
                run.assert_not_called()
            self.assertEqual(report.read_bytes(), b"original receipt")

    def test_internal_errors_do_not_leak_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "new.json"
            with patch.object(s, "suite", side_effect=OSError("C:\\personal\\name")):
                with contextlib.redirect_stdout(io.StringIO()) as output:
                    self.assertEqual(s.main(["missing.exe", "old.exe", str(report)]), 1)
                self.assertEqual(json.loads(output.getvalue())["reason"], "OSError")
                self.assertNotIn("personal", output.getvalue())

    def test_failure_retains_completed_checkpoints(self):
        def failed(args, *, progress):
            progress.update(checks={"drafts_no_write": True}, candidate_version=s.RUNNER_VERSION)
            raise s.Failure("owned_window_close_timeout")
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "failed.json"
            with patch.object(s, "suite", side_effect=failed), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(s.main(["new.exe", "old.exe", str(report)]), 1)
            result = json.loads(output.getvalue())
            self.assertFalse(result["passed"])
            self.assertEqual(result["checks"], {"drafts_no_write": True})
            self.assertEqual(result["reason"], "owned_window_close_timeout")


if __name__ == "__main__":
    unittest.main()
