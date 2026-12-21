"""Contract tests only: temporary files and fake query APIs; no desktop or tray."""

import ctypes
from dataclasses import replace
import io
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import observe_tray_menu as m


TRAY = ((200, 2000, 30, "ToolbarWindow32"), (201, 2000, 30, "TrayNotifyWnd"))
OWNER = (301, 3000, 20, "HiddenOwner")
POPUP = m.Menu("popup", "selected", OWNER)


def good_samples(menu=POPUP):
    return [m.Sample(0., center=True), m.Sample(.1, tray=TRAY, focus=TRAY),
            m.Sample(.2, menu=menu), m.Sample(.3, menu=menu),
            m.Sample(.4), m.Sample(.5, tray=TRAY, focus=TRAY),
            m.Sample(.7, tray=TRAY, focus=TRAY)]


def sequence(samples):
    model = m.Sequence()
    for sample in samples:
        model.feed(sample)
    return model.report()


class Fixture(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="tray-contract-private-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.candidate, self.third, self.shell = [self.root / name for name in
                                                ("candidate.exe", "third.exe", "explorer.exe")]
        for index, path in enumerate((self.candidate, self.third, self.shell)):
            path.write_bytes(f"not executable: fixture {index}".encode())
        self.report = self.root / "report.json"

    def plan(self, **updates):
        args = dict(exe=self.candidate, expected_sha=m.digest(self.candidate),
                    third_exe=self.third, third_sha=m.digest(self.third),
                    center_pid=10, third_pid=20, report=self.report, duration=2)
        args.update(updates)
        return m.prepare(**args)

    def cli(self, extra=()):
        return ["--exe", str(self.candidate), "--sha256", m.digest(self.candidate),
                "--third-party-exe", str(self.third), "--third-party-sha256", m.digest(self.third),
                "--control-center-pid", "10", "--third-party-pid", "20", "--report", str(self.report), *extra]


class Preflight(Fixture):
    def test_static_validation_preserves_bytes_and_mtime(self):
        before = {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in (self.candidate, self.third)}
        with patch.object(m, "Native", side_effect=AssertionError("observer created")):
            plan = self.plan()
        self.assertFalse(self.report.exists())
        self.assertEqual(plan["candidate_sha"], m.digest(self.candidate))
        self.assertEqual(before, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in before})

    def test_wrong_hash_is_rejected_before_native_observation(self):
        with patch.object(m, "Native", side_effect=AssertionError("native")), \
                self.assertRaisesRegex(m.Failure, "input_hash_mismatch"):
            self.plan(expected_sha="0"*64)

    def test_bad_hash_and_invalid_or_equal_pids(self):
        for update in ({"expected_sha": "no"}, {"center_pid": True}, {"third_pid": 4},
                       {"third_pid": -1}, {"third_pid": 2**32}, {"third_pid": 10}):
            with self.subTest(update=update), self.assertRaises(m.Failure):
                self.plan(**update)

    def test_deadline_is_bounded_and_finite(self):
        for duration in (0, 301, float("inf"), float("nan"), True, "60"):
            with self.subTest(duration=duration), self.assertRaisesRegex(m.Failure, "invalid_seconds"):
                self.plan(duration=duration)
        self.assertEqual(self.plan(duration=300)["seconds"], 300.)

    def test_existing_report_never_overwritten(self):
        self.report.write_bytes(b"existing receipt")
        with self.assertRaisesRegex(m.Failure, "output_already_exists"):
            self.plan()
        self.assertEqual(self.report.read_bytes(), b"existing receipt")

    def test_network_path_is_not_a_local_input(self):
        with self.assertRaisesRegex(m.Failure, "local_file_required"):
            m.explicit_file(Path(r"\\server\share\candidate.exe"))

    def test_cli_without_consent_never_constructs_source(self):
        with patch("sys.stdout", new_callable=io.StringIO) as stdout:
            code = m.main(self.cli(), source_factory=lambda _: self.fail("observation started"))
        report = json.loads(stdout.getvalue())
        self.assertEqual(code, 0)
        self.assertEqual(report["result"], "prepared")
        self.assertFalse(report["observation_requested"])
        self.assertTrue(report["candidate_file_matches"])
        self.assertTrue(all(v is None for v in report["process_identity_checks"].values()))
        self.assertEqual(json.loads(self.report.read_bytes()), report)

    def test_cli_does_not_expose_missing_path_or_exception_text(self):
        self.candidate.unlink()
        with patch("sys.stdout", new_callable=io.StringIO) as stdout:
            self.assertEqual(m.main(self.cli_without_hash_read()), 3)
        text = stdout.getvalue()
        self.assertNotIn(str(self.root), text)
        self.assertNotIn("candidate.exe", text)

    def cli_without_hash_read(self):
        return ["--exe", str(self.candidate), "--sha256", "1"*64,
                "--third-party-exe", str(self.third), "--third-party-sha256", m.digest(self.third),
                "--control-center-pid", "10", "--third-party-pid", "20", "--report", str(self.report)]


class Sequences(unittest.TestCase):
    def test_full_sequence_is_pending_and_all_field_values_stay_null(self):
        report = sequence(good_samples())
        self.assertEqual(report["result"], "pending_field_confirmation")
        self.assertTrue(report["sequence_complete"])
        self.assertTrue(all(report["observed"].values()))
        self.assertIsNone(report["escape_observed"])
        self.assertEqual(report["field_status"], "not_tested")
        self.assertTrue(all(v is None for v in report["field_values"].values()))
        self.assertIn("menu_dismissed_with_escape", report["awaiting_operator_confirmation"])
        self.assertIn("third_party_tray_item_selected", report["awaiting_operator_confirmation"])

    def test_menu_disappearance_never_proves_escape(self):
        # The same public sequence follows Esc, a click or a command. There is
        # deliberately no dismissal-cause input to the production state model.
        report = sequence(good_samples())
        self.assertIsNone(report["escape_observed"])
        self.assertNotEqual(report["result"], "PASS")

    def test_menu_before_tray_is_not_repaired_by_later_valid_samples(self):
        report = sequence([m.Sample(0, center=True), m.Sample(.1, menu=POPUP), *good_samples()])
        self.assertEqual(report["reason"], "menu_before_tray")
        self.assertFalse(report["sequence_complete"])

    def test_preexisting_menu_needs_a_new_center_baseline(self):
        report = sequence([m.Sample(-1, menu=POPUP), *good_samples()])
        self.assertTrue(report["sequence_complete"])
        self.assertEqual(report["transitions"][0]["step"], "control_center")

    def test_system_menu_of_selected_process_cannot_count(self):
        report = sequence(good_samples(m.Menu("system", "selected", OWNER)))
        self.assertEqual(report["reason"], "system_menu_rejected")
        self.assertFalse(report["observed"]["selected_process_menu_owner"])

    def test_shell_candidate_and_other_process_menus_are_rejected(self):
        for owner in ("shell", "candidate", "other"):
            with self.subTest(owner=owner):
                report = sequence(good_samples(m.Menu("popup", owner, OWNER)))
                self.assertEqual(report["reason"], "wrong_menu_owner")

    def test_unknown_owner_is_pending_without_third_party_claim(self):
        report = sequence(good_samples(m.Menu("popup", "unknown")))
        self.assertEqual(report["result"], "pending_field_confirmation")
        self.assertTrue(report["owner_ambiguous"])
        self.assertFalse(report["observed"]["selected_process_menu_owner"])
        self.assertIn("third_party_menu_ownership", report["awaiting_operator_confirmation"])

    def test_non_native_or_unobservable_menu_does_not_complete(self):
        report = sequence(good_samples(m.Menu("unobservable")))
        self.assertFalse(report["sequence_complete"])
        self.assertFalse(report["observed"]["native_popup"])

    def test_stale_tray_transition_is_rejected(self):
        report = sequence([m.Sample(0, center=True), m.Sample(.1, tray=TRAY), m.Sample(3, menu=POPUP)])
        self.assertEqual(report["reason"], "stale_tray_transition")

    def test_fresh_tray_sample_updates_the_transition_window(self):
        report = sequence([m.Sample(0, center=True), m.Sample(.1, tray=TRAY), m.Sample(3, tray=TRAY),
                           m.Sample(3.2, menu=POPUP)])
        self.assertTrue(report["observed"]["native_popup"])

    def test_another_menu_owner_during_same_menu_attempt_is_rejected(self):
        report = sequence([*good_samples()[:3], m.Sample(.3, menu=m.Menu("popup", "selected", (999,)))])
        self.assertEqual(report["reason"], "menu_owner_changed")

    def test_reopen_before_focus_return_is_not_a_return(self):
        report = sequence([*good_samples()[:5], m.Sample(.5, menu=POPUP)])
        self.assertEqual(report["reason"], "menu_reopened_before_focus_return")

    def test_different_tray_window_is_not_same_focus_return(self):
        wrong = ((999, 2000, 30, "ToolbarWindow32"),)
        report = sequence([*good_samples()[:5], m.Sample(.5, tray=wrong, focus=wrong),
                           m.Sample(.8, tray=wrong, focus=wrong)])
        self.assertFalse(report["observed"]["focus_returned"])

    def test_brief_focus_return_requires_stable_observation(self):
        report = sequence([*good_samples()[:6], m.Sample(.55), m.Sample(.6, tray=TRAY, focus=TRAY),
                           m.Sample(.7, tray=TRAY, focus=TRAY)])
        self.assertFalse(report["sequence_complete"])

    def test_process_exit_pid_reuse_and_unavailable_identity_never_count(self):
        for role in range(3):
            for state in ("exited", "pid_reused", "unavailable", "image_changed"):
                with self.subTest(role=role, state=state):
                    identities = ["ok"] * 3
                    identities[role] = state
                    report = sequence([*good_samples()[:3], m.Sample(.3, identities=tuple(identities))])
                    self.assertEqual(report["reason"], "identity_invalid")
                    self.assertFalse(report["sequence_complete"])

    def test_gap_and_nonmonotonic_clock_reject_the_sequence(self):
        self.assertEqual(sequence([m.Sample(0, readable=False)])["reason"], "observation_gap")
        self.assertEqual(sequence([m.Sample(1), m.Sample(0)])["reason"], "nonmonotonic_observation")
        self.assertEqual(sequence([m.Sample(float("nan"))])["reason"], "nonmonotonic_observation")

    def test_unknown_snapshot_contract_is_rejected(self):
        self.assertEqual(sequence([m.Sample(0, identities=("ok",))])["reason"], "invalid_observation")
        self.assertEqual(sequence([m.Sample(0, menu=m.Menu("forged"))])["reason"], "invalid_observation")

    def test_report_does_not_serialize_private_tokens(self):
        secret = ("private window title", "private icon", r"C:\private\media")
        samples = [replace(s, tray=secret if s.tray else None, focus=secret if s.focus else None,
                           menu=m.Menu(s.menu.kind, s.menu.owner, secret if s.menu.token else None))
                   for s in good_samples()]
        text = json.dumps(sequence(samples))
        for item in secret:
            self.assertNotIn(item, text)

    def test_observer_report_cannot_be_used_as_a_completed_field_sheet(self):
        from field_observations import review, template
        proof = dict(version="HarborDesk Dock 0.6.0-preview.26", binary_sha256="1"*64)
        sheet = template(proof)
        before = json.dumps(sheet, sort_keys=True)
        with self.assertRaises(ValueError):
            review(proof, sequence(good_samples()))
        self.assertEqual(before, json.dumps(sheet, sort_keys=True))
        self.assertTrue(all(r["status"] == "not_tested" for r in sheet["checks"].values()))


class FakeSource:
    def __init__(self, samples=(), error=None):
        self.samples, self.error = iter(samples), error
        self.closed = self.started = False
        self.identity_checks = dict.fromkeys(m.PROCESS_CHECKS, True)

    def start(self):
        self.started = True
        if self.error:
            raise self.error

    def sample(self, _):
        return next(self.samples, m.Sample(1.))

    def close(self):
        self.closed = True
        return True


class Lifecycle(unittest.TestCase):
    def observe(self, source, duration=2.):
        now = [0.]
        def sleep(n): now[0] += n
        return m.observe(source, duration, clock=lambda: now[0], sleep=sleep)

    def test_timeout_is_bounded_and_releases_subscription(self):
        source = FakeSource()
        report = self.observe(source)
        self.assertTrue(source.closed)
        self.assertEqual(report["reason"], "observation_timeout")
        self.assertEqual(report["elapsed_ms"], 2000)

    def test_complete_observation_still_returns_pending(self):
        source = FakeSource(good_samples())
        report = self.observe(source)
        self.assertTrue(source.closed)
        self.assertEqual(report["result"], "pending_field_confirmation")
        self.assertTrue(report["cleanup_ok"])

    def test_partial_start_failure_and_interrupt_always_close(self):
        for error in (m.Failure("hook_failed"), KeyboardInterrupt(), OSError("private file path")):
            with self.subTest(error=type(error).__name__):
                source = FakeSource(error=error)
                report = self.observe(source)
                self.assertTrue(source.closed)
                self.assertEqual(report["result"], "error")
                self.assertNotIn("private file path", json.dumps(report))

    def test_cleanup_error_cannot_be_pending_success(self):
        source = FakeSource(good_samples())
        source.close = lambda: False
        self.assertEqual(self.observe(source)["result"], "error")


class FakeApi:
    EVENT = staticmethod(lambda callback: callback)

    def __init__(self, fixture):
        self.paths = {10: fixture.candidate, 20: fixture.third, 30: fixture.shell}
        self.births = {pid: pid*100 for pid in self.paths}
        self.alive = dict.fromkeys(self.paths, True)
        self.closed, self.unhooked, self.callback = [], [], None
        self.gui_flags, self.system_handles, self.hook_fail = 0x10, False, False
        self.windows = {100: (100, 1000, 10, m.CENTER_CLASS), 200: TRAY[0], 201: TRAY[1],
                        300: (300, 3000, 20, "#32768"), 301: OWNER, 400: (400, 2000, 30, "Progman")}

    def OpenProcess(self, rights, inherit, pid):
        assert rights == 0x101000 and inherit is False
        return pid
    def WaitForSingleObject(self, handle, timeout): return 258 if self.alive[handle] else 0
    def process_stamp(self, handle, image_sha):
        return m.ProcessStamp(handle, self.births[handle], self.paths[handle], image_sha)
    def CloseHandle(self, handle): self.closed.append(handle); return True
    def GetCurrentThreadId(self): return 5000
    def GetThreadDesktop(self, _): return 123
    def desktop_name(self, _): return "TestOnlyDesktop"
    def input_name(self): return "TestOnlyDesktop"
    def window(self, hwnd): return self.windows.get(hwnd)
    def GetShellWindow(self): return 400
    def GetParent(self, hwnd): return 201 if hwnd == 200 else 0
    def SetWinEventHook(self, first, last, module, callback, pid, tid, flags):
        assert (first,last,module,pid,tid,flags) == (3,7,None,0,0,2)
        self.callback = callback
        return 0 if self.hook_fail else 888
    def UnhookWinEvent(self, hook): self.unhooked.append(hook); return True
    def gui(self, tid=0):
        return SimpleNamespace(flags=self.gui_flags if tid else 0, menu=301, focus=200)
    def GetMenuBarInfo(self, hwnd, obj, item, ptr):
        if self.system_handles:
            ctypes.cast(ptr, ctypes.POINTER(m.MenuBar)).contents.menu = 555
            return True
        return False
    def PeekMessageW(self, *_): return False
    def popup_windows(self): return [self.windows[300]]
    def GetForegroundWindow(self): return 100


class NativeContracts(Fixture):
    def source(self):
        api = FakeApi(self)
        source = m.Source(self.plan(), api)
        source.start()
        self.addCleanup(source.close)
        return source, api

    def test_pinned_process_identity_and_creation_time(self):
        source, api = self.source()
        pin = source.pins[1]
        self.assertEqual(pin.state(), "ok")
        api.births[20] += 1
        self.assertEqual(pin.state(), "pid_reused")
        api.alive[20] = False
        self.assertEqual(pin.state(), "exited")

    def test_image_replacement_is_not_same_process_identity(self):
        source, _ = self.source()
        self.third.write_bytes(b"changed")
        self.assertEqual(source.pins[1].state(), "image_changed")

    def test_wrong_executable_cannot_be_control_center(self):
        api = FakeApi(self)
        api.paths[10] = self.third
        source = m.Source(self.plan(), api)
        report = m.observe(source, 1)
        self.assertEqual(report["reason"], "candidate_process_mismatch")
        self.assertEqual(api.closed, [10])

    def test_wrong_third_party_process_closes_both_handles(self):
        api = FakeApi(self)
        api.paths[20] = self.candidate
        report = m.observe(m.Source(self.plan(), api), 1)
        self.assertEqual(report["reason"], "third_party_process_mismatch")
        self.assertCountEqual(api.closed, [10,20])

    def test_shell_process_cannot_be_operator_third_party(self):
        api = FakeApi(self)
        plan = self.plan(third_exe=self.shell, third_sha=m.digest(self.shell), third_pid=30)
        report = m.observe(m.Source(plan, api), 1)
        self.assertEqual(report["reason"], "same_process_roles")

    def test_failed_hook_releases_all_pinned_processes(self):
        api = FakeApi(self)
        api.hook_fail = True
        report = m.observe(m.Source(self.plan(), api), 1)
        self.assertEqual(report["reason"], "hook_failed")
        self.assertCountEqual(api.closed, [10,20,30])

    def test_popup_owner_process_and_thread_are_both_required(self):
        source, api = self.source()
        menu = source.classify_menu(api.gui(), api.popup_windows())
        self.assertEqual(menu.owner, "selected")
        api.windows[301] = (301,9999,20,"HiddenOwner")
        self.assertEqual(source.classify_menu(api.gui(), api.popup_windows()).owner, "unknown")

    def test_system_menu_flag_and_equal_system_hmenu_are_rejected(self):
        source, api = self.source()
        api.gui_flags = 8
        self.assertEqual(source.classify_menu(api.gui(), api.popup_windows()).kind, "system")
        api.gui_flags, api.system_handles = 0x10, True
        self.assertEqual(source.classify_menu(api.gui(), api.popup_windows()).kind, "system")

    def test_target_popup_without_queried_owner_is_ambiguous(self):
        source, api = self.source()
        del api.windows[301]
        self.assertEqual(source.classify_menu(api.gui(), api.popup_windows()).owner, "unknown")

    def test_tray_ancestry_must_belong_to_pinned_shell(self):
        source, api = self.source()
        self.assertEqual(source.tray_key(200), TRAY)
        api.windows[201] = (201,2000,20,"TrayNotifyWnd")
        self.assertIsNone(source.tray_key(200))

    def test_partial_popup_lifetime_between_polls_is_not_counted(self):
        source, api = self.source()
        for event in (6,7): api.callback(888,event,None,0,0,0,0)
        with self.assertRaisesRegex(m.Failure, "observation_gap"):
            source.sample(0)

    def test_event_overflow_stops_observation(self):
        source, api = self.source()
        for _ in range(513): api.callback(888,3,None,0,0,0,0)
        with self.assertRaisesRegex(m.Failure, "event_overflow"):
            source.sample(0)

    def test_message_flood_cannot_make_the_deadline_unbounded(self):
        source, api = self.source()
        api.PeekMessageW = lambda *_: True
        api.TranslateMessage = api.DispatchMessageW = lambda *_: 0
        with self.assertRaisesRegex(m.Failure, "event_overflow"):
            source.sample(0)

    def test_input_desktop_change_never_switches_it_back(self):
        source, api = self.source()
        api.input_name = lambda: "OtherDesktop"
        with self.assertRaisesRegex(m.Failure, "input_desktop_changed"):
            source.sample(0)
        self.assertFalse(hasattr(api, "SwitchDesktop"))

    def test_cleanup_is_idempotent_and_unhooks_before_closing_pins(self):
        source, api = self.source()
        self.assertTrue(source.close())
        self.assertTrue(source.close())
        self.assertEqual(api.unhooked, [888])
        self.assertCountEqual(api.closed, [10,20,30])

    def test_unhook_failure_does_not_skip_process_handles(self):
        source, api = self.source()
        api.UnhookWinEvent = lambda _: (_ for _ in ()).throw(OSError("private"))
        self.assertFalse(source.close())
        self.assertFalse(source.close())
        self.assertCountEqual(api.closed, [10,20,30])


@unittest.skipUnless(os.name == "nt", "Windows ABI only")
class Abi(unittest.TestCase):
    def test_exports_and_structures_without_calling_them(self):
        api = m.Native()  # DLL bindings only: no window, hook or screen query.
        if ctypes.sizeof(ctypes.c_void_p) == 8:
            self.assertEqual(ctypes.sizeof(m.Gui), 72)
            self.assertEqual(ctypes.sizeof(m.MenuBar), 48)
        self.assertEqual(len(api.GetProcessTimes.argtypes), 5)
        self.assertEqual(len(api.SetWinEventHook.argtypes), 7)
        for forbidden in ("SendInput", "keybd_event", "SetForegroundWindow", "SwitchDesktop",
                          "PostMessageW", "SendMessageW", "TrackPopupMenu", "SetCursorPos"):
            self.assertFalse(hasattr(api, forbidden))


if __name__ == "__main__":
    unittest.main()
