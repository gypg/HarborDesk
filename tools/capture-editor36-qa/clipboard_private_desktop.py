"""Run clipboard QA in a fresh, noninteractive station and desktop."""
from __future__ import annotations

import ctypes as c
from ctypes import wintypes as w
import json
import os
import subprocess
import sys
import time
import uuid


WAIT_OBJECT_0 = 0
WAIT_TIMEOUT = 0x00000102
WAIT_FAILED = 0xFFFFFFFF
ERROR_BROKEN_PIPE = 109
ERROR_NO_DATA = 232
CHILD_TIMEOUT_MS = 120_000
REAP_TIMEOUT_MS = 5_000
PIPE_DRAIN_TIMEOUT_SEC = 5.0
PIPE_POLL_SEC = 0.025
MAX_CHILD_OUTPUT_BYTES = 1_048_576


class StartupInfo(c.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
        ("title", w.LPWSTR), ("x", w.DWORD), ("y", w.DWORD),
        ("cx", w.DWORD), ("cy", w.DWORD), ("xchars", w.DWORD),
        ("ychars", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
        ("show", w.WORD), ("reserved2_size", w.WORD),
        ("reserved2", c.c_void_p), ("stdin", w.HANDLE),
        ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class ProcessInfo(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class SecurityAttributes(c.Structure):
    _fields_ = [("length", w.DWORD), ("descriptor", c.c_void_p), ("inherit", w.BOOL)]


class UserObjectFlags(c.Structure):
    _fields_ = [("inherit", w.BOOL), ("reserved", w.BOOL), ("flags", w.DWORD)]


class IoCounters(c.Structure):
    _fields_ = [(name, c.c_ulonglong) for name in (
        "read_operations", "write_operations", "other_operations",
        "read_bytes", "write_bytes", "other_bytes",
    )]


class BasicLimitInformation(c.Structure):
    _fields_ = [
        ("per_process_user_time", c.c_longlong), ("per_job_user_time", c.c_longlong),
        ("limit_flags", w.DWORD), ("minimum_working_set", c.c_size_t),
        ("maximum_working_set", c.c_size_t), ("active_process_limit", w.DWORD),
        ("affinity", c.c_size_t), ("priority_class", w.DWORD),
        ("scheduling_class", w.DWORD),
    ]


class ExtendedLimitInformation(c.Structure):
    _fields_ = [
        ("basic", BasicLimitInformation), ("io", IoCounters),
        ("process_memory_limit", c.c_size_t), ("job_memory_limit", c.c_size_t),
        ("peak_process_memory", c.c_size_t), ("peak_job_memory", c.c_size_t),
    ]


class BasicAccountingInformation(c.Structure):
    _fields_ = [
        ("user_time", c.c_longlong), ("kernel_time", c.c_longlong),
        ("period_user_time", c.c_longlong), ("period_kernel_time", c.c_longlong),
        ("page_faults", w.DWORD), ("total_processes", w.DWORD),
        ("active_processes", w.DWORD), ("terminated_processes", w.DWORD),
    ]


def active_job_processes(query_job, job) -> int:
    accounting = BasicAccountingInformation()
    if not query_job(job, 1, c.byref(accounting), c.sizeof(accounting), None):
        raise RuntimeError(f"QueryInformationJobObject failed: {c.get_last_error()}")
    return int(accounting.active_processes)


def require_empty_job(query_job, job) -> int:
    active = active_job_processes(query_job, job)
    if active:
        raise RuntimeError(f"forced cleanup: Job still contains {active} active process(es)")
    return active


def read_pipe_bounded(peek_named_pipe, read_file, output_read) -> bytes:
    """Drain child output without allowing an inherited writer to block forever."""
    deadline = time.monotonic() + PIPE_DRAIN_TIMEOUT_SEC
    output = bytearray()
    while True:
        if time.monotonic() >= deadline:
            raise RuntimeError("child output pipe did not reach EOF within the bounded drain timeout")
        available = w.DWORD()
        if not peek_named_pipe(output_read, None, 0, None, c.byref(available), None):
            error = c.get_last_error()
            if error in (ERROR_BROKEN_PIPE, ERROR_NO_DATA):
                return bytes(output)
            raise RuntimeError(f"PeekNamedPipe(child output) failed: {error}")
        if available.value:
            buffer = c.create_string_buffer(min(4096, available.value))
            count = w.DWORD()
            if not read_file(output_read, buffer, len(buffer), c.byref(count), None):
                error = c.get_last_error()
                if error in (ERROR_BROKEN_PIPE, ERROR_NO_DATA):
                    return bytes(output)
                raise RuntimeError(f"ReadFile(child output) failed: {error}")
            if count.value:
                output.extend(buffer.raw[:count.value])
                if len(output) > MAX_CHILD_OUTPUT_BYTES:
                    raise RuntimeError("child output exceeded the 1 MiB QA log limit")
            continue
        if time.monotonic() >= deadline:
            raise RuntimeError("child output pipe did not reach EOF within the bounded drain timeout")
        time.sleep(PIPE_POLL_SEC)


def main() -> int:
    if os.name != "nt":
        print("clipboard isolated-station check requires Windows", file=sys.stderr)
        return 2
    if len(sys.argv) < 2:
        print("usage: clipboard_private_desktop.py <capture-panel-self-check.exe>", file=sys.stderr)
        return 2

    user32 = c.WinDLL("user32", use_last_error=True)
    kernel32 = c.WinDLL("kernel32", use_last_error=True)
    create_station = user32.CreateWindowStationW
    create_station.restype = w.HANDLE
    create_station.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p]
    set_station = user32.SetProcessWindowStation
    set_station.restype = w.BOOL
    set_station.argtypes = [w.HANDLE]
    get_station = user32.GetProcessWindowStation
    get_station.restype = w.HANDLE
    get_thread_desktop = user32.GetThreadDesktop
    get_thread_desktop.restype = w.HANDLE
    get_thread_desktop.argtypes = [w.DWORD]
    get_thread_id = kernel32.GetCurrentThreadId
    get_thread_id.restype = w.DWORD
    close_station = user32.CloseWindowStation
    close_station.restype = w.BOOL
    close_station.argtypes = [w.HANDLE]
    create_desktop = user32.CreateDesktopW
    create_desktop.restype = w.HANDLE
    create_desktop.argtypes = [w.LPCWSTR, w.LPCWSTR, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p]
    close_desktop = user32.CloseDesktop
    close_desktop.restype = w.BOOL
    close_desktop.argtypes = [w.HANDLE]
    get_user_object = user32.GetUserObjectInformationW
    get_user_object.restype = w.BOOL
    get_user_object.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)]
    get_clipboard_sequence = user32.GetClipboardSequenceNumber
    get_clipboard_sequence.restype = w.DWORD
    create_process = kernel32.CreateProcessW
    create_process.restype = w.BOOL
    create_process.argtypes = [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD,
                               c.c_void_p, w.LPCWSTR, c.POINTER(StartupInfo), c.POINTER(ProcessInfo)]
    wait = kernel32.WaitForSingleObject
    wait.restype = w.DWORD
    wait.argtypes = [w.HANDLE, w.DWORD]
    terminate = kernel32.TerminateProcess
    terminate.restype = w.BOOL
    terminate.argtypes = [w.HANDLE, w.UINT]
    exit_code = kernel32.GetExitCodeProcess
    exit_code.restype = w.BOOL
    exit_code.argtypes = [w.HANDLE, c.POINTER(w.DWORD)]
    close_handle = kernel32.CloseHandle
    close_handle.restype = w.BOOL
    close_handle.argtypes = [w.HANDLE]
    create_pipe = kernel32.CreatePipe
    create_pipe.restype = w.BOOL
    create_pipe.argtypes = [c.POINTER(w.HANDLE), c.POINTER(w.HANDLE), c.POINTER(SecurityAttributes), w.DWORD]
    set_handle_information = kernel32.SetHandleInformation
    set_handle_information.restype = w.BOOL
    set_handle_information.argtypes = [w.HANDLE, w.DWORD, w.DWORD]
    read_file = kernel32.ReadFile
    read_file.restype = w.BOOL
    read_file.argtypes = [w.HANDLE, c.c_void_p, w.DWORD, c.POINTER(w.DWORD), c.c_void_p]
    peek_named_pipe = kernel32.PeekNamedPipe
    peek_named_pipe.restype = w.BOOL
    peek_named_pipe.argtypes = [
        w.HANDLE, c.c_void_p, w.DWORD, c.POINTER(w.DWORD), c.POINTER(w.DWORD), c.POINTER(w.DWORD)
    ]
    create_job = kernel32.CreateJobObjectW
    create_job.restype = w.HANDLE
    create_job.argtypes = [c.c_void_p, w.LPCWSTR]
    set_job_info = kernel32.SetInformationJobObject
    set_job_info.restype = w.BOOL
    set_job_info.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]
    query_job = kernel32.QueryInformationJobObject
    query_job.restype = w.BOOL
    query_job.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)]
    assign_job = kernel32.AssignProcessToJobObject
    assign_job.restype = w.BOOL
    assign_job.argtypes = [w.HANDLE, w.HANDLE]
    resume_thread = kernel32.ResumeThread
    resume_thread.restype = w.DWORD
    resume_thread.argtypes = [w.HANDLE]
    terminate_job = kernel32.TerminateJobObject
    terminate_job.restype = w.BOOL
    terminate_job.argtypes = [w.HANDLE, w.UINT]

    token = uuid.uuid4().hex
    station_name = "HarborCaptureQAStation-" + token
    desktop_name = "HarborCaptureQA-" + token
    host_clipboard_before = get_clipboard_sequence()
    # WINSTA_ALL_ACCESS; the newly-created station is noninteractive by default.
    station = create_station(station_name, 1, 0x000F037F, None)  # CWF_CREATE_ONLY
    if not station:
        print(f"CreateWindowStationW failed: {c.get_last_error()}", file=sys.stderr)
        return 1
    original_station = get_station()
    original_desktop = get_thread_desktop(get_thread_id())
    desktop = None
    job = None
    process = ProcessInfo()
    output_read = None
    output_write = None
    switched = False
    process_in_job = False
    forced_cleanup = False
    active_before_close = None
    job_closed = False
    desktop_closed = False
    station_closed = False
    pipe_eof = False
    child_exit = None
    natural_exit = False
    result = 1
    try:
        if not original_station or not original_desktop:
            raise RuntimeError("original process station/thread desktop handle is null")
        if not set_station(station):
            raise RuntimeError(f"SetProcessWindowStation failed: {c.get_last_error()}")
        switched = True

        # Assert the new station is not visible before constructing its desktop.
        flags = UserObjectFlags()
        needed = w.DWORD()
        if not get_user_object(station, 1, c.byref(flags), c.sizeof(flags), c.byref(needed)):
            raise RuntimeError(f"GetUserObjectInformationW(UOI_FLAGS) failed: {c.get_last_error()}")
        if flags.flags & 0x0001:
            raise RuntimeError("new Window Station is marked WSF_VISIBLE")

        # DESKTOP_READOBJECTS | CREATEWINDOW | WRITEOBJECTS; never switch to it.
        desktop = create_desktop(desktop_name, None, None, 0, 0x0001 | 0x0002 | 0x0080, None)
        if not desktop:
            raise RuntimeError(f"CreateDesktopW failed: {c.get_last_error()}")

        # Restore this runner to its original station before launching the child.
        if not set_station(original_station) or get_station() != original_station:
            raise RuntimeError(f"SetProcessWindowStation(restore) failed: {c.get_last_error()}")
        switched = False

        job = create_job(None, None)
        if not job:
            raise RuntimeError(f"CreateJobObjectW failed: {c.get_last_error()}")
        limits = ExtendedLimitInformation()
        limits.basic.limit_flags = 0x00002000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not set_job_info(job, 9, c.byref(limits), c.sizeof(limits)):
            raise RuntimeError(f"SetInformationJobObject failed: {c.get_last_error()}")

        output_read = w.HANDLE()
        output_write = w.HANDLE()
        security = SecurityAttributes(c.sizeof(SecurityAttributes), None, True)
        if not create_pipe(c.byref(output_read), c.byref(output_write), c.byref(security), 0):
            raise RuntimeError(f"CreatePipe failed: {c.get_last_error()}")
        if not set_handle_information(output_read, 1, 0):
            raise RuntimeError(f"SetHandleInformation failed: {c.get_last_error()}")

        startup = StartupInfo()
        startup.cb = c.sizeof(startup)
        desktop_path = c.create_unicode_buffer(station_name + "\\" + desktop_name)
        startup.desktop = c.cast(desktop_path, w.LPWSTR)
        startup.flags = 1 | 0x100  # STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES
        startup.show = 0
        startup.stdin = output_write  # the child does not read stdin
        startup.stdout = output_write
        startup.stderr = output_write
        env = dict(os.environ)
        env["HARBOR_CAPTURE_TEST_STATION"] = station_name
        env["HARBOR_CAPTURE_TEST_DESKTOP"] = desktop_name
        env_block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k, v in sorted(env.items())) + "\0\0")
        executable = os.path.abspath(sys.argv[1])
        if not os.path.isfile(executable):
            raise RuntimeError(f"self-check executable not found: {executable}")
        command = c.create_unicode_buffer(
            subprocess.list2cmdline([executable, "--clipboard-isolated", *sys.argv[2:]])
        )
        # Start suspended so it cannot call clipboard APIs until it is job-bound.
        create_flags = 0x08000000 | 0x00000400 | 0x00000004
        if not create_process(executable, command, None, None, True, create_flags,
                              env_block, os.getcwd(), c.byref(startup), c.byref(process)):
            raise RuntimeError(f"CreateProcessW({station_name}\\{desktop_name}) failed: {c.get_last_error()}")
        if not assign_job(job, process.process):
            raise RuntimeError(f"AssignProcessToJobObject failed: {c.get_last_error()}")
        process_in_job = True
        if resume_thread(process.thread) == 0xFFFFFFFF:
            raise RuntimeError(f"ResumeThread failed: {c.get_last_error()}")
        if not close_handle(output_write):
            raise RuntimeError(f"CloseHandle(child pipe writer) failed: {c.get_last_error()}")
        output_write = None
        if not close_handle(process.thread):
            raise RuntimeError(f"CloseHandle(child thread) failed: {c.get_last_error()}")
        process.thread = None
        wait_result = wait(process.process, CHILD_TIMEOUT_MS)
        if wait_result == WAIT_TIMEOUT:
            forced_cleanup = True
            termination_error = None
            terminated = False
            if process_in_job and job:
                if terminate_job(job, 0x102):
                    terminated = True
                else:
                    termination_error = f"TerminateJobObject failed: {c.get_last_error()}"
            if not terminated:
                if terminate(process.process, 0x102):
                    terminated = True
                else:
                    process_error = f"TerminateProcess failed: {c.get_last_error()}"
                    termination_error = (
                        f"{termination_error}; {process_error}"
                        if termination_error
                        else process_error
                    )
            reap_result = wait(process.process, REAP_TIMEOUT_MS)
            if reap_result != WAIT_OBJECT_0:
                reap_error = (
                    f"bounded child reap failed/result=0x{reap_result:08X}"
                    if reap_result != WAIT_FAILED
                    else f"bounded child reap wait failed: {c.get_last_error()}"
                )
                if termination_error:
                    reap_error = f"{termination_error}; {reap_error}"
                raise RuntimeError(reap_error)
            if termination_error:
                raise RuntimeError(termination_error)
            raise RuntimeError(f"clipboard child timed out after {CHILD_TIMEOUT_MS}ms")
        if wait_result == WAIT_FAILED:
            raise RuntimeError(f"WaitForSingleObject(child) failed: {c.get_last_error()}")
        if wait_result != WAIT_OBJECT_0:
            raise RuntimeError(f"clipboard child wait returned 0x{wait_result:08X}")
        code = w.DWORD()
        if not exit_code(process.process, c.byref(code)):
            raise RuntimeError(f"GetExitCodeProcess failed: {c.get_last_error()}")
        child_exit = int(code.value)
        # A signaled direct child does not prove its descendants exited. Check
        # accounting before closing the kill-on-close Job; otherwise closure can
        # conceal a forced kill behind the child's exit=0.
        if job:
            active_before_close = active_job_processes(query_job, job)
            if active_before_close:
                forced_cleanup = True
            require_empty_job(query_job, job)
            if not close_handle(job):
                raise RuntimeError(f"CloseHandle(job before pipe drain) failed: {c.get_last_error()}")
            job = None
            job_closed = True
            process_in_job = False
        output = read_pipe_bounded(peek_named_pipe, read_file, output_read)
        pipe_eof = True
        if output:
            sys.stdout.buffer.write(output)
        print(f"clipboard-isolated-station exit={code.value}")
        result = int(code.value)
    except Exception as error:
        print(f"clipboard isolated-station check failed: {error}", file=sys.stderr)
        result = 1
    finally:
        # Reap the job-owned child before releasing its desktop and station.
        if process.process:
            process_wait = wait(process.process, 0)
            process_wait_error = None
            if process_wait == WAIT_TIMEOUT:
                forced_cleanup = True
                terminate_ok = False
                if process_in_job and job:
                    terminate_ok = bool(terminate_job(job, 0x102))
                    if not terminate_ok:
                        process_wait_error = f"TerminateJobObject failed: {c.get_last_error()}"
                if not terminate_ok:
                    terminate_ok = bool(terminate(process.process, 0x102))
                    if not terminate_ok:
                        error = f"TerminateProcess failed: {c.get_last_error()}"
                        process_wait_error = f"{process_wait_error}; {error}" if process_wait_error else error
                if not terminate_ok:
                    process_wait = WAIT_FAILED
                else:
                    process_wait = wait(process.process, REAP_TIMEOUT_MS)
            if process_wait == WAIT_FAILED:
                detail = process_wait_error or f"bounded child reap wait failed: {c.get_last_error()}"
                print(detail, file=sys.stderr)
                result = 1
            elif process_wait != WAIT_OBJECT_0:
                print(
                    f"bounded child reap timed out/result=0x{process_wait:08X}",
                    file=sys.stderr,
                )
                result = 1
            if not close_handle(process.process):
                print(f"CloseHandle(child process) failed: {c.get_last_error()}", file=sys.stderr)
                result = 1
        for label, handle in (
            ("child thread", process.thread), ("pipe reader", output_read), ("pipe writer", output_write)
        ):
            if handle and not close_handle(handle):
                print(f"CloseHandle({label}) failed: {c.get_last_error()}", file=sys.stderr)
                result = 1
        station_restored = get_station() == original_station
        if switched and set_station(original_station) and get_station() == original_station:
            switched = False
            station_restored = True
        if switched:
            print(f"SetProcessWindowStation(restore) failed: {c.get_last_error()}", file=sys.stderr)
            result = 1
        if job:
            try:
                active = active_job_processes(query_job, job)
                if active:
                    forced_cleanup = True
                    print(f"forced cleanup: Job active processes={active}", file=sys.stderr)
                    result = 1
                    if not terminate_job(job, 0x102):
                        print(f"TerminateJobObject(cleanup) failed: {c.get_last_error()}", file=sys.stderr)
                    deadline = time.monotonic() + REAP_TIMEOUT_MS / 1000
                    while active and time.monotonic() < deadline:
                        time.sleep(PIPE_POLL_SEC)
                        active = active_job_processes(query_job, job)
                    if active:
                        print(f"bounded Job reap failed: {active} process(es) remain", file=sys.stderr)
                if active_before_close is None:
                    active_before_close = active
            except Exception as error:
                print(f"Job cleanup verification failed: {error}", file=sys.stderr)
                forced_cleanup = True
                result = 1
            job_closed = bool(close_handle(job))
            if not job_closed:
                print(f"CloseHandle(job) failed: {c.get_last_error()}", file=sys.stderr)
                result = 1
            else:
                job = None
        if desktop:
            desktop_closed = bool(close_desktop(desktop))
            if not desktop_closed:
                print(f"CloseDesktop failed: {c.get_last_error()}", file=sys.stderr)
                result = 1
        if station_restored:
            station_closed = bool(close_station(station))
            if not station_closed:
                print(f"CloseWindowStation failed: {c.get_last_error()}", file=sys.stderr)
                result = 1
        thread_desktop_restored = get_thread_desktop(get_thread_id()) == original_desktop
        if not station_restored or not thread_desktop_restored:
            print("runner station/thread desktop restoration check failed", file=sys.stderr)
            result = 1
        host_clipboard_after = None
        if station_restored and get_station() == original_station:
            host_clipboard_after = get_clipboard_sequence()
            print(
                "host_clipboard_sequence_before={} after={}".format(
                    host_clipboard_before, host_clipboard_after
                )
            )
        else:
            print(f"host_clipboard_sequence_before={host_clipboard_before} after=unavailable")
        natural_exit = (
            result == 0 and child_exit == 0 and not forced_cleanup
            and active_before_close == 0 and job_closed and desktop_closed and station_closed
            and station_restored and thread_desktop_restored and pipe_eof
        )
        if not natural_exit:
            result = 1
        print(json.dumps({
            "qa": "clipboard-station37", "station": station_name, "desktop": desktop_name,
            "child_exit": child_exit, "runner_exit": result, "natural_exit": natural_exit,
            "forced_cleanup": forced_cleanup, "job_active_before_close": active_before_close,
            "job_closed": job_closed, "job_handle": 0 if job is None else "unclosed",
            "station_closed": station_closed, "desktop_closed": desktop_closed,
            "station_restored": station_restored, "thread_desktop_restored": thread_desktop_restored,
            "pipe_eof": pipe_eof, "host_clipboard_sequence_before": host_clipboard_before,
            "host_clipboard_sequence_after": host_clipboard_after,
        }, sort_keys=True))
    return result


if __name__ == "__main__":
    raise SystemExit(main())
