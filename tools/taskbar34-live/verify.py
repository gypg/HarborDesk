"""Only injected Shell mutations and never-activated, owned Win32 windows.

Requires an executable built with --features test-shell. Never runs no-arg CLI.
All profiles, crashes and state edits are under a new --output-dir.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from native_probe import Panel, need, wait, ORIGINAL, CURRENT, PREVIEW, RESTORE, REFRESH, STATUS, CLOSE


def read(path):
    deadline = time.monotonic() + 3
    while True:
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except PermissionError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(.01)


class Verification:
    def __init__(self, exe, output):
        self.exe, self.output = exe, output
        self.results, self.steps = [], []
        self.processes = 0

    def cli(self, root, action, *extra, expected=0):
        env = dict(os.environ, LOCALAPPDATA=str(root/"LocalAppData"), APPDATA=str(root/"AppData"))
        args = [str(self.exe), "--injected", str(root), "--action", action, *extra]
        proc = subprocess.run(args, env=env, capture_output=True, encoding="utf-8",
                              timeout=12, creationflags=subprocess.CREATE_NO_WINDOW)
        self.processes += 1
        payload = None
        if proc.returncode != 86:
            payload = json.loads(proc.stdout)
        self.steps.append({"action": action, "exit_code": proc.returncode, "result": payload,
                           "stderr": proc.stderr.strip()})
        need(proc.returncode == expected, "injected_child_exit_mismatch")
        return payload

    def init(self, name, flags=2):
        root = self.output/"fixtures"/name
        root.mkdir(parents=True, exist_ok=False)
        self.cli(root, "init", "--flags", str(flags))
        return root

    def state(self, root):
        return read(root/"owned-shell-v1.json")

    def wal(self, root):
        return root/"live-autohide-wal-v1.json"

    def edit(self, root, flags=None, restart=False, available=None):
        # Sole external writer to this owned fake state. No private knowledge
        # such as bit revisions is presented to the production transaction.
        state = self.state(root)
        if flags is not None:
            state["snapshot"]["flags"] = flags
        if restart:
            state["snapshot"]["identity"]["created"] += 1
        if available is not None:
            state["available"] = available
        destination = root/"owned-shell-v1.json"
        temp = root/"external-edit.tmp"
        temp.write_text(json.dumps(state), encoding="utf-8")
        deadline = time.monotonic()+3
        while True:
            try:
                os.replace(temp, destination)
                return
            except PermissionError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(.01)

    def run(self, name, fn):
        start = time.monotonic()
        try:
            detail = fn() or {}
            result = {"name": name, "ok": True, "details": detail}
        except Exception as exc:
            text = str(exc)
            code = text if isinstance(exc, AssertionError) and all(c.isalnum() or c == "_" for c in text) else type(exc).__name__
            result = {"name": name, "ok": False, "error_code": code}
        result["elapsed_ms"] = round((time.monotonic()-start)*1000)
        self.results.append(result)
        print(name, "PASS" if result["ok"] else "FAIL "+result["error_code"], flush=True)

    def roundtrip(self):
        root = self.init("roundtrip", 0xa2)
        need(self.cli(root, "preview")["outcome"] == "previewing", "preview_unconfirmed")
        state = self.state(root)
        need(state["snapshot"]["flags"] == 0xa3 and state["last_write_had_wal"], "missing_wal_or_bits")
        need(self.cli(root, "close")["outcome"] == "recovery_pending", "reopen_implicitly_restored")
        need(self.state(root)["calls"] == 1, "reopen_reached_setter")
        need(self.cli(root, "restore")["outcome"] == "restored", "explicit_restore_failed")
        need(self.state(root)["snapshot"]["flags"] == 0xa2, "restore_lost_flags")
        return {"wal_before_both_setters": True, "reopen_requires_explicit_restore": True}

    def already_enabled(self):
        root = self.init("original-on", 3)
        need(self.cli(root, "preview")["outcome"] == "already_enabled", "original_on_not_noop")
        need(not self.wal(root).exists() and self.state(root)["calls"] == 0, "original_on_claimed")

    def crash(self, point):
        root = self.init("crash-"+point)
        if point in ("before_restore_set", "after_restore_set"):
            self.cli(root, "preview")
            self.cli(root, "restore", "--cut", point, expected=86)
        else:
            self.cli(root, "preview", "--cut", point, expected=86)
        need(self.wal(root).is_file(), "crash_lost_wal")
        calls = self.state(root)["calls"]
        need(self.cli(root, "close")["outcome"] == "recovery_pending", "crash_reopen_wrote")
        need(self.state(root)["calls"] == calls, "crash_automatic_setter")
        self.cli(root, "restore")
        need(not self.wal(root).exists() and self.state(root)["snapshot"]["flags"] == 2, "crash_restore_failed")
        need(self.state(root)["calls"] == (0 if point == "after_wal" else 2), "crash_double_restore")
        return {"actual_crash_exit": 86, "checkpoint": point, "recovered_by_new_process": True}

    def other_bits(self):
        root = self.init("other-bits")
        self.cli(root, "preview")
        self.cli(root, "user-flags", "--flags", "129")
        self.cli(root, "restore")
        need(self.state(root)["snapshot"]["flags"] == 128, "other_bits_overwritten")

    def restart(self):
        root = self.init("restart")
        self.cli(root, "preview")
        self.cli(root, "restart", "--flags", "145")
        need(self.cli(root, "restore")["outcome"] == "yielded", "restart_not_yielded")
        need(self.state(root)["calls"] == 1 and self.state(root)["snapshot"]["flags"] == 145, "restart_overwritten")
        need(self.cli(root, "restore")["outcome"] == "acknowledged", "yield_ack_failed")

    def bad_wal(self, name, data, code):
        root = self.init(name)
        self.wal(root).write_bytes(data)
        for action in ("preview", "restore"):
            need(self.cli(root, action, expected=1)["error_code"] == code, "bad_wal_wrong_error")
        need(self.wal(root).read_bytes() == data and self.state(root)["calls"] == 0, "bad_wal_changed")

    def fault(self, fault, code):
        root = self.init("fault-"+fault)
        self.cli(root, fault)
        need(self.cli(root, "preview", expected=1)["error_code"] == code, "fault_wrong_error")
        need(self.state(root)["calls"] == (1 if fault == "ignore" else 0), "fault_wrong_calls")
        self.cli(root, "clear-fault")
        self.cli(root, "restore")
        need(self.state(root)["snapshot"]["flags"] == 2, "fault_restore_wrong")

    def report_no_overwrite(self):
        root = self.init("report-exists")
        report = root/"report.json"
        report.write_bytes(b"original")
        need(self.cli(root, "preview", "--report", str(report), expected=1)["error_code"] == "report_exists", "report_overwrite_allowed")
        need(report.read_bytes() == b"original" and self.state(root)["calls"] == 0, "report_or_shell_changed")

    def settled(self, panel, button=PREVIEW):
        wait(lambda: bool(panel.n.IsWindowEnabled(panel.child(button))), "native_not_settled")

    def panel(self, root, report=False):
        args = ["--injected", str(root)]
        if report:
            args += ["--report", str(root/"panel.json")]
        self.processes += 1
        return Panel(self.exe, args, root)

    def native_roundtrip(self):
        root = self.init("native-roundtrip")
        with self.panel(root, True) as p:
            self.settled(p)
            p.check_title()
            p.check_geometry_and_tab()
            need(self.state(root)["calls"] == 0, "opening_native_wrote")
            p.focus(PREVIEW); p.key(32)
            wait(lambda: self.state(root)["snapshot"]["flags"] == 3, "space_preview_failed")
            self.settled(p, RESTORE)
            need("自动隐藏：开" in p.text(CURRENT) and "自动隐藏：关" in p.text(ORIGINAL), "native_labels_wrong")
            p.focus(RESTORE); p.key(13)
            self.settled(p)
            need(self.state(root)["snapshot"]["flags"] == 2, "enter_restore_failed")
            p.click(PREVIEW); self.settled(p, RESTORE)
            p.focus(CLOSE); p.close(escape=True)
            need(not p.forced_cleanup, "native_forced_cleanup")
        result = read(root/"panel.json")
        need(result["view"]["outcome"] == "restored" and result["real_setter_calls"] == 0, "native_receipt_wrong")
        need(self.state(root)["calls"] == 4 and not self.wal(root).exists(), "close_restore_failed")
        with self.panel(root) as p:
            self.settled(p)
            p.close()
        need(self.state(root)["calls"] == 4, "second_open_mutated")
        return {"native_windows": 2, "space_enter_escape": True, "geometry_and_tab": True,
                "getwindowtext_wm_gettext_title_match": True,
                "foreground_preserved": True, "input_desktop_preserved": True}

    def native_crash(self):
        root = self.init("native-kill")
        with self.panel(root) as p:
            self.settled(p); p.click(PREVIEW); self.settled(p, RESTORE)
            need(p.n.TerminateJobObject(p.job, 86), "owned_crash_failed")
            need(p.n.WaitForSingleObject(p.proc.process, 5000) == 0, "owned_crash_wait_failed")
            p.guard_desktop()
        need(self.state(root)["snapshot"]["flags"] == 3 and self.wal(root).is_file(), "crash_state_missing")
        with self.panel(root) as p:
            self.settled(p, RESTORE)
            need("中断记录" in p.text(STATUS) and self.state(root)["calls"] == 1, "reopen_not_readonly")
            p.close()
        need(self.state(root)["calls"] == 1, "closing_unowned_recovery_wrote")
        with self.panel(root) as p:
            self.settled(p, RESTORE); p.click(RESTORE); self.settled(p); p.close()
        need(self.state(root)["calls"] == 2 and not self.wal(root).exists(), "native_reopen_explicit_restore_failed")
        return {"intentional_owned_job_exit": 86, "reopened_windows": 2, "recovery_requires_click": True}

    def native_conflict(self, name, restart=False):
        root = self.init(name)
        with self.panel(root) as p:
            self.settled(p); p.click(PREVIEW); self.settled(p, RESTORE)
            self.edit(root, flags=2 if not restart else 145, restart=restart)
            wait(lambda: self.wal(root).exists() and read(self.wal(root))["phase"] == "yielded", "native_conflict_not_observed")
            # An observed ABA must stay yielded without artificial writer IDs.
            if not restart:
                self.edit(root, flags=3)
            p.click(REFRESH)
            self.settled(p, RESTORE)
            need("保留当前设置" in p.text(RESTORE), "native_conflict_not_visible")
            p.click(RESTORE); self.settled(p); p.close()
        need(self.state(root)["calls"] == 1, "conflict_reached_setter")
        need(self.state(root)["snapshot"]["flags"] == (145 if restart else 3), "conflict_overwritten")

    def native_abandon(self):
        root = self.init("native-abandon")
        self.cli(root, "preview", "--cut", "after_set", expected=86)
        with self.panel(root) as p:
            self.settled(p, RESTORE)
            p.check_title()
            need("保留当前设置" in p.text(PREVIEW), "recovery_has_no_abandon_choice")
            p.focus(PREVIEW); p.key(13)
            wait(lambda: not self.wal(root).exists(), "recovery_abandon_failed")
            p.close()
        need(self.state(root)["calls"] == 1 and self.state(root)["snapshot"]["flags"] == 3, "abandon_changed_shell")
        return {"explicit_keep_current": True, "new_setter_calls": 0}

    def native_stale_reopen(self):
        root = self.init("native-stale-reopen")
        self.cli(root, "preview", "--cut", "after_set", expected=86)
        self.cli(root, "restart", "--flags", "145")
        with self.panel(root) as p:
            self.settled(p, RESTORE)
            p.check_title()
            need(read(self.wal(root))["phase"] == "yielded", "stale_wal_not_yielded")
            need("保留当前设置" in p.text(RESTORE), "stale_wal_restore_still_enabled")
            need(not p.n.IsWindowEnabled(p.child(PREVIEW)), "stale_wal_can_reacquire")
            need(self.state(root)["calls"] == 1, "stale_reopen_wrote")
            p.close()
        need(self.wal(root).is_file() and self.state(root)["calls"] == 1, "stale_close_lost_record_or_wrote")
        with self.panel(root) as p:
            self.settled(p, RESTORE)
            need("保留当前设置" in p.text(RESTORE), "yielded_restart_regained_ownership")
            p.focus(RESTORE); p.key(13)
            wait(lambda: not self.wal(root).exists(), "stale_explicit_abandon_failed")
            p.close()
        need(self.state(root)["calls"] == 1 and self.state(root)["snapshot"]["flags"] == 145, "stale_abandon_changed_settings")
        return {"new_processes": 2, "stale_identity_detected": True,
                "same_autohide_bit_grants_ownership": False, "new_setter_calls": 0,
                "explicit_keep_current": True}

    def native_bits(self):
        root = self.init("native-other-bits")
        with self.panel(root) as p:
            self.settled(p); p.click(PREVIEW); self.settled(p, RESTORE)
            self.edit(root, flags=129)
            p.close()
        need(self.state(root)["snapshot"]["flags"] == 128 and self.state(root)["calls"] == 2, "native_other_bits_lost")

    def native_lock_spoof(self):
        root = self.init("native-lock-spoof")
        with self.panel(root) as p:
            self.settled(p)
            need(self.cli(root, "preview", expected=1)["error_code"] == "busy", "second_owner_accepted")
            p.send(p.hwnd, 0x111, PREVIEW, 0)
            need(self.state(root)["calls"] == 0, "forged_command_started")
            p.close()

    def native_future(self):
        root = self.init("native-future")
        data = b'{"version":2,"future":true}'
        self.wal(root).write_bytes(data)
        with self.panel(root, True) as p:
            wait(lambda: "版本较新" in p.text(STATUS), "future_error_not_visible")
            need(not p.n.IsWindowEnabled(p.child(PREVIEW)), "future_enabled_preview")
            p.close(expected=1)
        need(self.wal(root).read_bytes() == data and self.state(root)["calls"] == 0, "future_mutated")

    def native_unavailable(self):
        root = self.init("native-unavailable")
        self.cli(root, "unavailable")
        with self.panel(root) as p:
            wait(lambda: "不可用" in p.text(STATUS), "unavailable_error_not_visible")
            need(not p.n.IsWindowEnabled(p.child(PREVIEW)), "unavailable_enabled_preview")
            self.edit(root, available=True)
            p.click(REFRESH); self.settled(p); p.close()
        need(self.state(root)["calls"] == 0, "unavailable_setter")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    version = subprocess.run([str(exe), "--version"], capture_output=True, text=True,
                             timeout=8, creationflags=subprocess.CREATE_NO_WINDOW)
    need(version.returncode == 0 and json.loads(version.stdout)["test_shell_feature"], "injected_feature_required")
    args.output_dir.mkdir(parents=True, exist_ok=False)
    v = Verification(exe, args.output_dir)
    cases = [("explicit_roundtrip", v.roundtrip), ("original_on_noop", v.already_enabled)]
    for point in ("after_wal", "after_set", "after_applied", "before_restore_set", "after_restore_set"):
        cases.append(("crash_"+point, lambda point=point: v.crash(point)))
    cases += [("merge_other_bits", v.other_bits), ("explorer_changed", v.restart)]
    for name, data, code in [("bad_json", b'{bad', "journal_invalid"),
                             ("future", b'{"version":2,"future":true}', "journal_future"),
                             ("duplicate", b'{"version":1,"version":1}', "journal_invalid"),
                             ("oversize", b' '*33000, "journal_invalid")]:
        cases.append((name, lambda name=name, data=data, code=code: v.bad_wal(name, data, code)))
    for fault, code in [("reject", "setter_rejected"), ("ignore", "confirmation_timeout"), ("unavailable", "shell_unavailable")]:
        cases.append(("fault_"+fault, lambda fault=fault, code=code: v.fault(fault, code)))
    cases += [("report_no_overwrite", v.report_no_overwrite), ("native_roundtrip", v.native_roundtrip),
              ("native_crash_reopen", v.native_crash),
              ("native_observed_aba", lambda: v.native_conflict("native-observed-aba")),
              ("native_explorer_restart", lambda: v.native_conflict("native-restart", True)),
              ("native_merge_other_bits", v.native_bits), ("native_lock_spoof", v.native_lock_spoof),
              ("native_crash_abandon", v.native_abandon),
              ("native_stale_wal_reopen", v.native_stale_reopen),
              ("native_future_readable", v.native_future), ("native_unavailable_readable", v.native_unavailable)]
    for name, case in cases:
        v.run(name, case)
    summary = {"schema": 1, "kind": "taskbar34_live_injected_verification",
               "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
               "passed": sum(r["ok"] for r in v.results), "failed": sum(not r["ok"] for r in v.results),
               "cases": v.results, "independent_processes": v.processes,
               "native_desktop": "private_never_activated", "real_system_setter_calls": 0,
               "ordinary_desktop_test": "not_run", "system_integration": "not_tested",
               "aba_boundary": "unobserved_AppBar_writes_are_not_attributable"}
    (args.output_dir/"steps.json").write_text(json.dumps(v.steps, ensure_ascii=False, indent=2), encoding="utf-8")
    (args.output_dir/"summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"passed": summary["passed"], "failed": summary["failed"]}))
    return int(bool(summary["failed"]))


if __name__ == "__main__":
    raise SystemExit(main())
