"""Capture only a hash-verified, Job-owned music self-check on a private desktop.

The operation and owned cleanup have separate outcomes. Timeouts always fail.
Thread stack samples briefly suspend/resume only threads in this owned PID.
All receipts and logs require a new directory.
"""
import sys
sys.dont_write_bytecode = True
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import time

from native_session import Session, profile, require, save_new, sha, base
from owned_stack import inspect_job


def stages(text):
    return [line.strip() for line in text.splitlines() if line.startswith("MUSIC_HIDDEN_STAGE ")]


def qualifies(report):
    return (report.get("normal_exit") is True and report.get("exit_code") == 0
            and report.get("timed_out") is False and report.get("forced_owned_cleanup") is False
            and report.get("private_desktop_closed") is True
            and report.get("physical_input_desktop_unchanged") is True
            and report.get("owned_physical_foreground_seen") is False
            and report.get("native_playback_marker_reached") is True and "failure" not in report)


class HiddenSession(Session):
    """Allow unrelated user focus changes, while forbidding our own activation.

These windows are never on the input desktop. Desktop identity and the
foreground's membership in the owned PID set are checked every polling turn.
"""
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.input_before = self.input_desktop()
        self.owned_foreground_seen = False

    def input_desktop(self):
        n = self.native
        open_input = base.bind(n.u, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
        get_name = base.bind(n.u, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int,
                             c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
        desk = open_input(0, False, 1)  # READOBJECTS; no switch or state change
        require(desk, "input_desktop_read_failed")
        try:
            name, size = c.create_unicode_buffer(256), w.DWORD()
            require(get_name(desk, 2, name, c.sizeof(name), c.byref(size)), "input_desktop_identity_failed")
            return name.value
        finally:
            require(n.CloseDesktop(desk), "input_desktop_read_handle_close_failed")

    def guard(self):
        require(self.input_desktop() == self.input_before, "physical_input_desktop_changed")
        foreground = self.native.GetForegroundWindow()
        if foreground:
            pid = self.native.pid(foreground)
            if pid == self.proc.pid or pid in self.children:
                self.owned_foreground_seen = True
                raise base.Failure("owned_window_became_physical_foreground")


def run(exe, expected, root, output, timeout=25, probes=(10, 18), arguments=None):
    exe, root, output = Path(exe).resolve(strict=True), Path(root).resolve(strict=True), Path(output).resolve()
    require(len(expected) == 64 and all(v in "0123456789abcdef" for v in expected), "explicit_sha256_required")
    require(sha(exe) == expected and exe.is_relative_to(root), "diagnostic_executable_identity_mismatch")
    require(0 < timeout <= 120 and all(0 < v < timeout for v in probes), "invalid_bounded_probe_schedule")
    output.mkdir(parents=True, exist_ok=False)
    args = arguments or ["--music-check"]
    report = {"schema": 1, "result": "FAIL", "exe_sha256": expected, "arguments": args,
              "surface": "private_desktop_never_activated", "timeout_seconds": timeout,
              "diagnostic_scope": "owned_job_exact_exe_sha256_own_threads_local_symbols_only",
              "stack_samples": [], "normal_exit": False, "timed_out": False}
    s = HiddenSession(exe, args, profile(output / "profile"), (output / "stdout.log", output / "stderr.log"))
    started = time.monotonic()
    pending = sorted(probes)
    try:
        with s:
            while s.native.WaitForSingleObject(s.proc.process, 100) == 258:
                s.guard()
                elapsed = time.monotonic() - started
                if pending and elapsed >= pending[0]:
                    pending.pop(0)
                    details = inspect_job(s.job, root, exe, expected)
                    require(isinstance(details, list) and len(details) == 1, "owned_stack_capture_missing_exact_process")
                    sample = {"elapsed_seconds": round(elapsed, 3), "processes": details}
                    name = f"stack-{len(report['stack_samples'])+1}.json"
                    save_new(output / name, sample)
                    report["stack_samples"].append({"path": name, "sha256": sha(output / name)})
                if time.monotonic() - started >= timeout:
                    report["timed_out"] = True
                    report["operation_outcome"] = "timeout_before_natural_exit"
                    break
            if not report["timed_out"]:
                code = w.DWORD()
                require(s.native.GetExitCodeProcess(s.proc.process, c.byref(code)), "owned_exit_code_query_failed")
                report.update(exit_code=code.value, normal_exit=True, operation_outcome="natural_exit")
    except BaseException as error:
        report["failure"] = str(error)
    finally:
        report.update(forced_owned_cleanup=bool(s.forced_cleanup), private_desktop_closed=s.desktop is None,
                      physical_foreground_unchanged=s.native.GetForegroundWindow() == s.foreground,
                      physical_input_desktop_unchanged=s.input_desktop() == s.input_before,
                      owned_physical_foreground_seen=s.owned_foreground_seen,
                      elapsed_seconds=round(time.monotonic() - started, 3))
        stdout = (output / "stdout.log").read_text("utf-8", errors="replace") if (output / "stdout.log").is_file() else ""
        stderr = (output / "stderr.log").read_text("utf-8", errors="replace") if (output / "stderr.log").is_file() else ""
        report["native_playback_marker_reached"] = "music-panel .23 native:" in stdout and "close PASS" in stdout
        report["stages"] = stages(stderr)
        report["logs"] = [{"path": name, "sha256": sha(output / name)} for name in ("stdout.log", "stderr.log") if (output / name).is_file()]
        if qualifies(report):
            report["result"] = "PASS"
        save_new(output / "result.json", report)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--exe-sha256", required=True)
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--timeout", type=float, default=25)
    p.add_argument("--probe-at", type=float, action="append")
    p.add_argument("--test-argument", action="append")
    a = p.parse_args()
    result = run(a.exe, a.exe_sha256, a.root, a.output, a.timeout,
                 tuple(a.probe_at or (10, 18)), a.test_argument)
    print(json.dumps(result, ensure_ascii=False))
    raise SystemExit(0 if result["result"] == "PASS" else 1)
