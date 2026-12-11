"""Offline harness tests; real CLI probes below create no visible windows.

Run: python -B -X utf8 tools/test_performance_panel_smoke.py
Product UI qualification is a separate invocation of performance_panel_smoke.py.
"""

from __future__ import annotations

import contextlib
import ctypes as c
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import performance_panel_smoke as smoke


class Clock:
    def __init__(self):
        self.now = 0.0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class RefreshingControls:
    """A fake timer; its legal reading can be identical on every refresh."""

    def __init__(self, clock, *, enabled=True, immediate=False):
        self.clock, self.enabled, self.immediate = clock, enabled, immediate
        self.next_tick, self.marks = 1.0, 0

    def marker(self):
        self.marks += 1
        self.next_tick = self.clock.now if self.immediate else int(self.clock.now) + 1.0

    def active(self):
        return self.enabled and self.clock.now >= self.next_tick


def completed_proof():
    return {
        "checks": dict.fromkeys(smoke.REQUIRED_CHECKS, True), "errors": [],
        "binaries_unchanged": True, "foreground_unchanged_at_checkpoints": True,
    }


class ContractTests(unittest.TestCase):
    def test_cpu_requires_real_percentage(self):
        for value in ("0%", "1%", "99%", "100%"):
            with self.subTest(value=value):
                self.assertTrue(smoke.valid_cpu_text(value))
        for value in ("采样中", "不可用", "101%", "-1%", "01%", "1.0%", "１%", "1%\n", " 1%"):
            with self.subTest(value=value):
                self.assertFalse(smoke.valid_cpu_text(value))

    def test_memory_bounds_and_product_format(self):
        for value in ("0.0 / 16.0 GB", "7.2 / 15.9 GB", "16.0 / 16.0 GB"):
            self.assertTrue(smoke.valid_memory_text(value))
        for value in ("不可用", "16.1 / 16.0 GB", "0.0 / 0.0 GB", "-1.0 / 16.0 GB", "1 / 16 GB",
                      "1.0 / 16.0 GB\n", "NaN / 16.0 GB", "1.0 / inf GB", "１.0 / 16.0 GB"):
            with self.subTest(value=value):
                self.assertFalse(smoke.valid_memory_text(value))

    def test_adjacent_versions(self):
        smoke.validate_versions("HarborDesk Dock 0.6.0-preview.25", "HarborDesk Dock 0.6.0-preview.24")
        for current, old in (("0.6.0-preview.25", "HarborDesk Dock 0.6.0-preview.24"),
                             ("HarborDesk Dock 0.6.0-preview.25", "HarborDesk Dock 0.6.1-preview.24"),
                             ("HarborDesk Dock 0.6.0-preview.25", "HarborDesk Dock 0.6.0-preview.23"),
                             ("HarborDesk Dock 0.6.0-preview.24", "HarborDesk Dock 0.6.0-preview.25")):
            with self.subTest(current=current, old=old), self.assertRaises(smoke.Failure):
                smoke.validate_versions(current, old)

    def test_real_menu_contract(self):
        smoke.verify_menu([(160, "其他"), (164, "系统性能")])
        smoke.verify_menu([(160, "其他")], previous=True)
        for entries in ([], [(164, "其他")], [(164, "系统性能"), (164, "系统性能")]):
            with self.subTest(entries=entries), self.assertRaises(smoke.Failure):
                smoke.verify_menu(entries)
        with self.assertRaises(smoke.Failure):
            smoke.verify_menu([(164, "系统性能")], previous=True)

    def test_pause_observes_entire_two_periods(self):
        clock = Clock()
        observations = []

        def stable():
            observations.append(clock.now)
            return True

        elapsed = smoke.hold_for(stable, clock=clock.monotonic, sleep=clock.sleep)
        self.assertGreaterEqual(elapsed, 2250)
        self.assertGreater(len(observations), 80)
        self.assertGreaterEqual(observations[-1], 2.25)

    def test_pause_detects_transient_refresh(self):
        clock = Clock()
        with self.assertRaisesRegex(smoke.Failure, "paused_controls_refreshed"):
            smoke.hold_for(lambda: not (1.1 <= clock.now <= 1.2), clock=clock.monotonic, sleep=clock.sleep)
        self.assertLess(clock.now, 1.3)

    def test_short_pause_cannot_pass(self):
        with self.assertRaisesRegex(smoke.Failure, "too_short"):
            smoke.hold_for(lambda: True, seconds=2.0)

    def test_equal_readings_still_prove_three_timer_refreshes(self):
        clock = Clock()
        controls = RefreshingControls(clock)
        result = smoke.observe_periodic(controls, clock=clock.monotonic, sleeper=clock.sleep)
        self.assertEqual(controls.marks, 3)
        self.assertEqual(result["refreshes"], 3)
        self.assertGreaterEqual(result["elapsed_ms"], 2900)

    def test_stopped_timer_fails(self):
        clock = Clock()
        with self.assertRaisesRegex(smoke.Failure, "natural_periodic_refresh_missing"):
            smoke.observe_periodic(RefreshingControls(clock, enabled=False), clock=clock.monotonic, sleeper=clock.sleep)

    def test_immediate_non_periodic_replacement_fails(self):
        clock = Clock()
        with self.assertRaisesRegex(smoke.Failure, "not_spaced_over_time"):
            smoke.observe_periodic(RefreshingControls(clock, immediate=True), clock=clock.monotonic, sleeper=clock.sleep)

    def test_hidden_native_self_check_is_required(self):
        proof = completed_proof()
        smoke.record_self_check(smoke.CliResult(1, "", "hidden self-check failed to stop the timer on close"), proof)
        self.assertFalse(smoke.is_complete(proof))
        self.assertEqual(proof["errors"][0]["reason"], "native_close_timer_assertion")
        self.assertEqual(proof["native_self_check_exit_code"], 1)

    def test_self_check_requires_exact_success_and_zero_exit(self):
        proof = completed_proof()
        smoke.record_self_check(smoke.CliResult(0, smoke.SELF_CHECK_PASS, ""), proof)
        self.assertTrue(smoke.is_complete(proof))
        for result in (smoke.CliResult(1, smoke.SELF_CHECK_PASS, ""), smoke.CliResult(0, "", ""),
                       smoke.CliResult(0, smoke.SELF_CHECK_PASS, "failure")):
            with self.subTest(result=result):
                proof = completed_proof()
                smoke.record_self_check(result, proof)
                self.assertFalse(smoke.is_complete(proof))

    def test_each_required_check_and_safety_condition_gates_success(self):
        self.assertTrue(smoke.is_complete(completed_proof()))
        for key in smoke.REQUIRED_CHECKS:
            proof = completed_proof()
            del proof["checks"][key]
            with self.subTest(key=key):
                self.assertFalse(smoke.is_complete(proof))
        for key in ("binaries_unchanged", "foreground_unchanged_at_checkpoints"):
            proof = completed_proof()
            proof[key] = False
            self.assertFalse(smoke.is_complete(proof))

    def test_errors_do_not_leak_paths(self):
        proof = {"errors": []}

        def fail():
            raise OSError("C:\\private\\user\\unavailable.exe")

        self.assertFalse(smoke.attempt(proof, "candidate_ui", fail))
        self.assertEqual(proof["errors"], [{"stage": "candidate_ui", "reason": "OSError"}])

    def test_environment_directories_are_absolute_and_restored(self):
        original = dict(os.environ)
        with tempfile.TemporaryDirectory() as tmp:
            environment = smoke.profile_environment(Path(tmp) / "隔离 profile")
            self.assertEqual(set(environment), {"APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "TEMP", "TMP"})
            self.assertTrue(all(Path(p).is_absolute() and Path(p).is_dir() for p in environment.values()))
            with patch.dict(os.environ, environment):
                self.assertEqual(os.environ["LOCALAPPDATA"], environment["LOCALAPPDATA"])
        self.assertEqual(dict(os.environ), original)

    def test_both_cli_spellings_use_real_argparse(self):
        named = smoke.parse_args(["new.exe", "--previous", "old.exe", "--report", "proof.json"])
        positional = smoke.parse_args(["new.exe", "old.exe", "proof.json"])
        self.assertEqual((named.exe, named.previous, named.report),
                         (positional.exe, positional.previous, positional.report))
        for argv in (["new.exe"], ["new.exe", "old.exe", "--previous", "other.exe"],
                     ["new.exe", "old.exe", "proof.json", "--report", "another.json"]):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                smoke.parse_args(argv)
            self.assertEqual(error.exception.code, 2)

    def test_failure_report_and_nonzero_main(self):
        failure = {"ok": False, "errors": [{"stage": "native_self_check", "reason": "native_close_timer_assertion"}]}
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "new.json"
            output = io.StringIO()
            with patch.object(smoke, "qualify", return_value=failure), contextlib.redirect_stdout(output):
                self.assertEqual(smoke.main(["new.exe", "old.exe", str(report)]), 1)
            self.assertEqual(json.loads(output.getvalue()), failure)
            self.assertEqual(json.loads(report.read_text(encoding="utf-8")), failure)

    def test_report_never_overwritten_and_no_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "existing.json"
            report.write_bytes(b"preserve evidence")
            with patch.object(smoke, "qualify") as qualify, contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(["new.exe", "old.exe", str(report)]), 1)
            qualify.assert_not_called()
            self.assertEqual(report.read_bytes(), b"preserve evidence")


class PrivateCliTests(unittest.TestCase):
    def test_real_subprocess_private_desktop_profile_unicode_and_exit(self):
        # Inspect only this test child's desktop name, not any user's window.
        code = r'''
import ctypes as c, json, os
u = c.WinDLL('user32'); k = c.WinDLL('kernel32')
k.GetCurrentThreadId.restype = c.c_ulong
u.GetThreadDesktop.argtypes = [c.c_ulong]; u.GetThreadDesktop.restype = c.c_void_p
u.GetUserObjectInformationW.argtypes = [c.c_void_p,c.c_int,c.c_void_p,c.c_ulong,c.POINTER(c.c_ulong)]
desktop = u.GetThreadDesktop(k.GetCurrentThreadId())
text = c.create_unicode_buffer(256); needed = c.c_ulong()
assert u.GetUserObjectInformationW(desktop, 2, text, c.sizeof(text), c.byref(needed))
assert text.value.startswith('HarborPerformanceCLI-')
assert os.path.isabs(os.environ['LOCALAPPDATA'])
assert os.environ['TEMP'] == os.environ['TMP']
print('isolated subprocess ok'); print('中文', file=__import__('sys').stderr)
raise SystemExit(7)
'''
        original = dict(os.environ)
        foreground = smoke.GET_FOREGROUND_WINDOW()
        with tempfile.TemporaryDirectory() as tmp:
            result = smoke.private_cli(Path(sys.executable), ("-B", "-X", "utf8", "-c", code),
                                       smoke.profile_environment(Path(tmp) / "测试 profile"))
        self.assertEqual(result, smoke.CliResult(7, "isolated subprocess ok", "中文"))
        self.assertEqual(dict(os.environ), original)
        self.assertEqual(smoke.GET_FOREGROUND_WINDOW(), foreground)

    def test_real_cli_output_is_bounded(self):
        with tempfile.TemporaryDirectory() as tmp, self.assertRaisesRegex(smoke.Failure, "output_limit"):
            smoke.private_cli(Path(sys.executable), ("-B", "-c", "print('x' * 20000)"),
                              smoke.profile_environment(Path(tmp)))

    def test_real_cli_timeout_terminates_owned_child(self):
        with tempfile.TemporaryDirectory() as tmp, self.assertRaisesRegex(smoke.Failure, "cli_timeout"):
            smoke.private_cli(Path(sys.executable), ("-B", "-c", "import time; time.sleep(30)"),
                              smoke.profile_environment(Path(tmp)), timeout=0.15)

    def test_real_help_and_invalid_cli_do_not_launch_product(self):
        script = Path(smoke.__file__).resolve()
        for args, expected in ((("--help",), 0), (("nonexistent.exe",), 2)):
            result = subprocess.run([sys.executable, "-B", "-X", "utf8", str(script), *args],
                                    capture_output=True, timeout=15, creationflags=subprocess.CREATE_NO_WINDOW)
            self.assertEqual(result.returncode, expected)


if __name__ == "__main__":
    unittest.main(verbosity=2)
