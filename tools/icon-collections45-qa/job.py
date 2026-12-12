"""专属 Job 构建/测试载体：隐藏自建窗口、硬超时及退出核对。"""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time


def run(exe: Path, out: Path, timeout: int, *, arguments: list[str] | None = None,
        cwd: Path | None = None, env: dict[str, str] | None = None) -> dict:
    import _winapi
    import msvcrt

    if os.name != "nt":
        raise RuntimeError("此 QA runner 需要 Windows")
    exe = exe.resolve(strict=True)
    out = out.resolve()
    out.mkdir(exist_ok=False)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    user = c.WinDLL("user32", use_last_error=True)

    class BasicLimits(c.Structure):
        _fields_ = [("per_process", c.c_int64), ("per_job", c.c_int64), ("flags", w.DWORD), ("minimum", c.c_size_t), ("maximum", c.c_size_t), ("active_limit", w.DWORD), ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD)]

    class Io(c.Structure):
        _fields_ = [(name, c.c_uint64) for name in ("reads", "writes", "other", "read_bytes", "write_bytes", "other_bytes")]

    class Extended(c.Structure):
        _fields_ = [("basic", BasicLimits), ("io", Io), ("process_memory", c.c_size_t), ("job_memory", c.c_size_t), ("peak_process", c.c_size_t), ("peak_job", c.c_size_t)]

    class Accounting(c.Structure):
        _fields_ = [("user", c.c_int64), ("kernel", c.c_int64), ("period_user", c.c_int64), ("period_kernel", c.c_int64), ("faults", w.DWORD), ("total", w.DWORD), ("active", w.DWORD), ("terminated", w.DWORD)]

    kernel.CreateJobObjectW.argtypes = [c.c_void_p, w.LPCWSTR]
    kernel.CreateJobObjectW.restype = w.HANDLE
    kernel.SetInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]
    kernel.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
    kernel.QueryInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p]
    kernel.TerminateJobObject.argtypes = [w.HANDLE, w.UINT]
    kernel.ResumeThread.argtypes = [w.HANDLE]
    kernel.ResumeThread.restype = w.DWORD
    kernel.CloseHandle.argtypes = [w.HANDLE]
    user.GetForegroundWindow.restype = w.HWND
    user.OpenInputDesktop.argtypes = [w.DWORD, w.BOOL, w.DWORD]
    user.OpenInputDesktop.restype = w.HANDLE
    user.GetUserObjectInformationW.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)]
    user.CloseDesktop.argtypes = [w.HANDLE]

    def desktop() -> str:
        desk = user.OpenInputDesktop(0, False, 1)
        if not desk:
            raise c.WinError(c.get_last_error())
        try:
            name = c.create_unicode_buffer(512)
            needed = w.DWORD()
            if not user.GetUserObjectInformationW(desk, 2, name, c.sizeof(name), c.byref(needed)):
                raise c.WinError(c.get_last_error())
            return name.value
        finally:
            user.CloseDesktop(desk)

    def active(job) -> int:
        info = Accounting()
        if not kernel.QueryInformationJobObject(job, 1, c.byref(info), c.sizeof(info), None):
            raise c.WinError(c.get_last_error())
        return info.active

    job = kernel.CreateJobObjectW(None, None)
    if not job:
        raise c.WinError(c.get_last_error())
    process = thread = None
    command = [str(exe), "--check", str(out / "scenario")]
    if exe.name.lower() != "organizer45.exe":
        command[1] = "--icon-collections-check"
    if arguments is not None:
        command = [str(exe), *arguments]
    working_directory = (cwd or out).resolve(strict=True)
    report = {"command": command, "cwd": str(working_directory), "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(), "hard_timeout_seconds": timeout}
    try:
        limits = Extended()
        limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not kernel.SetInformationJobObject(job, 9, c.byref(limits), c.sizeof(limits)):
            raise c.WinError(c.get_last_error())
        before_fg, before_desktop = user.GetForegroundWindow(), desktop()
        with (out / "stdout.txt").open("wb") as stdout, (out / "stderr.txt").open("wb") as stderr, open(os.devnull, "rb") as stdin:
            startup = subprocess.STARTUPINFO()
            startup.dwFlags = subprocess.STARTF_USESTDHANDLES | subprocess.STARTF_USESHOWWINDOW
            startup.wShowWindow = 0
            startup.hStdInput, startup.hStdOutput, startup.hStdError = [msvcrt.get_osfhandle(stream.fileno()) for stream in (stdin, stdout, stderr)]
            for handle in (startup.hStdInput, startup.hStdOutput, startup.hStdError):
                os.set_handle_inheritable(handle, True)
            process, thread, pid, tid = _winapi.CreateProcess(str(exe), subprocess.list2cmdline(command), None, None, True, 0x4 | 0x08000000, env or os.environ.copy(), str(working_directory), startup)
            if not kernel.AssignProcessToJobObject(job, w.HANDLE(process)):
                _winapi.TerminateProcess(process, 1)
                raise c.WinError(c.get_last_error())
            if kernel.ResumeThread(w.HANDLE(thread)) == 0xFFFFFFFF:
                raise c.WinError(c.get_last_error())
            _winapi.CloseHandle(thread)
            thread = None
            deadline = time.monotonic() + timeout
            while _winapi.WaitForSingleObject(process, 100) == 258 and time.monotonic() < deadline:
                pass
            timed_out = _winapi.WaitForSingleObject(process, 0) == 258
            report.update(pid=pid, timed_out=timed_out)
            if timed_out:
                kernel.TerminateJobObject(job, 124)
            cleanup_deadline = time.monotonic() + 5
            while active(job) and time.monotonic() < cleanup_deadline:
                time.sleep(0.05)
            after_fg, after_desktop = user.GetForegroundWindow(), desktop()
            report.update(exit_code=_winapi.GetExitCodeProcess(process), job_active_before_cleanup=active(job), natural_exit=not timed_out and active(job) == 0,
                          foreground_before=before_fg, foreground_after=after_fg, input_desktop_before=before_desktop, input_desktop_after=after_desktop,
                          foreground_preserved=after_fg == before_fg, input_desktop_preserved=after_desktop == before_desktop)
            if active(job):
                kernel.TerminateJobObject(job, 125)
            final_deadline = time.monotonic() + 5
            while active(job) and time.monotonic() < final_deadline:
                time.sleep(0.05)
            report["job_active_after_cleanup"] = active(job)
        result = out / "scenario/result.json"
        report["checks"] = json.loads(result.read_text("utf-8")) if result.exists() else None
        checks = report["checks"] or {}
        groups = [checks.get("desktop", {}), checks.get("native", {}), checks.get("migration", {})]
        report["checks_match_contract"] = (checks.get("status") == "passed" and checks.get("regression39_count") == 50
            and all(isinstance(g.get("checks"), list) and len(g["checks"]) == g.get("count") and len(set(g["checks"])) == g["count"] for g in groups)
            and groups[0].get("count") == 22 and groups[1].get("count") == 54 and groups[2].get("count") == 3
            and groups[0].get("third_party_bytes_preserved") is True
            and groups[1].get("sc_close_default_processed") is True)
        report["passed"] = report["exit_code"] == 0 and report["natural_exit"] and report["job_active_after_cleanup"] == 0 and report["foreground_preserved"] and report["input_desktop_preserved"] and (arguments is not None or report["checks_match_contract"])
        return report
    except BaseException as error:
        report.update(passed=False, error=str(error))
        raise
    finally:
        if process is not None:
            if active(job):
                kernel.TerminateJobObject(job, 126)
            _winapi.CloseHandle(process)
        if thread is not None:
            _winapi.CloseHandle(thread)
        kernel.CloseHandle(job)
        (out / "runner.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--timeout", type=int, choices=range(15, 121), default=90)
    args = parser.parse_args()
    result = run(args.exe, args.out, args.timeout)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    raise SystemExit(0 if result["passed"] else 1)
