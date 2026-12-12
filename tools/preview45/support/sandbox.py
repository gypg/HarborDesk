"""Vendored private-desktop support extracted from icon32 QA; see provenance.json."""
from __future__ import annotations
import ctypes as c
import hashlib
import msvcrt
import os
from pathlib import Path
import subprocess
import time
import uuid
from ctypes import wintypes as w
from p1_window_smoke import (CB,K,Proc,Startup,U,bind,close,create,enum,exitcode,getclass,getpid,launch,release,send,terminate,wait)
TEST_DESKTOP_ENV = "HARBOR_CAPTURE_TEST_DESKTOP"
GET_CHILD = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
VISIBLE = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
IS_WINDOW = bind(U, "IsWindow", w.BOOL, w.HWND)
IS_CHILD = bind(U, "IsChild", w.BOOL, w.HWND, w.HWND)
GET_RECT = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
GET_CLIENT = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
MAP_POINTS = bind(U, "MapWindowPoints", c.c_int, w.HWND, w.HWND, c.POINTER(w.POINT), w.UINT)
GET_ID = bind(U, "GetDlgCtrlID", c.c_int, w.HWND)
GET_NEXT_TAB = bind(U, "GetNextDlgTabItem", w.HWND, w.HWND, w.HWND, w.BOOL)
GET_MENU = bind(U, "GetMenu", w.HMENU, w.HWND)
GET_SUBMENU = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
MENU_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
MENU_TEXT = bind(U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT)
MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
POST = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
SET_DESKTOP = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
PEEK = bind(U, "PeekMessageW", w.BOOL, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT, w.UINT)
ATTACH_INPUT = bind(U, "AttachThreadInput", w.BOOL, w.DWORD, w.DWORD, w.BOOL)
GET_KEY_STATE = bind(U, "GetKeyboardState", w.BOOL, c.c_void_p)
SET_KEY_STATE = bind(U, "SetKeyboardState", w.BOOL, c.c_void_p)
FOREGROUND = bind(U, "GetForegroundWindow", w.HWND)
CURRENT_THREAD = bind(K, "GetCurrentThreadId", w.DWORD)
OPEN_PROCESS = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
PROCESS_IMAGE = bind(K, "QueryFullProcessImageNameW", w.BOOL, w.HANDLE, w.DWORD,
                     w.LPWSTR, c.POINTER(w.DWORD))
CREATE_JOB = bind(K, "CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR)
SET_JOB = bind(K, "SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD)
QUERY_JOB = bind(K, "QueryInformationJobObject", w.BOOL, w.HANDLE, c.c_int,
                 c.c_void_p, w.DWORD, c.c_void_p)
ASSIGN_JOB = bind(K, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
RESUME = bind(K, "ResumeThread", w.DWORD, w.HANDLE)


class JobLimits(c.Structure):
    _fields_ = [
        ("process_time", c.c_int64), ("job_time", c.c_int64), ("flags", w.DWORD),
        ("min_working", c.c_size_t), ("max_working", c.c_size_t), ("active_limit", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class ExtendedJobLimits(c.Structure):
    _fields_ = [("basic", JobLimits), ("io", c.c_uint64 * 6),
                ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
                ("peak_process_memory", c.c_size_t), ("peak_job_memory", c.c_size_t)]


class JobAccounting(c.Structure):
    _fields_ = [("times", c.c_int64 * 4), ("page_faults", w.DWORD),
                ("total", w.DWORD), ("active", w.DWORD), ("terminated", w.DWORD)]


class Failure(AssertionError):
    """Stable path-free report reason, constructed only by this harness."""

    def __init__(self, reason, *, details=None):
        super().__init__(reason)
        self.details = details


def require(value, reason):
    if not value:
        raise Failure(reason)


def wait_for(predicate, reason, timeout=8.0):
    deadline = time.monotonic() + timeout
    while True:
        result = predicate()
        if result:
            return result
        remaining = deadline - time.monotonic()
        require(remaining > 0, reason)
        time.sleep(min(0.025, remaining))


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def message(hwnd, msg, wp=0, lp=0):
    result = c.c_size_t()
    require(send(hwnd, msg, wp, lp, 2, 2000, c.byref(result)), "owned_window_message_timeout")
    return c.c_ssize_t(result.value).value


def text(hwnd):
    length = message(hwnd, WM_GETTEXTLENGTH)
    require(0 <= length <= 4096, "control_text_length_invalid")
    buffer = c.create_unicode_buffer(length + 1)
    message(hwnd, WM_GETTEXT, len(buffer), c.addressof(buffer))
    return buffer.value


def class_name(hwnd):
    buffer = c.create_unicode_buffer(180)
    require(getclass(hwnd, buffer, len(buffer)), "window_class_unavailable")
    return buffer.value


def pid(hwnd):
    value = w.DWORD()
    require(getpid(hwnd, c.byref(value)) and value.value, "window_pid_unavailable")
    return value.value


def profile_environment(local):
    local = Path(local).resolve()
    directories = {"LOCALAPPDATA": local, "APPDATA": local / "roaming",
                   "PROGRAMDATA": local / "common", "TEMP": local / "temp", "TMP": local / "temp"}
    for directory in directories.values():
        directory.mkdir(parents=True, exist_ok=True)
    return {name: str(directory) for name, directory in directories.items()}


def environment_block(overrides):
    # Windows environment keys are case-insensitive; never leave a second
    # differently-cased LOCALAPPDATA which could defeat profile isolation.
    environment = {key.upper(): value for key, value in os.environ.items()}
    for key, value in overrides.items():
        require(isinstance(key, str) and isinstance(value, str)
                and bool(key) and "=" not in key and "\0" not in key + value,
                "invalid_environment_override")
        environment[key.upper()] = value
    data = "\0".join(f"{key}={value}" for key, value in sorted(environment.items())) + "\0\0"
    return c.create_unicode_buffer(data)


class PrivateDesktop:
    """Own every process before it runs, including child panels without HWNDs."""

    def __enter__(self):
        self.name = "HarborCaptureQA-" + uuid.uuid4().hex
        self.desktop = create(self.name, None, None, 0, 0x10000000, None)
        require(self.desktop, "private_desktop_create_failed")
        self.processes = []
        self.job = CREATE_JOB(None, None)
        try:
            require(self.job, "private_job_create_failed")
            limits = ExtendedJobLimits()
            limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            require(SET_JOB(self.job, 9, c.byref(limits), c.sizeof(limits)), "private_job_limit_failed")
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *_):
        if self.job:
            release(self.job)  # scoped cleanup after errors; never counted as a normal close
        for proc in self.processes:
            if proc.hProcess:
                wait(proc.hProcess, 5000)
                release(proc.hProcess)
            if proc.hThread:
                release(proc.hThread)
        close(self.desktop)

    def active_processes(self):
        info = JobAccounting()
        require(QUERY_JOB(self.job, 1, c.byref(info), c.sizeof(info), None), "job_query_failed")
        return info.active

    def windows(self, cls=None, process_id=None, *, visible_only=False):
        result = []

        @CB
        def visit(hwnd, _):
            name, owner = c.create_unicode_buffer(180), w.DWORD()
            if ((cls is None or (getclass(hwnd, name, len(name)) and name.value == cls))
                    and (process_id is None or (getpid(hwnd, c.byref(owner)) and owner.value == process_id))
                    and (not visible_only or VISIBLE(hwnd))):
                result.append(hwnd)
            return True

        c.set_last_error(0)
        enumerated = enum(self.desktop, visit, 0)
        # A newly created desktop with zero HWNDs returns FALSE / ERROR_SUCCESS.
        require(enumerated or c.get_last_error() == 0, "private_window_enumeration_failed")
        return result

    def spawn(self, exe, args, environment, *, streams=None):
        proc, startup = Proc(), Startup()
        startup.cb, startup.lpDesktop = c.sizeof(startup), self.name
        handles, inherited = [], []
        if streams is not None:
            handles = [msvcrt.get_osfhandle(stream.fileno()) for stream in streams]
            inherited = [os.get_handle_inheritable(handle) for handle in handles]
            startup.dwFlags = 0x100  # USESTDHANDLES; do not mask a visible self-check bug
            startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *map(str, args)]))
        block = environment_block(dict(environment, **{TEST_DESKTOP_ENV: self.name}))
        try:
            for handle in handles:
                os.set_handle_inheritable(handle, True)
            working = environment.get("HARBOR_TRIAL_QA_DIRECTORY", str(Path(exe).parent))
            require(launch(str(exe), command, None, None, bool(handles),
                           0x08000404, block, str(working), c.byref(startup), c.byref(proc)),
                    "private_process_create_failed")  # NO_WINDOW | UNICODE_ENVIRONMENT | SUSPENDED
            self.processes.append(proc)
            if not ASSIGN_JOB(self.job, proc.hProcess):
                # This still-suspended process has not joined our job yet.
                terminate(proc.hProcess, 1)
                wait(proc.hProcess, 5000)
                raise Failure("private_process_job_assignment_failed")
            require(RESUME(proc.hThread) != 0xFFFFFFFF, "private_process_resume_failed")
        finally:
            for handle, state in zip(handles, inherited):
                os.set_handle_inheritable(handle, state)
        return proc

    def finished(self, proc, reason, timeout=8.0):
        require(wait(proc.hProcess, round(timeout * 1000)) == 0, reason + "_timeout")
        value = w.DWORD()
        require(exitcode(proc.hProcess, c.byref(value)), reason + "_exit_unavailable")
        require(value.value == 0, reason + "_nonzero_exit")

    def empty_job(self):
        wait_for(lambda: self.active_processes() == 0, "private_job_retained_processes", 5)
