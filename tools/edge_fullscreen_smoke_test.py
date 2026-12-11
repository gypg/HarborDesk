"""全屏验收的清理门槛、失败证据与不切屏的真实夹具生命周期回归。

python -B -X utf8 -m unittest discover -s tools -p edge_fullscreen_smoke_test.py -v
"""

from __future__ import annotations

import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
import uuid


if os.name == "nt":
    _spec = importlib.util.spec_from_file_location(
        "edge_fullscreen_smoke_under_test", Path(__file__).with_name("edge_fullscreen_smoke.py")
    )
    smoke = importlib.util.module_from_spec(_spec)
    _spec.loader.exec_module(smoke)


def passed_worker():
    return {
        "result": "PASS",
        "stages": [
            {"stage": name}
            for name in (
                "ready", "fullscreen_hidden", "ordinary_restored", "ordinary_maximized_visible",
                "edge_mode_left", "fullscreen_after_unhook", "ordinary_after_unhook",
            )
        ],
        "progress": [{"phase": "fixture_unregister_complete"}],
        "dock_shutdown": {
            "normal_exit": True, "forced": False, "exit_code": 0,
            "wm_close_posted": True, "fixture_foreground_preserved": True,
        },
    }


@unittest.skipUnless(os.name == "nt", "Win32 原生验收")
class ShutdownGateTests(unittest.TestCase):
    def test_requires_worker_exit_zero_and_completed_teardown(self):
        smoke.require_worker_pass(passed_worker(), 0)
        for code in (None, False, True, 1, 77, "0"):
            with self.subTest(code=code), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(passed_worker(), code)
        for result in ("RUNNING", "FAIL", "SKIP", None):
            sample = passed_worker()
            sample["result"] = result
            with self.subTest(result=result), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(sample, 0)

    def test_seven_stages_do_not_excuse_live_fixtures_or_missing_assertions(self):
        for phase in (None, "assertions_complete", "fixture_destroy_begin", "fixture_unregister_begin"):
            sample = passed_worker()
            sample["progress"] = [] if phase is None else [{"phase": phase}]
            with self.subTest(phase=phase), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(sample, 0)
        for index in range(7):
            sample = passed_worker()
            sample["stages"].pop(index)
            with self.subTest(missing=index), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(sample, 0)
        sample = passed_worker()
        sample["stages"].reverse()
        with self.assertRaises(RuntimeError):
            smoke.require_worker_pass(sample, 0)

    def test_dock_must_receive_close_and_exit_naturally_with_focus_preserved(self):
        changes = (
            {"normal_exit": False}, {"normal_exit": 1}, {"forced": True}, {"forced": 0},
            {"exit_code": 1}, {"exit_code": False}, {"exit_code": None},
            {"wm_close_posted": False}, {"wm_close_posted": 1},
            {"fixture_foreground_preserved": False},
        )
        for change in changes:
            sample = passed_worker()
            sample["dock_shutdown"].update(change)
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(sample, 0)
        for field in passed_worker()["dock_shutdown"]:
            sample = passed_worker()
            del sample["dock_shutdown"][field]
            with self.subTest(missing=field), self.assertRaises(RuntimeError):
                smoke.require_worker_pass(sample, 0)

    def test_forced_cleanup_cannot_pass_even_if_termination_returns_zero(self):
        child = Mock(pid=123)
        child.poll.return_value = None
        child.wait.side_effect = [TimeoutError("blocked WM_CLOSE"), 0]
        with patch.object(smoke, "is_window", return_value=True), patch.object(
            smoke, "post_message", return_value=True
        ) as post:
            result = smoke.stop_process(child, 456)
        post.assert_called_once_with(456, smoke.WM_CLOSE, 0, 0)
        self.assertEqual(child.wait.call_args_list[0].kwargs, {"timeout": 5})
        child.terminate.assert_called_once_with()
        child.close.assert_called_once_with()
        self.assertTrue(result["wm_close_posted"] and result["forced"])
        self.assertEqual(result["exit_code"], 0)
        self.assertFalse(result["normal_exit"])
        sample = passed_worker()
        sample["dock_shutdown"].update(result)
        with self.assertRaises(RuntimeError):
            smoke.require_worker_pass(sample, 0)

    def test_normal_close_and_nonzero_exit_are_distinguished(self):
        for code in (0, 3):
            child = Mock(pid=123)
            child.poll.return_value = None
            child.wait.return_value = code
            with self.subTest(code=code), patch.object(
                smoke, "is_window", return_value=True
            ), patch.object(smoke, "post_message", return_value=True):
                result = smoke.stop_process(child, 456)
            self.assertEqual(result["normal_exit"], code == 0)
            self.assertFalse(result["forced"])
            child.terminate.assert_not_called()
            child.close.assert_called_once_with()

    def test_missing_close_delivery_is_an_error_even_after_cleanup(self):
        child = Mock(pid=123)
        child.poll.return_value = None
        child.wait.return_value = 1
        with patch.object(smoke, "is_window", return_value=True), patch.object(
            smoke, "post_message", return_value=False
        ), self.assertRaises(RuntimeError):
            smoke.stop_process(child, 456)
        child.terminate.assert_called_once_with()
        child.close.assert_called_once_with()


@unittest.skipUnless(os.name == "nt", "Win32 原生验收")
class EvidenceTests(unittest.TestCase):
    def test_failed_raw_report_cannot_be_overwritten(self):
        with tempfile.TemporaryDirectory(prefix="HarborFullscreenReport-") as directory:
            path = Path(directory) / "首份失败.json"
            smoke.write_final_report(path, {"result": "FAIL", "reason": "夹具注销超时"})
            before = (path.read_bytes(), path.stat().st_mtime_ns, path.stat().st_ino)
            with self.assertRaises(FileExistsError):
                smoke.write_final_report(path, {"result": "PASS"})
            self.assertEqual(before, (path.read_bytes(), path.stat().st_mtime_ns, path.stat().st_ino))

    def test_cli_rejects_an_existing_record_before_any_gui_work(self):
        with tempfile.TemporaryDirectory(prefix="HarborFullscreenCli-") as directory:
            path = Path(directory) / "fullscreen.json"
            path.write_bytes(b'{"result":"FAIL"}\n')
            before = path.read_bytes()
            with patch.object(
                smoke.sys, "argv", [str(smoke.__file__), "--exe", sys.executable, "--report", str(path)]
            ), patch.object(smoke, "run_driver") as driver, patch.object(smoke.sys, "stderr", io.StringIO()):
                self.assertEqual(smoke.main(), 2)
            driver.assert_not_called()
            self.assertEqual(path.read_bytes(), before)

    def test_partial_journal_survives_a_worker_stop_or_failed_replace(self):
        with tempfile.TemporaryDirectory(prefix="HarborFullscreenJournal-") as directory:
            path = Path(directory) / "worker.json"
            stages = passed_worker()["stages"]
            progress = [{"phase": "fixture_destroy_begin", "fixture": "ordinary"}]
            smoke.write_worker_report(path, "RUNNING", stages, progress=progress)
            partial = smoke.read_worker_report(path)
            self.assertEqual(partial["result"], "RUNNING")
            self.assertEqual(partial["stages"], stages)
            self.assertEqual(partial["progress"], progress)
            with self.assertRaises(RuntimeError):
                smoke.require_worker_pass(partial, 0)
            before = path.read_bytes()
            with patch.object(smoke.os, "replace", side_effect=OSError("injected replace failure")):
                with self.assertRaises(OSError):
                    smoke.write_worker_report(path, "PASS", stages)
            self.assertEqual(path.read_bytes(), before)
            self.assertEqual(smoke.read_worker_report(path), partial)

    def test_malformed_worker_evidence_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="HarborFullscreenBadReport-") as directory:
            path = Path(directory) / "worker.json"
            with self.assertRaises(RuntimeError):
                smoke.read_worker_report(path)
            for value in ("{", "[]", "null", '"PASS"'):
                path.write_text(value, encoding="utf-8")
                with self.subTest(value=value), self.assertRaises(RuntimeError):
                    smoke.read_worker_report(path)

    def test_worker_deadline_is_a_failure_without_discarding_last_journal(self):
        child = Mock()
        child.poll.return_value = None
        with patch.object(smoke.time, "monotonic", side_effect=[0, 0, 0, 80]), patch.object(
            smoke.time, "sleep"
        ), self.assertRaises(TimeoutError):
            smoke.wait_for_child(child, 80)
        child.terminate.assert_not_called()
        child.close.assert_not_called()


@unittest.skipUnless(os.name == "nt", "Win32 原生验收")
class InputIsolationTests(unittest.TestCase):
    def test_only_the_fresh_fixture_thread_is_disabled(self):
        with patch.object(smoke, "get_current_thread_id", return_value=1234), patch.object(
            smoke, "disable_ime", return_value=True
        ) as disable:
            self.assertEqual(smoke.prepare_fixture_thread(), 1234)
        disable.assert_called_once_with(1234)
        with patch.object(smoke, "get_current_thread_id", return_value=1234), patch.object(
            smoke, "disable_ime", return_value=False
        ), self.assertRaises(RuntimeError):
            smoke.prepare_fixture_thread()

    def test_context_and_default_ime_window_are_both_rejected(self):
        with patch.object(smoke, "associate_context", return_value=True), patch.object(
            smoke, "get_input_context", return_value=999
        ), patch.object(smoke, "release_input_context") as release, self.assertRaises(RuntimeError):
            smoke.isolate_fixture_input(456)
        release.assert_called_once_with(456, 999)
        with patch.object(smoke, "associate_context", return_value=True), patch.object(
            smoke, "get_input_context", return_value=None
        ), patch.object(smoke, "get_default_ime_window", return_value=999), self.assertRaises(RuntimeError):
            smoke.isolate_fixture_input(456)

    def test_real_fixture_focus_destroy_unregister_and_process_exit_without_switching(self):
        desktop = smoke.create_desktop(
            "HarborFullscreenUnit-" + uuid.uuid4().hex, None, None, 0, smoke.DESKTOP_ACCESS, None
        )
        self.assertTrue(desktop, smoke.error_text("CreateDesktopW"))
        child = None
        try:
            with tempfile.TemporaryDirectory(prefix="HarborFullscreenNative-") as directory:
                path = Path(directory) / "lifecycle.json"
                child = smoke.launch_child(
                    Path(sys.executable),
                    ["-B", "-X", "utf8", str(Path(__file__).resolve()), "--fixture-lifecycle", str(path)],
                    smoke.user_object_name(desktop), dict(os.environ),
                )
                try:
                    code = smoke.wait_for_child(child, 5)
                except TimeoutError:
                    partial = smoke.read_worker_report(path) if path.exists() else {}
                    self.fail(f"native fixture did not exit naturally: {partial}")
                self.assertEqual(code, 0, path.read_text(encoding="utf-8") if path.exists() else "missing report")
                result = smoke.read_worker_report(path)
                self.assertEqual(result["result"], "PASS")
                self.assertEqual(result["phases"][-1], "fixture_unregister_complete")
                self.assertEqual(result["focused_fixtures"], ["fullscreen", "ordinary"])
                self.assertTrue(result["input_desktop_unchanged"])
                self.assertFalse(result["switch_desktop_called"])
        finally:
            if child:
                if child.poll() is None:
                    child.terminate()
                    child.wait(5)
                child.close()
            self.assertTrue(smoke.close_desktop(desktop))


def native_fixture_lifecycle(report_path):
    """在独立进程/非输入桌面创建、聚焦及正常销毁真实 HWND。"""
    result = {"result": "RUNNING", "phases": [], "focused_fixtures": [], "switch_desktop_called": False}
    fixture = None
    captured = 0

    def checkpoint(phase, **_extra):
        result["phases"].append(phase)
        report_path.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")

    try:
        # A native unit test must never take over the physical input desktop.
        smoke.switch_desktop = Mock(side_effect=AssertionError("SwitchDesktop is forbidden in this test"))
        captured = smoke.open_input_desktop(0, False, smoke.DESKTOP_READOBJECTS)
        if not captured:
            raise RuntimeError(smoke.error_text("OpenInputDesktop"))
        original_name = smoke.user_object_name(captured)
        smoke.prepare_fixture_thread()
        fixture = smoke.make_fixture_windows(0, checkpoint)
        set_focus = smoke.bind(smoke.U, "SetFocus", smoke.w.HWND, smoke.w.HWND)
        get_focus = smoke.bind(smoke.U, "GetFocus", smoke.w.HWND)
        for label in ("fullscreen", "ordinary"):
            hwnd = fixture[label]
            smoke.show_window(hwnd, smoke.SW_SHOWNORMAL)
            set_focus(hwnd)
            smoke.pump_messages()
            if get_focus() != hwnd:
                raise AssertionError(f"{label} did not receive thread keyboard focus")
            smoke.isolate_fixture_input(hwnd)
            result["focused_fixtures"].append(label)
        for label in ("fullscreen", "ordinary"):
            hwnd = fixture[label]
            checkpoint("fixture_destroy_begin")
            if not smoke.destroy_window(hwnd) or smoke.is_window(hwnd):
                raise RuntimeError(smoke.error_text(f"DestroyWindow({label})"))
            checkpoint("fixture_destroy_complete")
        if not smoke.unregister_class(fixture["class_id"], fixture["module"]):
            raise RuntimeError(smoke.error_text("UnregisterClassW"))
        checkpoint("fixture_unregister_complete")
        active = smoke.open_input_desktop(0, False, smoke.DESKTOP_READOBJECTS)
        if not active:
            raise RuntimeError(smoke.error_text("OpenInputDesktop(after)"))
        try:
            result["input_desktop_unchanged"] = smoke.user_object_name(active) == original_name
        finally:
            smoke.close_desktop(active)
        result["switch_desktop_called"] = smoke.switch_desktop.called
        result["result"] = "PASS"
        return 0
    except Exception as exc:
        result["result"] = "FAIL"
        result["error"] = f"{type(exc).__name__}: {exc}"
        return 1
    finally:
        if captured:
            smoke.close_desktop(captured)
        report_path.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fixture-lifecycle":
        raise SystemExit(native_fixture_lifecycle(Path(sys.argv[2])))
    unittest.main()
