"""沿用 Euclid 副本与构建目录，补记输入桌面、Job 清空和自然退出证据。"""
from pathlib import Path
import argparse
import ctypes as c
from datetime import datetime
from ctypes import wintypes as w
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid


def counts(text):
    rows = re.findall(r"test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out", text)
    return dict(zip(("passed", "failed", "ignored", "measured", "filtered_out"),
                    (sum(int(row[i]) for row in rows) for i in range(5))))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--label", required=True)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--probe-after", type=float, default=8)
    parser.add_argument("--known-hang-seconds", type=float, default=0,
                        help="取得已知 IME 销毁等待栈后额外观察的秒数；0 为等到总限时")
    parser.add_argument("--register", action="store_true")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    assert re.fullmatch(r"[a-z0-9][a-z0-9-]{0,79}", args.label)
    assert 0 < args.probe_after < args.timeout
    root = args.root.resolve(strict=True)
    source = root / "source"
    output = root / args.label
    output.mkdir(exist_ok=False)
    sys.path.insert(0, str(source / "tools"))
    from performance_panel_smoke import profile_environment
    from p1_window_smoke import Startup, Proc, create, close, launch, release, wait, exitcode, bind, U
    from owned_diagnostics import inspect_job, query_job

    k = c.WinDLL("kernel32", use_last_error=True)
    handle = c.c_void_p
    create_job = bind(k, "CreateJobObjectW", handle, handle, w.LPCWSTR)
    set_job = bind(k, "SetInformationJobObject", w.BOOL, handle, c.c_int, handle, w.DWORD)
    assign_job = bind(k, "AssignProcessToJobObject", w.BOOL, handle, handle)
    resume = bind(k, "ResumeThread", w.DWORD, handle)
    kill_job = bind(k, "TerminateJobObject", w.BOOL, handle, w.UINT)
    foreground = bind(U, "GetForegroundWindow", handle)
    job = create_job(None, None)
    assert job, c.get_last_error()
    limits = c.create_string_buffer(144)
    c.c_uint32.from_buffer(limits, 16).value = 0x2000  # KILL_ON_JOB_CLOSE
    assert set_job(job, 9, limits, len(limits)), c.get_last_error()
    name = "HarborAlmanacQA-" + uuid.uuid4().hex
    desktop = create(name, None, None, 0, 0x10000000, None)
    assert desktop, c.get_last_error()
    open_input = bind(U, "OpenInputDesktop", handle, w.DWORD, w.BOOL, w.DWORD)
    object_info = bind(U, "GetUserObjectInformationW", w.BOOL, handle, c.c_int, handle, w.DWORD, c.POINTER(w.DWORD))

    def input_name():
        input_handle = open_input(0, False, 1)
        assert input_handle, c.get_last_error()
        try:
            value = c.create_unicode_buffer(512)
            needed = w.DWORD()
            assert object_info(input_handle, 2, value, c.sizeof(value), c.byref(needed)), c.get_last_error()
            return value.value
        finally:
            assert close(input_handle), c.get_last_error()

    input_before = input_name()
    before = foreground()
    window_pid = bind(U, "GetWindowThreadProcessId", w.DWORD, handle, c.POINTER(w.DWORD))

    def foreground_owner(hwnd):
        pid = w.DWORD()
        window_pid(hwnd, c.byref(pid))
        return int(pid.value)

    before_pid = foreground_owner(before)
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    assert command
    executable = Path(command[0]).resolve(strict=True)
    lock = source / "Cargo.lock"
    sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    lock_before = sha(lock)
    receipt = {"command": [str(executable), *command[1:]], "desktop": "owned_never_activated",
               "registered": args.register, "jobs": 2, "rust_test_threads": 2,
               "timeout_seconds": args.timeout, "diagnostics": [],
               "started_local": datetime.now().astimezone().isoformat(),
               "desktop_name": name, "input_desktop_before": input_before,
               "runner_sha256": sha(Path(__file__)), "cwd": str(source), "foreground_before": before,
               "foreground_pid_before": before_pid}
    proc = Proc()
    started = time.monotonic()
    timed_out = False
    try:
        with tempfile.TemporaryDirectory(prefix="harbor-almanac-tab-") as temp:
            env = dict(os.environ, **profile_environment(Path(temp)), CARGO_BUILD_JOBS="2",
                       CARGO_TARGET_DIR=str(root / "target"), RUST_TEST_THREADS="2", RUST_BACKTRACE="1")
            receipt["isolated_profile_path"] = temp
            receipt["environment"] = {key: env[key] for key in (
                "LOCALAPPDATA", "APPDATA", "PROGRAMDATA", "TEMP", "TMP", "CARGO_BUILD_JOBS",
                "CARGO_TARGET_DIR", "RUST_TEST_THREADS", "RUST_BACKTRACE")}
            env.pop("HARBOR_ALMANAC_QA_DESKTOP", None)
            if args.register:
                env["HARBOR_ALMANAC_QA_DESKTOP"] = name
            block = c.create_unicode_buffer("\0".join(f"{key}={value}" for key, value in sorted(env.items(), key=lambda item: item[0].upper())) + "\0\0")
            with open(os.devnull, "rb") as stdin, (output / "stdout.log").open("xb") as stdout, (output / "stderr.log").open("xb") as stderr:
                import msvcrt
                handles = [msvcrt.get_osfhandle(f.fileno()) for f in (stdin, stdout, stderr)]
                inherited = [os.get_handle_inheritable(h) for h in handles]
                try:
                    for h in handles:
                        os.set_handle_inheritable(h, True)
                    startup = Startup()
                    startup.cb, startup.lpDesktop = c.sizeof(startup), name
                    startup.dwFlags, startup.wShowWindow = 0x101, 0
                    startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
                    cmd = c.create_unicode_buffer(subprocess.list2cmdline([str(executable), *command[1:]]))
                    assert launch(str(executable), cmd, None, None, True, 0x08000404,
                                  block, str(source), c.byref(startup), c.byref(proc)), c.get_last_error()
                    assert assign_job(job, proc.hProcess), c.get_last_error()
                    receipt["cargo_or_command_pid"] = int(proc.pid)
                    assert resume(proc.hThread) != 0xFFFFFFFF, c.get_last_error()
                finally:
                    for h, old in zip(handles, inherited):
                        os.set_handle_inheritable(h, old)
                diagnosed = False
                known_hang_at = None
                next_probe_at = args.probe_after
                probes = 0
                while wait(proc.hProcess, 250) == 258:
                    elapsed = time.monotonic() - started
                    if not diagnosed and elapsed >= next_probe_at:
                        details = inspect_job(job, root)
                        next_probe_at = elapsed + 8
                        if details:
                            receipt["diagnostics"].append(details)
                            probes += 1
                            with (output / f"diagnostics-{probes}.json").open("x", encoding="utf-8") as stream:
                                json.dump(details, stream, ensure_ascii=False, indent=2)
                            if any("CtfImmLastEnabledWndDestroy" in frame.get("symbol", "")
                                   for item in details for thread in item.get("threads", [])
                                   if isinstance(thread.get("stack"), list)
                                   for frame in thread["stack"]):
                                known_hang_at = elapsed
                                diagnosed = True
                    observed_hang = (args.known_hang_seconds > 0 and known_hang_at is not None
                                     and elapsed - known_hang_at >= args.known_hang_seconds)
                    if elapsed >= args.timeout or observed_hang:
                        timed_out = True
                        receipt["termination_reason"] = "observed_known_ime_wait" if observed_hang else "total_timeout"
                        assert kill_job(job, 0xE0000001), c.get_last_error()
                        assert wait(proc.hProcess, 5000) == 0
                        break
                code = w.DWORD()
                assert exitcode(proc.hProcess, c.byref(code))
                receipt["exit_code"] = int(code.value)
            receipt["profile_removed"] = True
        receipt["profile_removed"] = not Path(receipt["isolated_profile_path"]).exists()
    finally:
        if proc.hProcess and wait(proc.hProcess, 0) == 258:
            kill_job(job, 0xE0000002)
            wait(proc.hProcess, 5000)
        if proc.hThread:
            release(proc.hThread)
        if proc.hProcess:
            release(proc.hProcess)
        process_list = c.create_string_buffer(8 + 8 * 1024)
        assert query_job(job, 3, process_list, len(process_list), None), c.get_last_error()
        active_count = c.c_uint32.from_buffer(process_list, 4).value
        assert active_count <= 1024
        receipt["job_active_pids_before_close"] = list((c.c_size_t * active_count).from_buffer(process_list, 8))
        receipt["natural_exit"] = not timed_out and not receipt["job_active_pids_before_close"]
        release(job)  # Also closes any surviving child owned by this run.
        receipt["desktop_handle_closed"] = bool(close(desktop))
    text = (output / "stdout.log").read_text("utf-8-sig", errors="replace")
    receipt.update(counts(text), timed_out=timed_out,
                   elapsed_seconds=round(time.monotonic() - started, 3),
                   foreground_unchanged=foreground() == before,
                   lock_unchanged=sha(lock) == lock_before)
    receipt["test_command_passed"] = receipt["exit_code"] == 0 and not timed_out
    receipt["foreground_after"] = foreground()
    receipt["foreground_pid_after"] = foreground_owner(receipt["foreground_after"])
    receipt["input_desktop_after"] = input_name()
    receipt["input_desktop_unchanged"] = receipt["input_desktop_after"] == input_before
    receipt["finished_local"] = datetime.now().astimezone().isoformat()
    receipt["stdout_sha256"] = sha(output / "stdout.log")
    receipt["stderr_sha256"] = sha(output / "stderr.log")
    receipt["observed_test_lines"] = {
        status: len(re.findall(r"^test .+ \.\.\. " + status + r"(?:[,\s]|$)", text, re.MULTILINE))
        for status in ("ok", "FAILED", "ignored")}
    receipt["passed_run"] = (receipt["exit_code"] == 0 and not timed_out
                             and receipt["foreground_unchanged"] and receipt["lock_unchanged"]
                             and receipt["desktop_handle_closed"] and receipt["profile_removed"]
                             and receipt["input_desktop_unchanged"] and receipt["natural_exit"])
    with (output / "report.json").open("x", encoding="utf-8") as stream:
        json.dump(receipt, stream, ensure_ascii=False, indent=2)
    print(json.dumps({key: value for key, value in receipt.items() if key != "diagnostics"}, ensure_ascii=False))
    return 0 if receipt["passed_run"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
