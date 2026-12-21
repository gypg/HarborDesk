"""Harness tests, including owned native controls on an unactivated private desktop.

python -B -X utf8 tools/test_capture_panel_smoke.py
python -B -X utf8 tools/capture_panel_smoke.py --self-test

The native fixture below is a harness probe, not the .27 product. It obtains no
pixels. Product evidence requires the separate EXE --previous invocation.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

import capture_panel_smoke as smoke


OLD_SHA = "2" * 64  # Synthetic proof data, never a product allowlist.


def write_proof(path, **values):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(values), encoding="utf-8")
    return path


def freeze_proof(folder):
    return write_proof(Path(folder) / "freeze.json", version=smoke.PREVIOUS,
                       binary_sha256=OLD_SHA, source_commit="b" * 40)


def empty_snapshot():
    labels = {
        6500: "捕获当前屏幕", 6501: "当前窗口所在显示器", 6510: "另存 PNG…",
        6512: "尚未捕获。选择显示器后点击“捕获当前屏幕”；图像只保留在内存中。",
        6513: "Ctrl+S 另存 · Ctrl+Z/Y 撤销/重做 · Esc 取消手势/关闭", 6514: "关闭",
    }
    result = {}
    for ident in range(6500, 6515):
        cls = ("ComboBox" if ident in (6501, 6505, 6506)
               else "Static" if ident in (6512, 6513)
               else "HarborDesk.CapturePanel.Canvas.v1" if ident == 6511 else "Button")
        result[ident] = dict(enabled=ident not in range(6502, 6511), visible=True,
                             inside_client=True, text=labels.get(ident, "test"), **{"class": cls})
    return result


def complete_proof():
    return dict(scenarios={name: {"passed": True} for name in smoke.REQUIRED_SCENARIOS}, errors=[],
                binaries_unchanged=True, profile_sentinel_preserved=True,
                previous_evidence_unchanged=True, foreground_unchanged_at_checkpoints=True)


class ContractTests(unittest.TestCase):
    def test_exact_adjacent_versions(self):
        smoke.validate_versions("HarborDesk Dock 0.6.0-preview.27", "HarborDesk Dock 0.6.0-preview.26")
        for current, old in ((smoke.PREVIOUS, smoke.CURRENT), (smoke.CURRENT, smoke.CURRENT),
                             (smoke.CURRENT + "-candidate.1", smoke.PREVIOUS),
                             (smoke.CURRENT, "HarborDesk Dock 0.6.1-preview.26"),
                             (smoke.CURRENT, "HarborDesk Dock 0.6.0-preview.25")):
            with self.subTest(current=current, old=old), self.assertRaises(smoke.Failure):
                smoke.validate_versions(current, old)

    def test_explicit_freeze_requires_full_commit_and_is_development_evidence(self):
        with tempfile.TemporaryDirectory() as folder:
            path = freeze_proof(folder)
            proof = smoke.validate_previous_hash(OLD_SHA, previous_proof=path)
            self.assertEqual(proof["category"], "explicit_freeze_development")
            self.assertEqual(proof["source_commit"], "b" * 40)
            self.assertFalse(proof["publication_evidence_checked"])
            for commit in (None, "", "b" * 8, "b" * 39, "b" * 41, "x" * 40, 123):
                write_proof(path, version=smoke.PREVIOUS, binary_sha256=OLD_SHA, source_commit=commit)
                with self.subTest(commit=commit), self.assertRaisesRegex(smoke.Failure, "full_source_commit"):
                    smoke.validate_previous_hash(OLD_SHA, previous_proof=path)
            path = write_proof(Path(folder) / "arbitrary.json", version=smoke.PREVIOUS,
                               binary_sha256=OLD_SHA, source_commit="b" * 40)
            with self.assertRaisesRegex(smoke.Failure, "must_be_freeze_json"):
                smoke.validate_previous_hash(OLD_SHA, previous_proof=path)

    def test_public_default_is_document_pinned_not_a_binary_allowlist(self):
        with tempfile.TemporaryDirectory() as folder:
            path, portable = Path(folder) / "preview-26.json", Path(folder) / "portable-26.json"
            with patch.object(smoke, "PREVIOUS_PROOF", path), patch.object(smoke, "PORTABLE_PREVIOUS_PROOF", portable):
                with self.assertRaisesRegex(smoke.Failure, "previous_proof_missing"):
                    smoke.validate_previous_hash(OLD_SHA)
                for digest in ("3" * 64, "4" * 64):
                    write_proof(path, version=smoke.PREVIOUS, binary_sha256=digest)
                    proof = smoke.validate_previous_hash(digest)
                    self.assertEqual(proof["category"], "public_validation")
                    self.assertFalse(proof["publication_evidence_checked"])
                    with self.assertRaisesRegex(smoke.Failure, "binary_mismatch"):
                        smoke.validate_previous_hash(OLD_SHA)
                write_proof(path, version=smoke.PREVIOUS, binary_sha256=OLD_SHA, released=False)
                with self.assertRaisesRegex(smoke.Failure, "rejected_attempt"):
                    smoke.validate_previous_hash(OLD_SHA)
                # A rejected release can still be explicitly selected as a
                # source-pinned development freeze, without publication claims.
                explicit = freeze_proof(folder)
                self.assertEqual(smoke.validate_previous_hash(OLD_SHA, previous_proof=explicit)["category"],
                                 "explicit_freeze_development")

    def test_previous_proof_schema_is_bounded_and_unambiguous(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "freeze.json"
            for raw in (b"[]", b"{broken", b"\xff", b'{"x":1,"x":2}', b'{"x":NaN}',
                        b'{"x":Infinity}', b"{" * 1500):
                path.write_bytes(raw)
                with self.subTest(raw=raw[:32]), self.assertRaises(smoke.Failure):
                    smoke.validate_previous_hash(OLD_SHA, previous_proof=path)
            with patch.object(smoke, "PROOF_LIMIT", 32):
                path.write_bytes(b" " * 33)
                with self.assertRaisesRegex(smoke.Failure, "size_limit"):
                    smoke.validate_previous_hash(OLD_SHA, previous_proof=path)
            for version, digest in ((smoke.CURRENT, OLD_SHA), (smoke.PREVIOUS + "-candidate.1", OLD_SHA),
                                    (smoke.PREVIOUS, None), (smoke.PREVIOUS, "2" * 63),
                                    (smoke.PREVIOUS, "z" * 64), (smoke.PREVIOUS, "3" * 64)):
                write_proof(path, version=version, binary_sha256=digest, source_commit="b" * 40)
                with self.subTest(version=version, digest=digest), self.assertRaises(smoke.Failure):
                    smoke.validate_previous_hash(OLD_SHA, previous_proof=path)

    def test_available_publication_proofs_must_match_binary_version_and_commit(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            validation, portable = root / "preview-26.json", root / "portable-26.json"
            exe = root / "release/portable/HarborDock.exe"
            issued = exe.parent / "docs/verification.json"
            receipt_path = exe.parent.parent / "portable-receipt.json"
            identity = dict(version=smoke.PREVIOUS, binary_sha256=OLD_SHA, product_source_commit="b" * 40)
            receipt = dict(actual_extraction=True, exe_sha256=OLD_SHA, product_commit="b" * 40)
            rebuilt = dict(passed=True, binary_identical=True, version=smoke.PREVIOUS,
                           distributed_exe_sha256=OLD_SHA, rebuilt_exe_sha256=OLD_SHA, product_source_commit="b" * 40)
            public = dict(extracted_portable=receipt, extracted_cli={"--version": smoke.PREVIOUS},
                          rebuild_from_public_source_zip=rebuilt)
            write_proof(validation, **identity)
            write_proof(issued, **identity)
            write_proof(receipt_path, **receipt)
            write_proof(portable, **public)
            with patch.object(smoke, "PREVIOUS_PROOF", validation), patch.object(smoke, "PORTABLE_PREVIOUS_PROOF", portable):
                result = smoke.validate_previous_hash(OLD_SHA, previous=exe)
                self.assertTrue(result["publication_evidence_checked"])
                self.assertEqual(len(result["checks"]), 4)
                self.assertNotIn(str(root), json.dumps(result))
                for path, good, key, bad in (
                    (issued, identity, "version", smoke.CURRENT),
                    (issued, identity, "binary_sha256", "3" * 64),
                    (issued, identity, "product_source_commit", "c" * 40),
                    (receipt_path, receipt, "exe_sha256", "3" * 64),
                    (receipt_path, receipt, "actual_extraction", False),
                    (receipt_path, receipt, "product_commit", "c" * 40),
                    (portable, public, "extracted_cli", {"--version": smoke.CURRENT}),
                    (portable, public, "extracted_portable", dict(receipt, exe_sha256="3" * 64)),
                    (portable, public, "rebuild_from_public_source_zip", dict(rebuilt, version=smoke.CURRENT)),
                    (portable, public, "rebuild_from_public_source_zip", dict(rebuilt, rebuilt_exe_sha256="3" * 64)),
                ):
                    write_proof(path, **dict(good, **{key: bad}))
                    with self.subTest(key=key), self.assertRaises(smoke.Failure):
                        smoke.validate_previous_hash(OLD_SHA, previous=exe)
                    write_proof(path, **good)

    def test_new_and_previous_menu_contracts(self):
        update = (165, "检查更新", False)
        capture = (168, "截图与标注", False)
        smoke.verify_menu([update, capture])
        smoke.verify_menu([update], previous=True)
        for entries, old in (([], False), ([capture], False), ([update], False),
                             ([update, capture, capture], False),
                             ([update, (168, "截图与标注", True)], False),
                             ([update, (168, "截屏", False)], False),
                             ([update, capture], True), ([update, update], True),
                             ([(165, "检查更新", True)], True), ([], True)):
            with self.subTest(entries=entries, old=old), self.assertRaises(smoke.Failure):
                smoke.verify_menu(entries, previous=old)

    def test_empty_controls_have_readable_state(self):
        smoke.verify_empty_snapshot(empty_snapshot())
        for ident in range(6500, 6515):
            for field, value in (("visible", False), ("inside_client", False), ("class", "WrongClass")):
                snapshot = empty_snapshot()
                snapshot[ident][field] = value
                with self.subTest(ident=ident, field=field), self.assertRaises(smoke.Failure):
                    smoke.verify_empty_snapshot(snapshot)
        for ident in range(6500, 6515):
            snapshot = empty_snapshot()
            snapshot[ident]["enabled"] = not snapshot[ident]["enabled"]
            with self.subTest(ident=ident), self.assertRaises(smoke.Failure):
                smoke.verify_empty_snapshot(snapshot)

    def test_missing_control_and_nonempty_document_are_failures(self):
        for ident in range(6500, 6515):
            snapshot = empty_snapshot()
            del snapshot[ident]
            with self.subTest(ident=ident), self.assertRaises(smoke.Failure):
                smoke.verify_empty_snapshot(snapshot)
        snapshot = empty_snapshot()
        snapshot[6512]["text"] = "已捕获 120 × 80 像素。"
        with self.assertRaises(smoke.Failure):
            smoke.verify_empty_snapshot(snapshot)

    def test_capture_keyboard_activation_is_never_allowed(self):
        for ident in (6500, 6501, 6511, 6514):
            smoke.safe_key_contract(ident, 9)
            smoke.safe_key_contract(ident, 9, shift=True)
        smoke.safe_key_contract(None, 27)
        for ident, key in ((6500, 13), (6500, 32), (6501, 13), (6511, 32),
                           (6500, ord("S")), (6502, 9), (6510, 13), (6514, 0x7B),
                           (6514, 13), (6514, 32), (6501, 27)):
            with self.subTest(ident=ident, key=key), self.assertRaises(smoke.Failure):
                smoke.safe_key_contract(ident, key)
        with self.assertRaises(smoke.Failure):
            smoke.safe_key_contract(6514, 13, shift=True)

    def test_escape_close_does_not_require_keyup_to_an_already_destroyed_window(self):
        with (patch.object(smoke, "IS_WINDOW", side_effect=[True, False]),
              patch.object(smoke, "class_name", return_value=smoke.PANEL_CLASS),
              patch.object(smoke, "pid", return_value=123),
              patch.object(smoke, "ENABLED", return_value=True),
              patch.object(smoke, "POST", return_value=True) as post):
            smoke.queued_key(None, 100, None, smoke.VK_ESCAPE, closes=True)
        post.assert_called_once_with(100, smoke.WM_KEYDOWN, smoke.VK_ESCAPE, 1)

    def test_synthetic_receipt_and_prose_success_keep_separate_evidence(self):
        receipt = json.dumps(dict(capture_panel="pass", input="generated", hidden=True))
        result = smoke.check_synthetic(smoke.CliResult(0, receipt, ""))
        self.assertEqual(result["input"], "generated")
        self.assertFalse(result["screen_capture"])
        self.assertEqual(result["receipt"], "capture_panel_generated_json")
        self.assertEqual(smoke.check_synthetic(smoke.CliResult(0, smoke.SELF_CHECK_PASS, ""))["receipt"],
                         "capture_panel_generated_prose")
        for result in (smoke.CliResult(1, receipt, ""), smoke.CliResult(0, receipt, "failure"),
                       smoke.CliResult(0, '{"capture_panel":"pass","input":"screen","hidden":true}', ""),
                       smoke.CliResult(0, "{broken", ""), smoke.CliResult(0, "", ""),
                       smoke.CliResult(0, "PASS some other self-check", "")):
            with self.subTest(result=result), self.assertRaises(smoke.Failure):
                smoke.check_synthetic(result)

    def test_synthetic_alone_cannot_qualify_and_all_scenarios_gate_success(self):
        self.assertTrue(smoke.is_complete(complete_proof()))
        for name in smoke.REQUIRED_SCENARIOS:
            proof = complete_proof()
            del proof["scenarios"][name]
            with self.subTest(name=name):
                self.assertFalse(smoke.is_complete(proof))
        proof = complete_proof()
        proof["scenarios"] = {"hidden_generated_self_check": {"passed": True}}
        self.assertFalse(smoke.is_complete(proof))
        for field in ("binaries_unchanged", "previous_evidence_unchanged", "profile_sentinel_preserved",
                      "foreground_unchanged_at_checkpoints"):
            proof = complete_proof()
            proof[field] = False
            self.assertFalse(smoke.is_complete(proof))
        proof = complete_proof()
        proof["errors"].append({"stage": "failure", "reason": "test"})
        self.assertFalse(smoke.is_complete(proof))

    def test_errors_are_stable_and_do_not_publish_local_paths(self):
        proof = {"scenarios": {}, "errors": []}

        def bad():
            raise OSError(r"C:\private\profile\private-file")

        self.assertFalse(smoke.attempt(proof, "candidate", bad, "real_dock_empty_window"))
        self.assertEqual(proof["errors"], [{"stage": "candidate", "reason": "OSError"}])
        self.assertNotIn("private-file", json.dumps(proof))

    def test_explicit_environment_does_not_modify_process_environment(self):
        original = dict(os.environ)
        with tempfile.TemporaryDirectory() as folder:
            overrides = smoke.profile_environment(Path(folder) / "隔离 配置")
            self.assertEqual(set(overrides), {"LOCALAPPDATA", "APPDATA", "PROGRAMDATA", "TEMP", "TMP"})
            self.assertTrue(all(Path(value).is_absolute() and Path(value).is_dir() for value in overrides.values()))
            block = smoke.environment_block(overrides)
            entries = block[:].split("\0")
            self.assertTrue(block[:].endswith("\0\0"))
            self.assertIn("LOCALAPPDATA=" + overrides["LOCALAPPDATA"], entries)
            self.assertEqual(sum(entry.upper().startswith("LOCALAPPDATA=") for entry in entries), 1)
        self.assertEqual(dict(os.environ), original)
        for overrides in ({"BAD\0KEY": "value"}, {"KEY": "bad\0value"}, {"A=B": "bad"}, {"": "bad"}):
            with self.subTest(overrides=overrides), self.assertRaises(smoke.Failure):
                smoke.environment_block(overrides)

    def test_spawn_registers_its_exact_desktop_without_mutating_caller_environment(self):
        owner = smoke.PrivateDesktop()
        owner.name = "HarborCaptureQA-" + "a" * 32
        owner.job = 123
        owner.processes = []
        overrides = {smoke.TEST_DESKTOP_ENV: "wrong inherited desktop", "LOCALAPPDATA": r"C:\temporary-qa"}
        original = dict(overrides)
        registrations = []

        def launch(*args):
            entries = args[6][:].split("\0")
            registrations.extend(value for value in entries if value.upper().startswith(smoke.TEST_DESKTOP_ENV + "="))
            proc = smoke.c.cast(args[9], smoke.c.POINTER(smoke.Proc)).contents
            proc.hProcess, proc.hThread, proc.pid, proc.tid = 456, 789, 10, 11
            return True

        with (patch.object(smoke, "launch", side_effect=launch),
              patch.object(smoke, "ASSIGN_JOB", return_value=True),
              patch.object(smoke, "RESUME", return_value=0)):
            proc = owner.spawn(Path("synthetic.exe"), ("--capture",), overrides)
        self.assertEqual(registrations, [smoke.TEST_DESKTOP_ENV + "=" + owner.name])
        self.assertEqual(overrides, original)
        self.assertEqual(proc.pid, 10)

    def test_cli_requires_previous_and_separates_self_test(self):
        args = smoke.parse_args(["new.exe", "--previous", "old.exe", "--report", "new.json"])
        self.assertEqual((args.exe, args.previous, args.report), (Path("new.exe"), Path("old.exe"), Path("new.json")))
        self.assertIsNone(args.previous_proof)
        args = smoke.parse_args(["new.exe", "--previous", "old.exe", "--previous-proof", "proof/freeze.json"])
        self.assertEqual(args.previous_proof, Path("proof/freeze.json"))
        self.assertTrue(smoke.parse_args(["--self-test"]).self_test)
        for argv in ([], ["new.exe"], ["--self-test", "new.exe"], ["--self-test", "--report", "a.json"],
                     ["--self-test", "--previous-proof", "proof/freeze.json"],
                     ["new.exe", "--previous-proof", "proof/freeze.json"]):
            with self.subTest(argv=argv), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args(argv)

    def test_single_json_failure_report_and_no_overwrite(self):
        failure = dict(ok=False, passed=False, errors=[{"stage": "product", "reason": "fixture_failure"}])
        with tempfile.TemporaryDirectory() as folder:
            report = Path(folder) / "result.json"
            output = io.StringIO()
            with patch.object(smoke, "qualify", return_value=failure), contextlib.redirect_stdout(output):
                self.assertEqual(smoke.main(["new.exe", "--previous", "old.exe", "--report", str(report)]), 1)
            self.assertEqual(json.loads(output.getvalue()), failure)
            self.assertEqual(json.loads(report.read_bytes()), failure)
            contents = report.read_bytes()
            with patch.object(smoke, "qualify") as qualify, contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(["new.exe", "--previous", "old.exe", "--report", str(report)]), 1)
            qualify.assert_not_called()
            self.assertEqual(report.read_bytes(), contents)

    def test_main_passes_explicit_development_proof_to_qualifier(self):
        with patch.object(smoke, "qualify", return_value={"ok": True}) as qualify, contextlib.redirect_stdout(io.StringIO()):
            code = smoke.main(["new.exe", "--previous", "old.exe", "--previous-proof", "qa/freeze.json"])
        self.assertEqual(code, 0)
        qualify.assert_called_once_with(Path("new.exe"), Path("old.exe"), previous_proof=Path("qa/freeze.json"))

    def test_close_failure_diagnostics_remain_failure_evidence(self):
        proof = {"scenarios": {}, "errors": []}
        details = dict(window_still_exists=True, process_still_running=True, normal_exit=False,
                       cleanup_route="owned_job_close")

        def bad_close():
            raise smoke.Failure("keyboard_did_not_close_panel", details=details)

        self.assertFalse(smoke.attempt(proof, "cli_capture_empty", bad_close, "real_cli_empty_window"))
        self.assertEqual(proof["scenarios"]["cli_capture_empty"]["details"], details)
        self.assertFalse(proof["scenarios"]["cli_capture_empty"]["passed"])

    def test_wrong_candidate_version_never_reaches_capture_or_ui(self):
        with tempfile.TemporaryDirectory() as folder:
            current, old = Path(folder) / "new.exe", Path(folder) / "old.exe"
            current.write_bytes(b"synthetic new binary")
            old.write_bytes(b"synthetic old binary")

            def digest(path):
                return OLD_SHA if Path(path) == old else "1" * 64

            manifest = freeze_proof(folder)
            with (patch.object(smoke, "sha256", side_effect=digest),
                  patch.object(smoke, "FOREGROUND", return_value=123),
                  patch.object(smoke, "private_cli", return_value=smoke.CliResult(0, smoke.PREVIOUS, "")) as cli,
                  patch.object(smoke, "check_dock") as dock,
                  patch.object(smoke, "check_cli_panel") as panel):
                result = smoke.qualify(current, old, previous_proof=manifest)
            self.assertFalse(result["ok"])
            self.assertEqual(result["errors"], [{"stage": "qualification", "reason": "expected_exact_preview27_and_preview26"}])
            self.assertEqual([call.args[1] for call in cli.call_args_list], [("--version",), ("--version",)])
            dock.assert_not_called()
            panel.assert_not_called()

    def test_missing_or_wrong_proof_prevents_all_process_launches(self):
        with tempfile.TemporaryDirectory() as folder:
            current, old, manifest = Path(folder) / "new.exe", Path(folder) / "old.exe", Path(folder) / "preview-26.json"
            current.write_bytes(b"synthetic new binary")
            old.write_bytes(b"synthetic old binary")
            with (patch.object(smoke, "PREVIOUS_PROOF", manifest),
                  patch.object(smoke, "FOREGROUND", return_value=123),
                  patch.object(smoke, "private_cli") as cli, patch.object(smoke, "check_dock") as dock):
                result = smoke.qualify(current, old)
                self.assertFalse(result["ok"])
                self.assertEqual(result["errors"][0]["reason"], "previous_proof_missing")
                write_proof(manifest, version=smoke.PREVIOUS, binary_sha256="0" * 64)
                result = smoke.qualify(current, old)
                self.assertEqual(result["errors"][0]["reason"], "previous_proof_binary_mismatch")
                cli.assert_not_called()
                dock.assert_not_called()

    def test_facade_launch_order_and_synthetic_failure_are_separate(self):
        with tempfile.TemporaryDirectory() as folder:
            current, old = Path(folder) / "new.exe", Path(folder) / "old.exe"
            current.write_bytes(b"synthetic new binary")
            old.write_bytes(b"synthetic old binary")

            def digest(path):
                return OLD_SHA if Path(path) == old else "1" * 64

            manifest = freeze_proof(folder)
            for failed_check in (False, True):
                events = []
                checked = smoke.CliResult(1, "", "synthetic failure") if failed_check else smoke.CliResult(0, smoke.SELF_CHECK_PASS, "")
                with (patch.object(smoke, "sha256", side_effect=digest),
                      patch.object(smoke, "FOREGROUND", return_value=123),
                      patch.object(smoke, "private_cli", side_effect=[
                          smoke.CliResult(0, smoke.CURRENT, ""), smoke.CliResult(0, smoke.PREVIOUS, ""), checked]),
                      patch.object(smoke, "check_dock", side_effect=lambda e, p, **k: events.append(("dock", e, p, k))),
                      patch.object(smoke, "check_previous", side_effect=lambda e, p: events.append(("previous", e, p, {}))),
                      patch.object(smoke, "check_cli_panel", return_value={"empty": True})):
                    result = smoke.qualify(current, old, previous_proof=manifest)
                self.assertEqual([(event[0], event[1]) for event in events], [("dock", current), ("previous", old), ("dock", current)])
                self.assertEqual(events[0][2], events[1][2])
                self.assertEqual(events[1][2], events[2][2])
                self.assertEqual(result["ok"], not failed_check)
                self.assertEqual(result["real_screen_capture"], {"status": "not_run"})
                self.assertEqual(result["scenarios"]["hidden_generated_self_check"]["evidence_level"], "hidden_generated_native_interaction")
                self.assertEqual(result["scenarios"]["dock_first_open"]["evidence_level"], "real_dock_empty_window")
                self.assertEqual(result["scenarios"]["rollback_26"]["evidence_level"], "real_development_freeze_dock")
                self.assertEqual(result["run_scope"], "development_regression")
                self.assertFalse(result["release_qualification"])
                self.assertEqual(result["previous_evidence"]["category"], "explicit_freeze_development")

    def test_public_mode_and_changed_proof_are_checked_through_orchestration(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            current, old, manifest, portable = (root / name for name in ("new.exe", "old.exe", "preview-26.json", "portable-26.json"))
            current.write_bytes(b"synthetic new binary")
            old.write_bytes(b"synthetic old binary")

            def digest(path):
                return OLD_SHA if Path(path) == old else "1" * 64

            for changed in (False, True):
                write_proof(manifest, version=smoke.PREVIOUS, binary_sha256=OLD_SHA)

                def dock(_exe, _env, **options):
                    if changed and not options["keyboard"]:
                        manifest.write_bytes(manifest.read_bytes() + b" ")

                with (patch.object(smoke, "PREVIOUS_PROOF", manifest),
                      patch.object(smoke, "PORTABLE_PREVIOUS_PROOF", portable),
                      patch.object(smoke, "sha256", side_effect=digest),
                      patch.object(smoke, "FOREGROUND", return_value=123),
                      patch.object(smoke, "private_cli", side_effect=[
                          smoke.CliResult(0, smoke.CURRENT, ""), smoke.CliResult(0, smoke.PREVIOUS, ""),
                          smoke.CliResult(0, smoke.SELF_CHECK_PASS, "")]),
                      patch.object(smoke, "check_dock", side_effect=dock),
                      patch.object(smoke, "check_previous", return_value={}),
                      patch.object(smoke, "check_cli_panel", return_value={})):
                    result = smoke.qualify(current, old)
                self.assertEqual(result["ok"], not changed)
                self.assertEqual(result["previous_evidence"]["category"], "public_validation")
                self.assertEqual(result["run_scope"], "candidate_regression")
                self.assertEqual(result["scenarios"]["rollback_26"]["evidence_level"], "real_validation_pinned_previous_dock")
                if changed:
                    self.assertEqual(result["errors"], [{"stage": "qualification", "reason": "previous_evidence_changed_during_run"}])


class PrivateProcessTests(unittest.TestCase):
    def test_real_unicode_child_environment_desktop_and_nonzero_exit(self):
        code = r'''
import ctypes as c, json, os, sys
u=c.WinDLL('user32'); k=c.WinDLL('kernel32')
k.GetCurrentThreadId.restype=c.c_ulong
u.GetThreadDesktop.argtypes=[c.c_ulong]; u.GetThreadDesktop.restype=c.c_void_p
u.GetUserObjectInformationW.argtypes=[c.c_void_p,c.c_int,c.c_void_p,c.c_ulong,c.POINTER(c.c_ulong)]
desktop=u.GetThreadDesktop(k.GetCurrentThreadId()); name=c.create_unicode_buffer(256); needed=c.c_ulong()
assert u.GetUserObjectInformationW(desktop,2,name,c.sizeof(name),c.byref(needed))
assert name.value.startswith('HarborCaptureQA-')
assert os.environ['HARBOR_CAPTURE_TEST_DESKTOP']==name.value
assert os.path.isabs(os.environ['LOCALAPPDATA']) and os.environ['TMP']==os.environ['TEMP']
print('owned child '+os.environ['CAPTURE_TEST_TOKEN']); print('中文',file=sys.stderr)
sys.exit(7)
'''
        original, foreground = dict(os.environ), smoke.FOREGROUND()
        with tempfile.TemporaryDirectory() as folder:
            environment = smoke.profile_environment(Path(folder) / "中文 profile")
            environment["CAPTURE_TEST_TOKEN"] = "A"
            environment[smoke.TEST_DESKTOP_ENV] = "wrong inherited registration"
            result = smoke.private_cli(Path(sys.executable), ("-B", "-X", "utf8", "-c", code), environment)
        self.assertEqual(result, smoke.CliResult(7, "owned child A", "中文"))
        self.assertEqual(dict(os.environ), original)
        self.assertEqual(smoke.FOREGROUND(), foreground)

    def test_parallel_children_have_distinct_explicit_environments(self):
        original = dict(os.environ)
        with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(max_workers=2) as pool:
            def run(token):
                environment = smoke.profile_environment(Path(folder) / token)
                code = "import os;print(os.environ['LOCALAPPDATA'])"
                return smoke.private_cli(Path(sys.executable), ("-B", "-c", code), environment).stdout
            results = list(pool.map(run, ("first", "second")))
            self.assertEqual(results, [str((Path(folder) / name).resolve()) for name in ("first", "second")])
        self.assertEqual(dict(os.environ), original)

    def test_output_limit_and_timeout_clean_the_job(self):
        with tempfile.TemporaryDirectory() as folder:
            environment = smoke.profile_environment(Path(folder))
            with self.assertRaisesRegex(smoke.Failure, "output_limit"):
                smoke.private_cli(Path(sys.executable), ("-B", "-c", "print('x'*20000)"), environment)
            with self.assertRaisesRegex(smoke.Failure, "hidden_cli_timeout"):
                smoke.private_cli(Path(sys.executable), ("-B", "-c", "import time;time.sleep(30)"),
                                  environment, timeout=0.15)

    def test_real_private_native_tab_shift_tab_normal_close_and_cli_escape(self):
        foreground = smoke.FOREGROUND()
        with tempfile.TemporaryDirectory() as folder:
            environment = smoke.profile_environment(Path(folder))
            fixture = native_fixture(Path(folder))
            for route in ("tab_and_normal_close", "fresh_cli_escape"):
                with self.subTest(route=route), smoke.PrivateDesktop() as session:
                    proc = session.spawn(fixture, (), environment)
                    panel = smoke.wait_for(lambda: next(iter(session.windows(smoke.PANEL_CLASS, proc.pid, visible_only=True)), 0),
                                           "fixture_did_not_open", 10)
                    smoke.snapshot_controls(panel)
                    if route == "tab_and_normal_close":
                        focus = smoke.exercise_tab_order(session, panel)
                        self.assertEqual(focus, {"forward": [6500, 6501, 6511, 6514, 6500], "shift_tab": [6500, 6514]})
                        smoke.message(panel, smoke.WM_CLOSE)
                    else:
                        smoke.queued_key(session, panel, None, 27, closes=True)
                    session.finished(proc, "fixture_normal_close")
                    session.empty_job()
                    self.assertFalse(session.windows(smoke.PANEL_CLASS))
            self.assertFalse((Path(folder) / "capture-was-triggered").exists())
        self.assertEqual(smoke.FOREGROUND(), foreground)


def native_fixture(folder):
    """Compile a tiny Win32 fixture with the installed .NET Framework compiler.

    It has no capture implementation. This keeps Python callbacks out of the
    target's window teardown and tests the harness against another native loop.
    The source/executable live only in the test's temporary directory.
    """
    compiler = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    if not compiler.is_file():
        raise unittest.SkipTest("native fixture requires installed .NET Framework csc.exe")
    source, target = folder / "NativeCaptureFixture.cs", folder / "NativeCaptureFixture.exe"
    source.write_text(r'''
using System;
using System.IO;
using System.Runtime.InteropServices;
class NativeCaptureFixture {
    delegate IntPtr Proc(IntPtr h, uint m, UIntPtr w, IntPtr l);
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct WC {
        public uint style; public Proc proc; public int cextra,wextra;
        public IntPtr instance,icon,cursor,brush; public string menu,name;
    }
    [StructLayout(LayoutKind.Sequential)] struct MSG {
        public IntPtr hwnd; public uint message; public UIntPtr wp; public IntPtr lp;
        public uint time; public int x,y; public uint extra;
    }
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern ushort RegisterClassW(ref WC c);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex,string c,string t,uint s,int x,int y,int w,int h,IntPtr p,IntPtr id,IntPtr i,IntPtr data);
    [DllImport("kernel32", CharSet=CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string n);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr DefWindowProcW(IntPtr h,uint m,UIntPtr w,IntPtr l);
    [DllImport("user32")] static extern bool DestroyWindow(IntPtr h);
    [DllImport("user32")] static extern void PostQuitMessage(int c);
    [DllImport("user32")] static extern bool ShowWindow(IntPtr h,int c);
    [DllImport("user32")] static extern IntPtr GetDlgItem(IntPtr h,int id);
    [DllImport("user32")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr h,uint m,UIntPtr w,IntPtr l);
    [DllImport("user32", EntryPoint="SendMessageW", CharSet=CharSet.Unicode)] static extern IntPtr SendText(IntPtr h,uint m,UIntPtr w,string l);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetMessageW(out MSG m,IntPtr h,uint min,uint max);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern bool IsDialogMessageW(IntPtr h,ref MSG m);
    [DllImport("user32")] static extern bool TranslateMessage(ref MSG m);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr DispatchMessageW(ref MSG m);
    static Proc procedure = Window;
    static IntPtr Window(IntPtr h,uint m,UIntPtr w,IntPtr l) {
        if(m==0x111) {
            int id=(int)(w.ToUInt64()&65535);
            if(id==6500) {
                File.WriteAllText(Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA"),"capture-was-triggered"),"failure");
                PostQuitMessage(9);
            } else if(id==6514) { DestroyWindow(h); }
            return IntPtr.Zero;
        }
        if(m==0x10) { DestroyWindow(h); return IntPtr.Zero; }
        if(m==2 && GetDlgCtrlID(h)!=6511) { PostQuitMessage(0); return IntPtr.Zero; }
        return DefWindowProcW(h,m,w,l);
    }
    [STAThread] static int Main() {
        IntPtr module=GetModuleHandleW(null);
        foreach(string name in new string[]{"HarborDesk.CapturePanel.v1","HarborDesk.CapturePanel.Canvas.v1"}) {
            WC wc=new WC(); wc.proc=procedure; wc.instance=module; wc.name=name;
            if(RegisterClassW(ref wc)==0) return 5;
        }
        IntPtr panel=CreateWindowExW(0x10000,"HarborDesk.CapturePanel.v1","owned harness fixture",0x00CF0000,50,50,600,700,IntPtr.Zero,IntPtr.Zero,module,IntPtr.Zero);
        if(panel==IntPtr.Zero) return 6;
        for(int id=6500;id<=6514;id++) {
            bool combo=id==6501||id==6505||id==6506, stat=id==6512||id==6513;
            string cls=combo?"ComboBox":stat?"Static":id==6511?"HarborDesk.CapturePanel.Canvas.v1":"Button";
            string label=id==6500?"捕获当前屏幕":id==6501?"当前窗口所在显示器":id==6510?"另存 PNG…":id==6512?"尚未捕获。选择显示器后点击“捕获当前屏幕”；图像只保留在内存中。":id==6513?"Ctrl+S 另存 · Ctrl+Z/Y 撤销/重做 · Esc 取消手势/关闭":id==6514?"关闭":"test";
            uint style=0x50000000u|(stat?0u:0x10000u)|((id>=6502&&id<=6510)?0x08000000u:0u)|(combo?3u:0u);
            IntPtr child=CreateWindowExW(0,cls,label,style,12,10+(id-6500)*38,550,30,panel,(IntPtr)id,module,IntPtr.Zero);
            if(child==IntPtr.Zero) return 8;
            if(combo) { SendText(child,0x143,UIntPtr.Zero,label); SendMessageW(child,0x14E,UIntPtr.Zero,IntPtr.Zero); }
        }
        ShowWindow(panel,4);
        MSG msg; int result;
        while((result=GetMessageW(out msg,IntPtr.Zero,0,0))>0) {
            if(msg.message==0x100 && msg.wp.ToUInt64()==27) SendMessageW(panel,0x10,UIntPtr.Zero,IntPtr.Zero);
            else if(msg.message==0x100 && msg.wp.ToUInt64()==13 && GetDlgCtrlID(msg.hwnd)==6514) SendMessageW(GetDlgItem(panel,6514),0xF5,UIntPtr.Zero,IntPtr.Zero);
            else if(!IsDialogMessageW(panel,ref msg)) { TranslateMessage(ref msg); DispatchMessageW(ref msg); }
        }
        return result==0?(int)msg.wp.ToUInt64():10;
    }
}
''', encoding="utf-8")
    build = subprocess.run([str(compiler), "/nologo", "/codepage:65001", "/target:winexe", "/out:" + str(target), str(source)],
                           capture_output=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    if build.returncode or not target.is_file():
        raise AssertionError("native_fixture_compile_failed")
    return target


if __name__ == "__main__":
    unittest.main(verbosity=2)
