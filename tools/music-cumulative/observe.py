"""Two fixed 25-second hidden checks and one visible regression of ONE final EXE."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

from music_cumulative_contract import (PUBLIC, PUBLIC_SUMMARY_SHA256, checked_path,
                                       digest, public_files, regular_bytes, save_new)

ROUNDS = ("hidden-r1", "hidden-r2", "visible-r1")
HIDDEN_TIMEOUT = 25
# This watchdog bounds a broken observer/cleanup. Its timeout is always FAIL;
# it never extends the product's 25-second natural-exit deadline.
WORKER_WATCHDOG = 50
HELPERS = ("run_hidden.py", "visible_smoke.py", "native_session.py", "native_api.py",
           "native_policy.py", "owned_stack.py")
HIDDEN_FIELDS = ("normal_exit", "exit_code", "timed_out", "timeout_seconds", "arguments",
                 "native_playback_marker_reached", "forced_owned_cleanup", "private_desktop_closed",
                 "physical_foreground_unchanged", "physical_input_desktop_unchanged",
                 "owned_physical_foreground_seen", "elapsed_seconds")
VISIBLE_FIELDS = ("normal_visible_exit_codes", "silent_generated_wav_only",
                  "interactive_default_ime_window_present", "interactive_default_ime_window_still_present",
                  "wav_exclusive_read_after_close", "forced_owned_cleanup", "private_desktop_closed",
                  "physical_foreground_unchanged", "elapsed_seconds", "checks")


def qualifies(raw, kind, expected):
    if (raw.get("result") != "PASS" or raw.get("exe_sha256") != expected or "failure" in raw
            or raw.get("forced_owned_cleanup") is not False
            or raw.get("private_desktop_closed") is not True
            or raw.get("physical_foreground_unchanged") is not True):
        return False
    if kind == "hidden":
        return (raw.get("normal_exit") is True and raw.get("exit_code") == 0
                and raw.get("timed_out") is False and raw.get("timeout_seconds") == HIDDEN_TIMEOUT
                and raw.get("arguments") == ["--music-check"]
                and raw.get("physical_input_desktop_unchanged") is True
                and raw.get("owned_physical_foreground_seen") is False
                and raw.get("native_playback_marker_reached") is True
                and type(raw.get("elapsed_seconds")) in (float, int)
                and 0 <= raw["elapsed_seconds"] <= HIDDEN_TIMEOUT
                and raw.get("stack_samples") == [])
    if kind != "visible":
        return False
    checks = raw.get("checks", [])
    actions = [row.get("action") for row in checks if isinstance(row, dict)]
    return (raw.get("normal_visible_exit_codes") == [0]
            and raw.get("silent_generated_wav_only") is True
            and raw.get("interactive_default_ime_window_present") is True
            and raw.get("interactive_default_ime_window_still_present") is True
            and raw.get("wav_exclusive_read_after_close") is True
            and actions == ["正在播放", "已暂停", "继续播放", "正在播放", "正在播放", "natural_end_advances_queue"]
            and checks[-1].get("result") == "PASS")


def _sanitized(raw, kind):
    fields = HIDDEN_FIELDS if kind == "hidden" else VISIBLE_FIELDS
    return {key: raw[key] for key in fields if key in raw}


def _worker(kind, exe, expected, output):
    """Fresh Python process: local public helper imports cannot collide with parent tools."""
    public_files(HELPERS)
    sys.path.insert(0, str(PUBLIC))
    import run_hidden
    import visible_smoke

    sessions = []
    original_session = run_hidden.HiddenSession

    class StrictSession(original_session):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, **kwargs)
            sessions.append(self)

        def guard(self):
            super().guard()
            run_hidden.require(self.native.GetForegroundWindow() == self.foreground,
                               "physical_foreground_changed")

    run_hidden.HiddenSession = StrictSession
    visible_smoke.Session = StrictSession
    if kind == "hidden":
        # Empty probes explicitly avoid collecting PID/TID/stack snapshots.
        raw = run_hidden.run(exe, expected, exe.parent, output,
                             timeout=HIDDEN_TIMEOUT, probes=(), arguments=["--music-check"])
    else:
        raw = visible_smoke.run(exe, expected, output)
    input_ok = bool(sessions) and all(s.input_desktop() == s.input_before for s in sessions)
    foreground_ok = bool(sessions) and all(s.native.GetForegroundWindow() == s.foreground for s in sessions)
    owner_ok = bool(sessions) and all(not s.owned_foreground_seen for s in sessions)
    raw_file = output / "result.json"
    report = {"schema": 1, "kind": kind, "result": "FAIL", "exe_sha256": expected,
              "raw_receipt": {"path": "result.json", "sha256": digest(regular_bytes(raw_file))},
              "physical_input_desktop_unchanged": input_ok, "physical_foreground_unchanged": foreground_ok,
              "owned_physical_foreground_seen": not owner_ok,
              "private_session_count": len(sessions), "observation": _sanitized(raw, kind)}
    if (qualifies(raw, kind, expected) and input_ok and foreground_ok and owner_ok
            and len(sessions) == (1 if kind == "hidden" else 2)):
        report["result"] = "PASS"
    save_new(output / "observation.json", report)
    return report


@contextlib.contextmanager
def _pin_exe(exe):
    """Keep this exact EXE readable/executable, denying replacement or writes on Windows."""
    if os.name != "nt":
        raise ValueError("native observation requires Windows")
    import ctypes as c
    from ctypes import wintypes as w
    kernel = c.WinDLL("kernel32", use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = (w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
    create.restype = w.HANDLE
    close = kernel.CloseHandle
    close.argtypes, close.restype = (w.HANDLE,), w.BOOL
    handle = create(str(exe), 0x80000000, 1, None, 3, 0x80, None)  # READ, SHARE_READ, OPEN_EXISTING
    if handle in (None, c.c_void_p(-1).value):
        raise ValueError("final EXE could not be pinned for read-only observation")
    try:
        yield
    finally:
        if not close(handle):
            raise ValueError("final EXE read handle close failed")


def _run_child(kind, exe, expected, output):
    command = [sys.executable, "-B", "-X", "utf8", str(Path(__file__).resolve()),
               "--worker", kind, str(exe), "--exe-sha256", expected, "--output", str(output)]
    # Logs contain only this observer, not the caller's environment or argv.
    with (output.parent / (output.name + "-driver.stdout")).open("xb") as stdout, \
            (output.parent / (output.name + "-driver.stderr")).open("xb") as stderr:
        result = subprocess.run(command, stdout=stdout, stderr=stderr, timeout=WORKER_WATCHDOG,
                                env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
                                creationflags=0x08000000 if os.name == "nt" else 0)
    return result.returncode


def _read_round(output, case, exe_sha, code):
    kind = "hidden" if case.startswith("hidden") else "visible"
    directory = output / case
    observation_file, raw_file = directory / "observation.json", directory / "result.json"
    report = json.loads(regular_bytes(observation_file))
    raw = json.loads(regular_bytes(raw_file))
    if report.get("raw_receipt") != {"path": "result.json", "sha256": digest(regular_bytes(raw_file))}:
        raise ValueError("raw observation receipt hash mismatch")
    passed = (code == 0 and report.get("result") == "PASS" and report.get("exe_sha256") == exe_sha
              and report.get("kind") == kind and qualifies(raw, kind, exe_sha)
              and report.get("physical_input_desktop_unchanged") is True
              and report.get("physical_foreground_unchanged") is True
              and report.get("owned_physical_foreground_seen") is False
              and report.get("private_session_count") == (1 if kind == "hidden" else 2))
    return {"case": case, "kind": kind, "result": "PASS" if passed else "FAIL", "exe_sha256": exe_sha,
            "worker_exit_code": code, "raw_receipt": {"path": case + "/result.json", "sha256": digest(regular_bytes(raw_file))},
            "observer_receipt": {"path": case + "/observation.json", "sha256": digest(regular_bytes(observation_file))},
            "physical_input_desktop_unchanged": report.get("physical_input_desktop_unchanged") is True,
            "observation": _sanitized(raw, kind)}


def observe_pair(exe: str | Path, expected_sha256: str, output: str | Path) -> dict:
    """Run each fixed round once; return/save pair.json. No retries or rebuilds.

    Invalid inputs raise ValueError before creating output. Runtime failures
    produce FAIL receipts; a timeout/forced cleanup can never qualify as PASS.
    """
    if not isinstance(expected_sha256, str) or not re.fullmatch(r"[0-9a-f]{64}", expected_sha256):
        raise ValueError("explicit lowercase EXE SHA256 required")
    exe = checked_path(exe)
    output = checked_path(output, exists=False)
    if os.path.lexists(output):
        raise ValueError("observation output already exists")
    if exe.is_relative_to(output):
        raise ValueError("observation output overlaps EXE")
    public_files(HELPERS)
    if digest(regular_bytes(exe)) != expected_sha256:
        raise ValueError("final EXE SHA256 mismatch")
    report = {"schema": 1, "kind": "cumulative-music-paired-observation", "result": "FAIL",
              "exe_sha256": expected_sha256, "public_summary_sha256": PUBLIC_SUMMARY_SHA256,
              "hidden_timeout_seconds": HIDDEN_TIMEOUT, "planned_rounds": list(ROUNDS), "rounds": [],
              "surface": "private_desktops_never_activated", "audio": "generated_silent_wav_only"}
    created = False
    started = time.monotonic()
    try:
        with _pin_exe(exe):
            if digest(regular_bytes(exe)) != expected_sha256:
                raise ValueError("final EXE changed before observation")
            output.mkdir(parents=True, exist_ok=False)
            created = True
            for case in ROUNDS:
                if digest(regular_bytes(exe)) != expected_sha256:
                    raise ValueError("final EXE changed between rounds")
                print("music-cumulative observing " + case, file=sys.stderr, flush=True)
                code = _run_child("hidden" if case.startswith("hidden") else "visible",
                                  exe, expected_sha256, output / case)
                row = _read_round(output, case, expected_sha256, code)
                report["rounds"].append(row)
                if row["result"] != "PASS":
                    break  # Keep this failure; never rerun a round to obtain PASS.
            report["exe_sha256_after"] = digest(regular_bytes(exe))
            report["same_exe_all_rounds"] = report["exe_sha256_after"] == expected_sha256
            if (len(report["rounds"]) == len(ROUNDS) and report["same_exe_all_rounds"]
                    and all(row["result"] == "PASS" for row in report["rounds"])):
                report["result"] = "PASS"
        report["executable_read_handle_closed"] = True
    except Exception as error:
        if not created:
            raise
        report["result"] = "FAIL"
        report["failure_category"] = type(error).__name__  # No absolute paths from exception text.
        if isinstance(error, subprocess.TimeoutExpired):
            report["failure_category"] = "observer_watchdog_timeout"
    finally:
        if created:
            report["elapsed_seconds"] = round(time.monotonic() - started, 3)
            save_new(output / "pair.json", report)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", choices=("hidden", "visible"), help=argparse.SUPPRESS)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--exe-sha256", required=True)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.worker:
        result = _worker(args.worker, args.exe.resolve(strict=True), args.exe_sha256, args.output.resolve())
    else:
        result = observe_pair(args.exe, args.exe_sha256, args.output)
    print(json.dumps(result, ensure_ascii=False))
    raise SystemExit(0 if result["result"] == "PASS" else 1)
