"""Observer policy tests use inert files and never launch an EXE or Windows UI."""
import contextlib
import copy
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import observe
from music_cumulative_contract import digest, save_new


def hidden(sha):
    return {"result": "PASS", "exe_sha256": sha, "normal_exit": True, "exit_code": 0,
            "timed_out": False, "timeout_seconds": 25, "elapsed_seconds": 9.25,
            "arguments": ["--music-check"], "native_playback_marker_reached": True,
            "forced_owned_cleanup": False, "private_desktop_closed": True,
            "physical_foreground_unchanged": True, "physical_input_desktop_unchanged": True,
            "owned_physical_foreground_seen": False, "stack_samples": []}


def visible(sha):
    actions = ["正在播放", "已暂停", "继续播放", "正在播放", "正在播放", "natural_end_advances_queue"]
    return {"result": "PASS", "exe_sha256": sha, "normal_visible_exit_codes": [0],
            "silent_generated_wav_only": True, "elapsed_seconds": 3.0,
            "interactive_default_ime_window_present": True, "interactive_default_ime_window_still_present": True,
            "wav_exclusive_read_after_close": True, "forced_owned_cleanup": False,
            "private_desktop_closed": True, "physical_foreground_unchanged": True,
            "checks": [{"action": a, "result": "PASS"} for a in actions]}


class PairedObservationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="music-cumulative-observer-test-")
        self.root = Path(self.temp.name).resolve()
        self.assertTrue(self.root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
        self.assertTrue(self.root.name.startswith("music-cumulative-observer-test-"))
        self.addCleanup(self.temp.cleanup)
        self.exe = self.root / "never-launched.exe"
        self.exe.write_bytes(b"inert policy fixture, never executed")
        self.sha = digest(self.exe.read_bytes())
        self.output = self.root / "new-observation"
        self.calls = []
        self.real_pin_exe = observe._pin_exe
        # Production _run_child always invokes the native helper; this test
        # substitutes receipts only, and deletes them with the temporary root.
        self.mutation = None
        self.code = 0
        for attr, side_effect in (("_pin_exe", lambda exe: contextlib.nullcontext()),
                                  ("_run_child", self.fake_child)):
            change = patch.object(observe, attr, side_effect=side_effect)
            change.start()
            self.addCleanup(change.stop)

    def fake_child(self, kind, exe, expected, output):
        self.calls.append((kind, exe, expected, output.name))
        output.mkdir()
        raw = hidden(expected) if kind == "hidden" else visible(expected)
        observation = {"schema": 1, "kind": kind, "result": "PASS", "exe_sha256": expected,
                       "physical_input_desktop_unchanged": True, "physical_foreground_unchanged": True,
                       "owned_physical_foreground_seen": False,
                       "private_session_count": 1 if kind == "hidden" else 2}
        if self.mutation:
            self.mutation(raw, observation)
        save_new(output / "result.json", raw)
        observation["raw_receipt"] = {"path": "result.json", "sha256": digest((output / "result.json").read_bytes())}
        save_new(output / "observation.json", observation)
        return self.code

    def test_fixed_rounds_are_same_exe_with_original_25_second_gate(self):
        result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "PASS")
        self.assertEqual(result["planned_rounds"], ["hidden-r1", "hidden-r2", "visible-r1"])
        self.assertEqual([r[3] for r in self.calls], list(observe.ROUNDS))
        self.assertTrue(all(r[1:3] == (self.exe, self.sha) for r in self.calls))
        self.assertTrue(result["executable_read_handle_closed"])
        self.assertEqual(result["exe_sha256_after"], self.sha)
        self.assertEqual(result["hidden_timeout_seconds"], 25)
        self.assertNotIn(str(self.root), json.dumps(result))

    def test_wrong_missing_uppercase_and_unknown_hash_never_launch(self):
        for expected in (None, "", "A" * 64, "0" * 64):
            with self.subTest(expected=expected), self.assertRaises(ValueError):
                observe.observe_pair(self.exe, expected, self.output)
            self.assertFalse(self.output.exists())
        self.assertEqual(self.calls, [])

    def test_existing_output_refuses_overwrite(self):
        self.output.mkdir()
        marker = self.output / "pair.json"
        marker.write_bytes(b'{"result":"FAIL"}\n')
        with self.assertRaisesRegex(ValueError, "already exists"):
            observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(marker.read_bytes(), b'{"result":"FAIL"}\n')
        self.assertEqual(self.calls, [])

    def test_timeout_failure_is_kept_and_no_round_is_retried(self):
        def change(raw, _observation):
            raw.update(result="FAIL", normal_exit=False, timed_out=True, forced_owned_cleanup=True)
        self.mutation = change
        result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(len(self.calls), 1)
        self.assertTrue((self.output / "hidden-r1/result.json").is_file())
        self.assertFalse((self.output / "hidden-r2").exists())

    def test_every_required_hidden_field_is_required(self):
        good = hidden(self.sha)
        self.assertTrue(observe.qualifies(good, "hidden", self.sha))
        for name in good:
            changed = copy.deepcopy(good)
            del changed[name]
            with self.subTest(name=name):
                self.assertFalse(observe.qualifies(changed, "hidden", self.sha))
        mutations = {"timeout_seconds": 26, "elapsed_seconds": 25.001,
                     "arguments": ["--different"], "forced_owned_cleanup": True,
                     "physical_input_desktop_unchanged": False, "physical_foreground_unchanged": False,
                     "private_desktop_closed": False, "owned_physical_foreground_seen": True,
                     "native_playback_marker_reached": False, "failure": "failed"}
        for key, value in mutations.items():
            with self.subTest(key=key):
                self.assertFalse(observe.qualifies(dict(good, **{key: value}), "hidden", self.sha))

    def test_visible_requires_actual_sequence_file_release_ime_and_exit(self):
        good = visible(self.sha)
        self.assertTrue(observe.qualifies(good, "visible", self.sha))
        for field in ("silent_generated_wav_only", "interactive_default_ime_window_present",
                      "interactive_default_ime_window_still_present", "wav_exclusive_read_after_close",
                      "private_desktop_closed", "physical_foreground_unchanged"):
            with self.subTest(field=field):
                self.assertFalse(observe.qualifies(dict(good, **{field: False}), "visible", self.sha))
        for code in ([], [1], [0, 0]):
            self.assertFalse(observe.qualifies(dict(good, normal_visible_exit_codes=code), "visible", self.sha))
        self.assertFalse(observe.qualifies(dict(good, checks=good["checks"][:-1]), "visible", self.sha))
        self.assertFalse(observe.qualifies(good, "unknown", self.sha))

    def test_worker_must_exit_zero_and_raw_receipt_must_qualify(self):
        self.code = 1
        result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(len(self.calls), 1)
        self.assertEqual(result["rounds"][0]["worker_exit_code"], 1)

    def test_desktop_change_cannot_be_hidden_by_raw_pass(self):
        self.mutation = lambda raw, observation: observation.update(physical_input_desktop_unchanged=False)
        result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(len(self.calls), 1)

    def test_receipt_hash_tamper_is_not_accepted(self):
        self.fake_child("hidden", self.exe, self.sha, self.output)
        (self.output / "result.json").write_bytes(b'{"result":"PASS"}\n')
        with self.assertRaisesRegex(ValueError, "receipt hash"):
            observe._read_round(self.root, self.output.name, self.sha, 0)

    def test_watchdog_creates_failure_without_leaking_local_path(self):
        with patch.object(observe, "_run_child", side_effect=subprocess.TimeoutExpired([str(self.exe)], 50)):
            result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(result["failure_category"], "observer_watchdog_timeout")
        self.assertNotIn(str(self.root), (self.output / "pair.json").read_text("utf-8"))

    def test_change_of_final_exe_between_rounds_is_not_a_pair(self):
        def change(_raw, _observation):
            self.exe.write_bytes(b"different executable")
        self.mutation = change
        result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(len(self.calls), 1)

    def test_handle_release_failure_cannot_leave_pass_receipt(self):
        @contextlib.contextmanager
        def broken_close(_exe):
            yield
            raise ValueError("injected pin close failure")
        with patch.object(observe, "_pin_exe", side_effect=broken_close):
            result = observe.observe_pair(self.exe, self.sha, self.output)
        self.assertEqual(result["result"], "FAIL")
        self.assertEqual(json.loads((self.output / "pair.json").read_text("utf-8"))["result"], "FAIL")

    @unittest.skipUnless(observe.os.name == "nt", "Windows sharing-mode check")
    def test_real_read_pin_prevents_mutation_without_launching_anything(self):
        before = self.exe.read_bytes()
        with self.real_pin_exe(self.exe):
            self.assertEqual(self.exe.read_bytes(), before)
            with self.assertRaises(PermissionError):
                self.exe.write_bytes(b"overwrite must fail")
            with self.assertRaises(PermissionError):
                self.exe.rename(self.root / "moved.exe")
        self.assertEqual(self.exe.read_bytes(), before)
        self.exe.write_bytes(b"write allowed only after read handle released")


if __name__ == "__main__":
    unittest.main()
