"""Open this build normally on a new, never-activated Win32 desktop and close its own window."""

import argparse
import ctypes as c
import subprocess
import time
import uuid
from ctypes import wintypes as w
from pathlib import Path

K = c.WinDLL("kernel32", use_last_error=True)
U = c.WinDLL("user32", use_last_error=True)


class Startup(c.Structure):
    _fields_ = (
        [
            ("cb", w.DWORD),
            ("lpReserved", w.LPWSTR),
            ("lpDesktop", w.LPWSTR),
            ("lpTitle", w.LPWSTR),
        ]
        + [
            (n, w.DWORD)
            for n in (
                "dwX",
                "dwY",
                "dwXSize",
                "dwYSize",
                "dwXCountChars",
                "dwYCountChars",
                "dwFillAttribute",
                "dwFlags",
            )
        ]
        + [
            ("wShowWindow", w.WORD),
            ("cbReserved2", w.WORD),
            ("lpReserved2", c.c_void_p),
            ("hStdInput", w.HANDLE),
            ("hStdOutput", w.HANDLE),
            ("hStdError", w.HANDLE),
        ]
    )


class Proc(c.Structure):
    _fields_ = [
        ("hProcess", w.HANDLE),
        ("hThread", w.HANDLE),
        ("pid", w.DWORD),
        ("tid", w.DWORD),
    ]


def bind(lib, name, ret, *args):
    fn = getattr(lib, name)
    fn.restype = ret
    fn.argtypes = list(args)
    return fn


CB = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
create = bind(
    U,
    "CreateDesktopW",
    w.HANDLE,
    w.LPCWSTR,
    w.LPCWSTR,
    c.c_void_p,
    w.DWORD,
    w.DWORD,
    c.c_void_p,
)
close = bind(U, "CloseDesktop", w.BOOL, w.HANDLE)
enum = bind(U, "EnumDesktopWindows", w.BOOL, w.HANDLE, CB, w.LPARAM)
getpid = bind(U, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
getclass = bind(U, "GetClassNameW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
visible = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
send = bind(
    U,
    "SendMessageTimeoutW",
    c.c_ssize_t,
    w.HWND,
    w.UINT,
    w.WPARAM,
    w.LPARAM,
    w.UINT,
    w.UINT,
    c.POINTER(c.c_size_t),
)
launch = bind(
    K,
    "CreateProcessW",
    w.BOOL,
    w.LPCWSTR,
    w.LPWSTR,
    c.c_void_p,
    c.c_void_p,
    w.BOOL,
    w.DWORD,
    c.c_void_p,
    w.LPCWSTR,
    c.POINTER(Startup),
    c.POINTER(Proc),
)
wait = bind(K, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
exitcode = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
release = bind(K, "CloseHandle", w.BOOL, w.HANDLE)
terminate = bind(K, "TerminateProcess", w.BOOL, w.HANDLE, w.UINT)


def verify(exe, exercise=None, window_class="HarborDesk.IndependentDock.P1", *, args=()):
    exe = exe.resolve(strict=True)
    name = "HarborDeskQA-" + uuid.uuid4().hex
    desk = create(name, None, None, 0, 0x10000000, None)
    if not desk:
        raise c.WinError(c.get_last_error())
    proc = Proc()
    found = []
    try:
        st = Startup()
        st.cb = c.sizeof(st)
        st.lpDesktop = name
        cmd = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
        if not launch(
            str(exe),
            cmd,
            None,
            None,
            False,
            0,
            None,
            str(exe.parent),
            c.byref(st),
            c.byref(proc),
        ):
            raise c.WinError(c.get_last_error())

        @CB
        def visit(hwnd, _):
            pid = w.DWORD()
            getpid(hwnd, c.byref(pid))
            cls = c.create_unicode_buffer(128)
            if (
                pid.value == proc.pid
                and getclass(hwnd, cls, len(cls))
                and cls.value == window_class
                and visible(hwnd)
            ):
                found.append(hwnd)
            return True

        end = time.monotonic() + 35
        while not found and time.monotonic() < end and wait(proc.hProcess, 0) == 258:
            enum(desk, visit, 0)
            time.sleep(0.08)
        if not found:
            raise RuntimeError(
                "normal startup did not show the expected window on its isolated desktop"
            )
        result = c.c_size_t()
        if exercise is not None:
            exercise(found[0],desk)
        seq = [(0x111, 102), (0x111, 103), (0x000F, 0)] if exercise is None else []
        for message, arg in [*seq, (0x0010, 0)]:
            if not send(found[0], message, arg, 0, 2, 15000, c.byref(result)):
                raise c.WinError(c.get_last_error())
        if wait(proc.hProcess, 15000) != 0:
            raise RuntimeError("normal window close did not exit")
        code = w.DWORD()
        exitcode(proc.hProcess, c.byref(code))
        assert code.value == 0, code.value
        print(
            f"PASS: EXE ({' '.join(args) if args else 'no arguments'}) launched visibly on an unactivated test desktop, processed test messages and exited 0 on WM_CLOSE."
        )
    finally:
        if proc.hProcess:
            if wait(proc.hProcess, 0) == 258:
                terminate(proc.hProcess, 1)
                wait(proc.hProcess, 5000)
            release(proc.hThread)
            release(proc.hProcess)
        close(desk)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("exe", type=Path)
    verify(p.parse_args().exe)
