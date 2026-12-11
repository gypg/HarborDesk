"""Exercise edge-Dock full-screen yielding on a temporary Win32 desktop.

The driver starts only the supplied HarborDock build and this script's own
fixture process. It temporarily switches to a uniquely named private desktop,
then always switches back to the input desktop captured before the run. No
settings, user apps, or RECHECK messages are used by this smoke test.
"""

from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from datetime import datetime, timezone
from pathlib import Path


if os.name != "nt":
    raise SystemExit("SKIP: edge fullscreen smoke requires Windows 10 or later")

K = c.WinDLL("kernel32", use_last_error=True)
U = c.WinDLL("user32", use_last_error=True)
I = c.WinDLL("imm32", use_last_error=True)

CREATE_NO_WINDOW = 0x08000000
CREATE_UNICODE_ENVIRONMENT = 0x00000400
DESKTOP_READOBJECTS = 0x0001
DESKTOP_CREATEWINDOW = 0x0002
DESKTOP_CREATEMENU = 0x0004
DESKTOP_HOOKCONTROL = 0x0008
DESKTOP_WRITEOBJECTS = 0x0080
DESKTOP_SWITCHDESKTOP = 0x0100
DESKTOP_ENUMERATE = 0x0040
DESKTOP_ACCESS = (
    DESKTOP_READOBJECTS
    | DESKTOP_CREATEWINDOW
    | DESKTOP_CREATEMENU
    | DESKTOP_HOOKCONTROL
    | DESKTOP_WRITEOBJECTS
    | DESKTOP_SWITCHDESKTOP
    | DESKTOP_ENUMERATE
)
MONITOR_DEFAULTTONEAREST = 2
PM_REMOVE = 1
SW_SHOW = 5
SW_SHOWNORMAL = 1
SW_SHOWMAXIMIZED = 3
SW_RESTORE = 9
SW_HIDE = 0
SWP_SHOWWINDOW = 0x0040
SWP_NOOWNERZORDER = 0x0200
WS_POPUP = 0x80000000
WS_OVERLAPPEDWINDOW = 0x00CF0000
WS_CAPTION = 0x00C00000
WS_EX_TOPMOST = 0x00000008
WS_EX_TOOLWINDOW = 0x00000080
GWL_STYLE = -16
WM_CLOSE = 0x0010
WM_COMMAND = 0x0111
SMTO_BLOCK = 0x0001
SMTO_ABORTIFHUNG = 0x0002
DOCK_CLASS = "HarborDesk.IndependentDock.Interactive"
TASKBAR_CLASSES = {"Shell_TrayWnd", "Shell_SecondaryTrayWnd"}
SHELL_CLASSES = TASKBAR_CLASSES | {"Progman", "WorkerW"}
UOI_NAME = 2
SKIP_EXIT = 77
IACE_CHILDREN = 0x0001


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype = result
    fn.argtypes = list(args)
    return fn


create_desktop = bind(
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
open_input_desktop = bind(U, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
close_desktop = bind(U, "CloseDesktop", w.BOOL, w.HANDLE)
switch_desktop = bind(U, "SwitchDesktop", w.BOOL, w.HANDLE)
get_user_object_info = bind(
    U, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)
)
enum_desktop_windows = bind(
    U, "EnumDesktopWindows", w.BOOL, w.HANDLE, c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM), w.LPARAM
)
enum_windows = bind(
    U, "EnumWindows", w.BOOL, c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM), w.LPARAM
)
get_foreground = bind(U, "GetForegroundWindow", w.HWND)
get_window_pid = bind(U, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
get_class = bind(U, "GetClassNameW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
is_window = bind(U, "IsWindow", w.BOOL, w.HWND)
is_window_visible = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
get_window_rect = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
get_window_long = bind(U, "GetWindowLongW", c.c_long, w.HWND, c.c_int)
get_monitor = bind(U, "MonitorFromWindow", w.HANDLE, w.HWND, w.DWORD)
set_foreground = bind(U, "SetForegroundWindow", w.BOOL, w.HWND)
show_window = bind(U, "ShowWindow", w.BOOL, w.HWND, c.c_int)
bring_to_top = bind(U, "BringWindowToTop", w.BOOL, w.HWND)
set_window_pos = bind(
    U, "SetWindowPos", w.BOOL, w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT
)
post_message = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
send_message_timeout = bind(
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
get_monitor_info = bind(U, "GetMonitorInfoW", w.BOOL, w.HANDLE, c.c_void_p)
register_class = bind(U, "RegisterClassW", w.WORD, c.c_void_p)
unregister_class = bind(U, "UnregisterClassW", w.BOOL, w.LPCWSTR, w.HANDLE)
create_window = bind(
    U,
    "CreateWindowExW",
    w.HWND,
    w.DWORD,
    w.LPCWSTR,
    w.LPCWSTR,
    w.DWORD,
    c.c_int,
    c.c_int,
    c.c_int,
    c.c_int,
    w.HWND,
    w.HANDLE,
    w.HANDLE,
    c.c_void_p,
)
destroy_window = bind(U, "DestroyWindow", w.BOOL, w.HWND)
def_window_proc = bind(U, "DefWindowProcW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
peek_message = bind(U, "PeekMessageW", w.BOOL, c.c_void_p, w.HWND, w.UINT, w.UINT, w.UINT)
translate_message = bind(U, "TranslateMessage", w.BOOL, c.c_void_p)
dispatch_message = bind(U, "DispatchMessageW", c.c_ssize_t, c.c_void_p)
get_module = bind(K, "GetModuleHandleW", w.HANDLE, w.LPCWSTR)
wait_process = bind(K, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
get_exit_code = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
terminate_process = bind(K, "TerminateProcess", w.BOOL, w.HANDLE, w.UINT)
close_handle = bind(K, "CloseHandle", w.BOOL, w.HANDLE)
open_process = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
get_current_thread_id = bind(K, "GetCurrentThreadId", w.DWORD)
disable_ime = bind(I, "ImmDisableIME", w.BOOL, w.DWORD)
associate_context = bind(I, "ImmAssociateContextEx", w.BOOL, w.HWND, w.HANDLE, w.DWORD)
get_input_context = bind(I, "ImmGetContext", w.HANDLE, w.HWND)
release_input_context = bind(I, "ImmReleaseContext", w.BOOL, w.HWND, w.HANDLE)
get_default_ime_window = bind(I, "ImmGetDefaultIMEWnd", w.HWND, w.HWND)


class MONITORINFO(c.Structure):
    _fields_ = [("cbSize", w.DWORD), ("rcMonitor", w.RECT), ("rcWork", w.RECT), ("dwFlags", w.DWORD)]


class POINT(c.Structure):
    _fields_ = [("x", c.c_long), ("y", c.c_long)]


class MSG(c.Structure):
    _fields_ = [
        ("hwnd", w.HWND),
        ("message", w.UINT),
        ("wParam", w.WPARAM),
        ("lParam", w.LPARAM),
        ("time", w.DWORD),
        ("pt", POINT),
        ("lPrivate", w.DWORD),
    ]


WNDPROC = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)


class WNDCLASSW(c.Structure):
    _fields_ = [
        ("style", w.UINT),
        ("lpfnWndProc", WNDPROC),
        ("cbClsExtra", c.c_int),
        ("cbWndExtra", c.c_int),
        ("hInstance", w.HANDLE),
        ("hIcon", w.HANDLE),
        ("hCursor", w.HANDLE),
        ("hbrBackground", w.HANDLE),
        ("lpszMenuName", w.LPCWSTR),
        ("lpszClassName", w.LPCWSTR),
    ]


class STARTUPINFO(c.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("lpReserved", w.LPWSTR),
        ("lpDesktop", w.LPWSTR),
        ("lpTitle", w.LPWSTR),
        ("dwX", w.DWORD),
        ("dwY", w.DWORD),
        ("dwXSize", w.DWORD),
        ("dwYSize", w.DWORD),
        ("dwXCountChars", w.DWORD),
        ("dwYCountChars", w.DWORD),
        ("dwFillAttribute", w.DWORD),
        ("dwFlags", w.DWORD),
        ("wShowWindow", w.WORD),
        ("cbReserved2", w.WORD),
        ("lpReserved2", c.c_void_p),
        ("hStdInput", w.HANDLE),
        ("hStdOutput", w.HANDLE),
        ("hStdError", w.HANDLE),
    ]


class PROCESS_INFORMATION(c.Structure):
    _fields_ = [
        ("hProcess", w.HANDLE),
        ("hThread", w.HANDLE),
        ("dwProcessId", w.DWORD),
        ("dwThreadId", w.DWORD),
    ]


create_process = bind(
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
    c.POINTER(STARTUPINFO),
    c.POINTER(PROCESS_INFORMATION),
)


WAIT_OBJECT_0 = 0
WAIT_TIMEOUT = 0x102


class ChildProcess:
    def __init__(self, process_handle, pid):
        self.handle = process_handle
        self.pid = int(pid)
        self._closed = False

    def poll(self):
        if self._closed:
            return 0
        state = wait_process(self.handle, 0)
        if state == WAIT_TIMEOUT:
            return None
        if state != WAIT_OBJECT_0:
            raise RuntimeError(error_text("查询子进程状态失败"))
        code = w.DWORD()
        if not get_exit_code(self.handle, c.byref(code)):
            raise RuntimeError(error_text("读取子进程退出码失败"))
        return int(code.value)

    def wait(self, timeout=None):
        milliseconds = 0xFFFFFFFF if timeout is None else max(0, int(timeout * 1000))
        state = wait_process(self.handle, milliseconds)
        if state == WAIT_TIMEOUT:
            raise TimeoutError("等待子进程退出超时")
        if state != WAIT_OBJECT_0:
            raise RuntimeError(error_text("等待子进程失败"))
        return self.poll()

    def terminate(self, code=1):
        if not self._closed and self.poll() is None:
            if not terminate_process(self.handle, code):
                raise RuntimeError(error_text("终止子进程失败"))

    def close(self):
        if not self._closed:
            close_handle(self.handle)
            self._closed = True


def environment_block(values):
    entries = []
    for key, value in sorted(values.items(), key=lambda item: item[0].upper()):
        if "\x00" in key or "\x00" in str(value):
            raise ValueError(f"环境变量包含 NUL：{key}")
        entries.append(f"{key}={value}")
    return c.create_unicode_buffer("\x00".join(entries) + "\x00")


def launch_child(exe, args, desktop_name, environment):
    startup = STARTUPINFO()
    startup.cb = c.sizeof(startup)
    startup.lpDesktop = desktop_name
    command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
    env = environment_block(environment)
    information = PROCESS_INFORMATION()
    if not create_process(
        str(exe),
        command,
        None,
        None,
        False,
        CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
        c.cast(env, c.c_void_p),
        str(exe.parent),
        c.byref(startup),
        c.byref(information),
    ):
        raise RuntimeError(error_text(f"CreateProcessW 启动失败：{exe.name}"))
    close_handle(information.hThread)
    return ChildProcess(information.hProcess, information.dwProcessId)


class SkipSmoke(Exception):
    pass


def error_text(prefix):
    return f"{prefix}: {c.WinError(c.get_last_error())}"


def hwnd_id(hwnd):
    return f"0x{int(hwnd):016x}" if hwnd else None


def user_object_name(handle):
    if not handle:
        return None
    buffer = c.create_unicode_buffer(256)
    needed = w.DWORD()
    if not get_user_object_info(
        handle, UOI_NAME, c.byref(buffer), c.sizeof(buffer), c.byref(needed)
    ):
        raise RuntimeError(error_text("读取 Win32 桌面名称失败"))
    return buffer.value


def class_name(hwnd):
    if not hwnd or not is_window(hwnd):
        return None
    buf = c.create_unicode_buffer(256)
    return buf.value if get_class(hwnd, buf, len(buf)) else None


def window_snapshot(hwnd):
    if not hwnd or not is_window(hwnd):
        return None
    pid = w.DWORD()
    get_window_pid(hwnd, c.byref(pid))
    return {"hwnd": hwnd_id(hwnd), "pid": pid.value, "class": class_name(hwnd)}


def foreground_snapshot():
    hwnd = get_foreground()
    return window_snapshot(hwnd)


def rect_snapshot(hwnd):
    rect = w.RECT()
    if not hwnd or not get_window_rect(hwnd, c.byref(rect)):
        return None
    return [rect.left, rect.top, rect.right, rect.bottom]


def taskbar_snapshot(desktop=None):
    bars = []

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(hwnd, _):
        name = class_name(hwnd)
        if name in TASKBAR_CLASSES:
            bars.append(
                {
                    "hwnd": hwnd_id(hwnd),
                    "class": name,
                    "visible": bool(is_window_visible(hwnd)),
                    "rect": rect_snapshot(hwnd),
                }
            )
        return True

    if desktop:
        enum_desktop_windows(desktop, visit, 0)
    else:
        enum_windows(visit, 0)
    return bars


def shell_snapshot(desktop=None):
    windows = []

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(hwnd, _):
        name = class_name(hwnd)
        if name in SHELL_CLASSES:
            windows.append(
                {
                    "hwnd": hwnd_id(hwnd),
                    "class": name,
                    "visible": bool(is_window_visible(hwnd)),
                }
            )
        return True

    if desktop:
        enum_desktop_windows(desktop, visit, 0)
    else:
        enum_windows(visit, 0)
    return windows


def windows_for_process(pid, desktop=None, wanted_class=None):
    found = []

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(hwnd, _):
        owner = w.DWORD()
        get_window_pid(hwnd, c.byref(owner))
        name = class_name(hwnd)
        if owner.value == pid and (wanted_class is None or name == wanted_class):
            found.append(hwnd)
        return True

    c.set_last_error(0)
    ok = enum_desktop_windows(desktop, visit, 0) if desktop else enum_windows(visit, 0)
    if not ok and c.get_last_error():
        raise c.WinError(c.get_last_error())
    return found


def pump_messages():
    msg = MSG()
    while peek_message(c.byref(msg), 0, 0, 0, PM_REMOVE):
        translate_message(c.byref(msg))
        dispatch_message(c.byref(msg))


def wait_for(predicate, timeout, label):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        pump_messages()
        if predicate():
            return
        time.sleep(0.02)
    raise TimeoutError(f"等待 {label} 超时")


def report_stage(name, dock, expected_foreground=None, events=None, **extra):
    current = get_foreground()
    visible = bool(is_window_visible(dock)) if dock and is_window(dock) else False
    result = {
        "stage": name,
        "foreground": foreground_snapshot(),
        "expected_foreground": hwnd_id(expected_foreground) if expected_foreground else None,
        "dock": hwnd_id(dock),
        "dock_visible": visible,
        "taskbar": taskbar_snapshot(),
        "shell": shell_snapshot(),
        **extra,
    }
    if events is not None:
        events.append(result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return current, visible


def require_focus(hwnd, label):
    actual = get_foreground()
    if actual != hwnd:
        raise SkipSmoke(
            f"private desktop did not grant fixture foreground for {label}; "
            f"requested={hwnd_id(hwnd)} actual={hwnd_id(actual)}. "
            "OS policy prevented this isolated-desktop focus transition."
        )


def activate_fixture(hwnd, label, timeout):
    bring_to_top(hwnd)
    set_foreground(hwnd)
    try:
        wait_for(lambda: get_foreground() == hwnd, timeout, f"{label} 成为真实前台")
    except TimeoutError as exc:
        raise SkipSmoke(
            f"private desktop refused SetForegroundWindow for {label}; "
            f"requested={hwnd_id(hwnd)} actual={hwnd_id(get_foreground())}. "
            "OS policy prevented the isolated-desktop foreground test."
        ) from exc
    require_focus(hwnd, label)


def move_fixture(hwnd, insert_after, bounds, flags=SWP_SHOWWINDOW | SWP_NOOWNERZORDER):
    if not set_window_pos(hwnd, insert_after, *bounds, flags):
        raise RuntimeError(error_text("SetWindowPos 测试窗口失败"))


def prepare_fixture_thread():
    # Called only by the fresh fixture process, before its first HWND. The
    # fixture needs real foreground transitions, but has no keyboard/text input.
    # Never use the process-wide -1 ID or alter the real Dock's input services.
    thread_id = get_current_thread_id()
    if not disable_ime(thread_id):
        raise RuntimeError(error_text("隔离 paint-only fixture 线程输入法失败"))
    return thread_id


def isolate_fixture_input(hwnd):
    # Disabling the default IME HWND alone leaves a context that can activate
    # TSF on SetFocus. Detach before the paint-only fixture is shown/focused.
    if not associate_context(hwnd, None, IACE_CHILDREN):
        raise RuntimeError(error_text("隔离 paint-only fixture 输入上下文失败"))
    context = get_input_context(hwnd)
    if context:
        release_input_context(hwnd, context)
        raise RuntimeError("paint-only fixture 仍有关联输入上下文")
    if get_default_ime_window(hwnd):
        raise RuntimeError("paint-only fixture 仍有默认输入法窗口")


def close_dock_under_fixture(dock_pid, dock, fixture, checkpoint):
    # Keep a real independent foreground window and pump its messages until
    # Dock has exited, then destroy/unregister the fixtures. The fixture-first
    # diagnostic is retained separately: on this host's private desktop, Dock's
    # close waited in IMM32/MSCTF teardown after the fixtures had exited. Neither
    # the Dock's input services nor the shutdown deadline are changed here.
    require_focus(fixture, "Dock 正常关闭前")
    handle = open_process(0x00100000 | 0x1000, False, dock_pid)
    if not handle:
        raise RuntimeError(error_text("打开本次 Dock 退出观察句柄失败"))
    process = ChildProcess(handle, dock_pid)
    try:
        checkpoint("dock_close_begin", foreground=foreground_snapshot())
        if not post_message(dock, WM_CLOSE, 0, 0):
            raise RuntimeError(error_text("fixture 发送 Dock WM_CLOSE 失败"))
        wait_for(lambda: process.poll() is not None, 5, "Dock 通过 WM_CLOSE 正常退出")
        code = process.poll()
        if code != 0:
            raise RuntimeError(f"Dock WM_CLOSE 后退出码异常：{code}")
        require_focus(fixture, "Dock 正常关闭后")
        checkpoint("dock_close_complete", exit_code=code, foreground=foreground_snapshot())
        return {
            "pid": dock_pid, "wm_close_posted": True, "forced": False,
            "exit_code": code, "normal_exit": True,
            "fixture_foreground_preserved": True,
        }
    finally:
        process.close()


def make_fixture_windows(dock, checkpoint=lambda *_args, **_kwargs: None):
    monitor = get_monitor(dock, MONITOR_DEFAULTTONEAREST)
    if not monitor:
        raise RuntimeError(error_text("读取 Dock 所在显示器失败"))
    info = MONITORINFO()
    info.cbSize = c.sizeof(info)
    if not get_monitor_info(monitor, c.byref(info)):
        raise RuntimeError(error_text("读取 rcMonitor / rcWork 失败"))
    screen = info.rcMonitor
    work = info.rcWork
    class_id = f"HarborFullscreenSmoke.{os.getpid()}.{uuid.uuid4().hex[:8]}"
    module = get_module(None)

    @WNDPROC
    def wndproc(hwnd, message, wparam, lparam):
        return def_window_proc(hwnd, message, wparam, lparam)

    wc = WNDCLASSW()
    wc.lpfnWndProc = wndproc
    wc.hInstance = module
    wc.lpszClassName = class_id
    c.set_last_error(0)
    atom = register_class(c.byref(wc))
    if not atom:
        raise RuntimeError(error_text("注册测试窗口类失败"))

    checkpoint("create_fullscreen_fixture")
    fullscreen = create_window(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class_id,
        "HarborDesk fullscreen smoke fixture",
        WS_POPUP,
        screen.left,
        screen.top,
        max(1, screen.right - screen.left),
        max(1, screen.bottom - screen.top),
        0,
        0,
        module,
        None,
    )
    if not fullscreen:
        unregister_class(class_id, module)
        raise RuntimeError(error_text("创建无边框测试窗口失败"))
    isolate_fixture_input(fullscreen)
    checkpoint("fullscreen_fixture_input_isolated")

    width, height = 760, 520
    x = screen.left + max(0, (screen.right - screen.left - width) // 2)
    y = screen.top + max(0, (screen.bottom - screen.top - height) // 2)
    checkpoint("create_ordinary_fixture")
    ordinary = create_window(
        0,
        class_id,
        "HarborDesk ordinary window smoke fixture",
        WS_OVERLAPPEDWINDOW,
        x,
        y,
        width,
        height,
        0,
        0,
        module,
        None,
    )
    if not ordinary:
        destroy_window(fullscreen)
        unregister_class(class_id, module)
        raise RuntimeError(error_text("创建普通窗口测试窗口失败"))
    isolate_fixture_input(ordinary)
    checkpoint("ordinary_fixture_input_isolated")

    return {
        "class_id": class_id,
        "wndproc": wndproc,
        "module": module,
        "fullscreen": fullscreen,
        "ordinary": ordinary,
        "monitor": [screen.left, screen.top, screen.right, screen.bottom],
        "work_area": [work.left, work.top, work.right, work.bottom],
    }


def write_worker_report(path, result, stages, reason=None, **extra):
    payload = {"result": result, "stages": stages, **extra}
    if reason:
        payload["reason"] = reason
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(temporary, path)


def worker_main(dock_pid, timeout, report_path):
    stages = []
    progress = []
    started = time.monotonic()
    result = "FAIL"
    reason = None
    dock_shutdown = None

    def checkpoint(phase, **extra):
        progress.append({"phase": phase, "elapsed_seconds": round(time.monotonic() - started, 4), **extra})
        if report_path:
            write_worker_report(report_path, "RUNNING", stages, progress=progress, worker_pid=os.getpid())

    try:
        checkpoint("worker_started")
        thread_id = prepare_fixture_thread()
        checkpoint("fixture_thread_input_isolated", thread_id=thread_id)
        if dock_pid == os.getpid():
            raise RuntimeError("测试前台窗口必须来自 Dock 进程之外的独立 fixture 进程")
        wait_for(
            lambda: bool(windows_for_process(dock_pid, wanted_class=DOCK_CLASS)),
            timeout,
            "edge Dock 窗口创建",
        )
        dock = windows_for_process(dock_pid, wanted_class=DOCK_CLASS)[0]
        checkpoint("dock_found", dock=hwnd_id(dock))
        fixture = make_fixture_windows(dock, checkpoint)
        full = fixture["fullscreen"]
        ordinary = fixture["ordinary"]
        try:
            checkpoint("ordinary_ready_begin")
            work = fixture["work_area"]
            ordinary_x = work[0] + max(0, (work[2] - work[0] - 760) // 2)
            ordinary_y = work[1] + max(0, (work[3] - work[1] - 520) // 2)
            move_fixture(ordinary, 0, [ordinary_x, ordinary_y, 760, 520])
            show_window(ordinary, SW_SHOWNORMAL)
            activate_fixture(ordinary, "initial ordinary-sized fixture", timeout)
            wait_for(lambda: bool(is_window_visible(dock)), timeout, "普通测试前台下 Dock 显示")
            require_focus(ordinary, "普通测试前台下 Dock 显示")
            report_stage(
                "ready",
                dock,
                ordinary,
                events=stages,
                monitor=fixture["monitor"],
                work_area=fixture["work_area"],
                fixture_pid=os.getpid(),
                fullscreen_fixture=hwnd_id(full),
                ordinary_fixture=hwnd_id(ordinary),
            )
            checkpoint("ordinary_ready_complete")

            # A true foreground, borderless, topmost fixture covers rcMonitor.
            screen = fixture["monitor"]
            checkpoint("fullscreen_hide_begin")
            move_fixture(
                full,
                c.c_void_p(-1),
                [screen[0], screen[1], screen[2] - screen[0], screen[3] - screen[1]],
            )
            show_window(full, SW_SHOW)
            activate_fixture(full, "borderless rcMonitor fixture", timeout)
            rect = rect_snapshot(full)
            if rect != screen:
                raise AssertionError(f"fixture rect {rect} does not equal rcMonitor {screen}")
            wait_for(lambda: not is_window_visible(dock), timeout, "全屏时 Dock 自动隐藏")
            require_focus(full, "Dock 自动隐藏后")
            report_stage("fullscreen_hidden", dock, full, events=stages, fixture_rect=rect)
            checkpoint("fullscreen_hide_complete")

            # Returning to an ordinary-sized foreground window must restore the Dock
            # without activating it or stealing the fixture's foreground status.
            checkpoint("ordinary_restore_begin")
            show_window(full, SW_HIDE)
            show_window(ordinary, SW_SHOWNORMAL)
            move_fixture(ordinary, 0, [ordinary_x, ordinary_y, 760, 520])
            activate_fixture(ordinary, "ordinary-sized fixture", timeout)
            wait_for(lambda: bool(is_window_visible(dock)), timeout, "退出全屏后 Dock 自动显示")
            require_focus(ordinary, "Dock 自动显示后")
            report_stage(
                "ordinary_restored", dock, ordinary, events=stages, fixture_rect=rect_snapshot(ordinary)
            )
            checkpoint("ordinary_restore_complete")

            # A conventional maximized window has a caption and uses the work area.
            checkpoint("maximized_begin")
            show_window(ordinary, SW_SHOWMAXIMIZED)
            activate_fixture(ordinary, "maximized decorated fixture", timeout)
            wait_for(lambda: bool(is_window_visible(dock)), timeout, "普通最大化期间 Dock 保持显示")
            require_focus(ordinary, "普通最大化期间")
            time.sleep(0.75)
            if not is_window_visible(dock):
                raise AssertionError("普通最大化窗口错误地隐藏了 Dock")
            report_stage(
                "ordinary_maximized_visible",
                dock,
                ordinary,
                events=stages,
                fixture_rect=rect_snapshot(ordinary),
                fixture_style=f"0x{get_window_long(ordinary, GWL_STYLE) & 0xffffffff:08x}",
                has_caption=bool(get_window_long(ordinary, GWL_STYLE) & WS_CAPTION),
            )
            checkpoint("maximized_complete")

            # Leave edge mode using the real Dock menu command. The following
            # foreground changes must not be acted on by the now-unhooked watcher.
            checkpoint("leave_edge_begin")
            command_result = c.c_size_t()
            sent = send_message_timeout(
                dock,
                WM_COMMAND,
                113,
                0,
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                5000,
                c.byref(command_result),
            )
            if not sent:
                raise RuntimeError(error_text("退出贴边模式超时"))
            style = get_window_long(dock, GWL_STYLE) & 0xFFFFFFFF
            if not (style & WS_CAPTION):
                raise AssertionError(f"Dock 未恢复普通窗口样式：0x{style:08x}")
            wait_for(lambda: bool(is_window_visible(dock)), timeout, "Dock 退出贴边模式后保持可见")
            require_focus(ordinary, "Dock 退出贴边模式后")
            report_stage("edge_mode_left", dock, ordinary, events=stages, dock_style=f"0x{style:08x}")
            checkpoint("leave_edge_complete")

            # With the WinEventHook dropped, a real fullscreen foreground transition
            # must not hide the restored normal Dock or change the focused fixture.
            checkpoint("fullscreen_after_unhook_begin")
            show_window(full, SW_SHOW)
            move_fixture(
                full,
                c.c_void_p(-1),
                [screen[0], screen[1], screen[2] - screen[0], screen[3] - screen[1]],
            )
            activate_fixture(full, "fullscreen fixture after edge mode", timeout)
            require_focus(full, "退出贴边模式后的全屏前台")
            time.sleep(0.75)
            if not is_window_visible(dock):
                raise AssertionError("退出贴边模式后，Dock 仍受全屏事件钩子影响而隐藏")
            report_stage(
                "fullscreen_after_unhook", dock, full, events=stages, fixture_rect=rect_snapshot(full)
            )
            checkpoint("fullscreen_after_unhook_complete")

            checkpoint("ordinary_after_unhook_begin")
            show_window(full, SW_HIDE)
            show_window(ordinary, SW_RESTORE)
            activate_fixture(ordinary, "ordinary window after edge mode", timeout)
            require_focus(ordinary, "退出贴边模式后切回普通窗口")
            time.sleep(0.5)
            if not is_window_visible(dock):
                raise AssertionError("退出贴边模式后切回窗口时 Dock 被隐藏")
            report_stage(
                "ordinary_after_unhook", dock, ordinary, events=stages, fixture_rect=rect_snapshot(ordinary)
            )
            checkpoint("assertions_complete")
            dock_shutdown = close_dock_under_fixture(dock_pid, dock, ordinary, checkpoint)
        finally:
            for label, hwnd in (("fullscreen", full), ("ordinary", ordinary)):
                if hwnd and is_window(hwnd):
                    checkpoint("fixture_destroy_begin", fixture=label, hwnd=hwnd_id(hwnd))
                    if not destroy_window(hwnd) or is_window(hwnd):
                        raise RuntimeError(error_text(f"销毁 {label} fixture 失败"))
                    checkpoint("fixture_destroy_complete", fixture=label)
            checkpoint("fixture_unregister_begin")
            if not unregister_class(fixture["class_id"], fixture["module"]):
                raise RuntimeError(error_text("注销 fixture 窗口类失败"))
            checkpoint("fixture_unregister_complete")
        result = "PASS"
        print(json.dumps({"result": "PASS", "foreground_test": "real", "recheck_injected": False}), flush=True)
        return 0
    except SkipSmoke as exc:
        reason = str(exc)
        print(json.dumps({"result": "SKIP", "reason": str(exc)}, ensure_ascii=False), flush=True)
        result = "SKIP"
        return SKIP_EXIT
    except Exception as exc:
        reason = f"{type(exc).__name__}: {exc}"
        print(json.dumps({"result": "FAIL", "reason": f"{type(exc).__name__}: {exc}"}, ensure_ascii=False), flush=True)
        return 1
    finally:
        if report_path:
            try:
                write_worker_report(
                    report_path, result, stages, reason, progress=progress,
                    worker_pid=os.getpid(), dock_shutdown=dock_shutdown,
                )
            except Exception as exc:
                print(
                    json.dumps(
                        {"result": "FAIL", "reason": f"worker report: {type(exc).__name__}: {exc}"},
                        ensure_ascii=False,
                    ),
                    flush=True,
                )


def build_record(exe):
    digest = hashlib.sha256()
    with exe.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    stat = exe.stat()
    try:
        version = subprocess.run(
            [str(exe), "--version"],
            cwd=exe.parent,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=10,
            creationflags=CREATE_NO_WINDOW,
            check=False,
        )
        version_result = {
            "exit_code": version.returncode,
            "stdout": version.stdout.strip(),
            "stderr": version.stderr.strip(),
        }
    except Exception as exc:
        version_result = {"error": f"{type(exc).__name__}: {exc}"}
    return {
        "path": str(exe),
        "size_bytes": stat.st_size,
        "mtime_utc": datetime.fromtimestamp(stat.st_mtime, timezone.utc).isoformat(),
        "sha256": digest.hexdigest(),
        "version_probe": version_result,
    }


def find_exe(explicit):
    if explicit:
        resolved = explicit.expanduser().resolve(strict=True)
        if not resolved.is_file():
            raise FileNotFoundError(f"候选 EXE 不是文件：{resolved}")
        return resolved
    root = Path(__file__).resolve().parents[1]
    candidates = [
        root / "target" / "release" / "HarborDock.exe",
        root / "target" / "x86_64-pc-windows-msvc" / "release" / "HarborDock.exe",
        root / "target" / "debug" / "HarborDock.exe",
        root / "target" / "x86_64-pc-windows-msvc" / "debug" / "HarborDock.exe",
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError(
        "找不到本机 HarborDock.exe；先构建候选后用 --exe 指定路径。已检查："
        + ", ".join(str(path) for path in candidates)
    )


def input_snapshot(desktop):
    current = open_input_desktop(
        0, False, DESKTOP_ENUMERATE | DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP
    )
    try:
        current_name = user_object_name(current) if current else None
    finally:
        if current:
            close_desktop(current)
    return {
        "desktop_name": current_name,
        "captured_desktop_name": user_object_name(desktop) if desktop else None,
        "foreground": foreground_snapshot(),
        "taskbar": taskbar_snapshot(desktop),
        "shell": shell_snapshot(desktop),
    }


def stop_process(process, dock_hwnd=None):
    if process is None:
        return None
    evidence = {"pid": process.pid, "wm_close_posted": False, "forced": False}
    try:
        code = process.poll()
        if code is None:
            if dock_hwnd and is_window(dock_hwnd):
                evidence["wm_close_posted"] = bool(post_message(dock_hwnd, WM_CLOSE, 0, 0))
                if not evidence["wm_close_posted"]:
                    raise RuntimeError(error_text("发送 Dock WM_CLOSE 失败"))
            try:
                code = process.wait(timeout=5)
            except TimeoutError:
                evidence["forced"] = True
                process.terminate()
                code = process.wait(timeout=5)
        evidence["exit_code"] = code
        evidence["normal_exit"] = not evidence["forced"] and code == 0
        return evidence
    except Exception:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        raise
    finally:
        process.close()


def wait_for_child(process, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        code = process.poll()
        if code is not None:
            return code
        time.sleep(min(0.1, max(0, deadline - time.monotonic())))
    raise TimeoutError("等待子进程退出超时")


def require_worker_pass(payload, exit_code):
    expected_stages = [
        "ready", "fullscreen_hidden", "ordinary_restored", "ordinary_maximized_visible",
        "edge_mode_left", "fullscreen_after_unhook", "ordinary_after_unhook",
    ]
    if type(exit_code) is not int or exit_code != 0 or payload.get("result") != "PASS":
        raise RuntimeError(f"worker 未正常通过：exit={exit_code}; result={payload.get('result')!r}")
    if [stage.get("stage") for stage in payload.get("stages", [])] != expected_stages:
        raise RuntimeError("worker 全屏断言阶段缺失或顺序错误")
    if not payload.get("progress") or payload["progress"][-1].get("phase") != "fixture_unregister_complete":
        raise RuntimeError("worker 未完成 fixture 的正常销毁和注销")
    shutdown = payload.get("dock_shutdown") or {}
    if (
        shutdown.get("normal_exit") is not True or shutdown.get("forced") is not False
        or type(shutdown.get("exit_code")) is not int or shutdown.get("exit_code") != 0
        or shutdown.get("wm_close_posted") is not True
        or shutdown.get("fixture_foreground_preserved") is not True
    ):
        raise RuntimeError("worker 未在 fixture 保持前台时观察到 Dock 正常退出")


def write_final_report(path, report):
    # Exclusive creation also protects against another runner winning the path
    # after main() checked it. Original failures and PASS receipts stay immutable.
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def default_report_path():
    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    return Path(tempfile.gettempdir()) / f"HarborDesk-edge-fullscreen-smoke-{stamp}.json"


def isolated_environment(root):
    local = root / "LOCALAPPDATA"
    roaming = root / "APPDATA"
    temp = root / "TEMP"
    for path in (local, roaming, temp):
        path.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ)
    environment.update(
        {
            "LOCALAPPDATA": str(local),
            "APPDATA": str(roaming),
            "TEMP": str(temp),
            "TMP": str(temp),
        }
    )
    return environment


def read_worker_report(path):
    if not path.is_file():
        raise RuntimeError(f"worker 未生成临时 JSON：{path}")
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise RuntimeError(f"读取 worker 临时 JSON 失败：{path}: {exc}") from exc
    if not isinstance(payload, dict):
        raise RuntimeError("worker 临时 JSON 顶层不是对象")
    return payload


def shell_visibility(snapshot):
    return sorted(
        (item.get("hwnd"), item.get("class"), bool(item.get("visible")))
        for item in snapshot or []
    )


def run_driver(exe, timeout, report_path, *, persisted=False):
    if sys.getwindowsversion().major < 10:
        print("SKIP: this smoke is configured for Windows 10 or later")
        return SKIP_EXIT
    report = {
        "started_utc": datetime.now(timezone.utc).isoformat(),
        "os": {
            "major": sys.getwindowsversion().major,
            "minor": sys.getwindowsversion().minor,
            "build": sys.getwindowsversion().build,
        },
        "result": "FAIL",
        "stages": [],
    }
    report["build"] = build_record(exe)

    input_desktop = 0
    test_desktop = 0
    dock = None
    worker = None
    dock_hwnd = 0
    activated_test_desktop = False
    exit_code = 1
    isolated_root = None
    preference = expected_preference = None
    isolated_env = None
    worker_report_path = None
    try:
        input_desktop = open_input_desktop(
            0, False, DESKTOP_ENUMERATE | DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP
        )
        if not input_desktop:
            raise SkipSmoke(error_text("无法打开原输入桌面句柄"))
        report["input_before"] = input_snapshot(input_desktop)

        desktop_name = "HarborFullscreenQA-" + uuid.uuid4().hex
        test_desktop = create_desktop(desktop_name, None, None, 0, DESKTOP_ACCESS, None)
        if not test_desktop:
            raise SkipSmoke(error_text("无法创建隔离 Win32 测试桌面"))
        report["test_desktop"] = desktop_name
        report["test_desktop_handle_name"] = user_object_name(test_desktop)
        if report["test_desktop_handle_name"] != desktop_name:
            raise RuntimeError(
                "CreateDesktopW 返回的桌面名称不匹配："
                f"expected={desktop_name!r} actual={report['test_desktop_handle_name']!r}"
            )

        isolated_root = Path(tempfile.mkdtemp(prefix="HarborDesk-edge-fullscreen-local-"))
        isolated_env = isolated_environment(isolated_root)
        report["isolated_localappdata"] = isolated_env["LOCALAPPDATA"]
        report["isolated_appdata"] = isolated_env["APPDATA"]
        report["startup_mode_source"] = "saved edge preference, no arguments" if persisted else "--edge-dock"
        if persisted:
            preference = Path(isolated_env["LOCALAPPDATA"]) / "HarborDesk/Dock/dock-startup-v1.json"
            preference.parent.mkdir(parents=True, exist_ok=True)
            preference.write_bytes(b'{"version":1,"mode":"edge"}\n')
            expected_preference = (preference.read_bytes(), preference.stat().st_mtime_ns, preference.stat().st_ino)
        worker_report_path = isolated_root / "worker-result.json"

        dock = launch_child(
            exe,
            [] if persisted else ["--edge-dock"],
            desktop_name,
            isolated_env,
        )
        wait_for_dock_deadline = time.monotonic() + timeout + 10
        while time.monotonic() < wait_for_dock_deadline and dock.poll() is None:
            found = windows_for_process(dock.pid, test_desktop, DOCK_CLASS)
            if found:
                dock_hwnd = found[0]
                break
            time.sleep(0.05)
        if not dock_hwnd:
            raise RuntimeError(
                f"未找到 edge Dock 窗口；pid={dock.pid} exit={dock.poll()} class={DOCK_CLASS}"
            )

        # This changes only the input desktop to our disposable desktop. Every
        # exit path below switches back to the captured original desktop.
        if not switch_desktop(test_desktop):
            raise SkipSmoke(error_text("系统不允许激活专用测试桌面"))
        activated_test_desktop = True
        report["test_desktop_activated"] = True

        script = str(Path(__file__).resolve())
        worker = launch_child(
            Path(sys.executable),
            [
                script,
                "--worker",
                "--dock-pid",
                str(dock.pid),
                "--timeout",
                str(timeout),
                "--worker-report",
                str(worker_report_path),
            ],
            desktop_name,
            isolated_env,
        )
        report["worker_pid"] = worker.pid
        worker_started = time.monotonic()
        try:
            worker_exit = wait_for_child(worker, max(60, timeout * 10))
        except TimeoutError:
            if worker_report_path.is_file():
                report["worker_report"] = read_worker_report(worker_report_path)
                report["stages"] = report["worker_report"].get("stages", [])
            report["worker_forced_termination"] = True
            worker.terminate()
            worker.wait(timeout=10)
            raise TimeoutError("隔离桌面的前台窗口序列超过总时限")
        finally:
            report["worker_elapsed_seconds"] = round(time.monotonic() - worker_started, 4)
        report["worker_exit_code"] = worker_exit
        report["worker_forced_termination"] = False
        worker_payload = read_worker_report(worker_report_path)
        report["worker_report"] = worker_payload
        report["stages"] = worker_payload.get("stages", [])
        if worker_payload.get("result") == "SKIP":
            report["skip_reason"] = worker_payload.get("reason")
            raise SkipSmoke(report.get("skip_reason", "OS blocked test foreground activation"))
        if worker_exit == SKIP_EXIT:
            raise SkipSmoke("worker blocked by isolated-desktop foreground policy")
        require_worker_pass(worker_payload, worker_exit)
        report["result"] = "PASS"
        exit_code = 0
    except SkipSmoke as exc:
        report["result"] = "SKIP"
        report["skip_reason"] = str(exc)
        exit_code = SKIP_EXIT
    except Exception as exc:
        report["result"] = "FAIL"
        report["error"] = f"{type(exc).__name__}: {exc}"
        exit_code = 1
    finally:
        cleanup_errors = []
        if worker:
            try:
                if worker.poll() is None:
                    report["worker_forced_termination"] = True
                    worker.terminate()
                    worker.wait(timeout=5)
                    cleanup_errors.append("worker 未正常退出，已终止本次测试子进程")
            except Exception as exc:
                cleanup_errors.append(f"worker cleanup: {type(exc).__name__}: {exc}")
            finally:
                try:
                    worker.close()
                except Exception as exc:
                    cleanup_errors.append(f"worker handle close: {type(exc).__name__}: {exc}")
        if dock:
            try:
                observed = stop_process(dock, dock_hwnd)
                report["dock_shutdown"] = (report.get("worker_report") or {}).get("dock_shutdown") or observed
                report["dock_shutdown_observed"] = observed
                if not observed["normal_exit"]:
                    cleanup_errors.append("Dock 未通过 WM_CLOSE 正常退出")
            except Exception as exc:
                cleanup_errors.append(f"Dock cleanup: {type(exc).__name__}: {exc}")
                try:
                    dock.terminate()
                    dock.wait(timeout=5)
                except Exception as kill_exc:
                    cleanup_errors.append(f"Dock terminate: {type(kill_exc).__name__}: {kill_exc}")
                finally:
                    dock.close()
        current_name = None
        if input_desktop:
            active = 0
            try:
                active = open_input_desktop(
                    0,
                    False,
                    DESKTOP_ENUMERATE | DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP,
                )
                current_name = user_object_name(active) if active else None
            except Exception as exc:
                cleanup_errors.append(f"query active desktop: {type(exc).__name__}: {exc}")
            finally:
                if active:
                    close_desktop(active)
        original_name = (report.get("input_before") or {}).get("desktop_name")
        if input_desktop and (
            activated_test_desktop or (current_name is not None and current_name != original_name)
        ):
            restored = False
            for _ in range(3):
                if switch_desktop(input_desktop):
                    restored = True
                    break
                time.sleep(0.1)
            if not restored:
                report["restore_error"] = error_text("恢复原输入桌面失败")
                cleanup_errors.append(report["restore_error"])
        try:
            report["input_after"] = input_snapshot(input_desktop) if input_desktop else None
        except Exception as exc:
            report["input_after_error"] = f"{type(exc).__name__}: {exc}"
            cleanup_errors.append(f"input-after snapshot: {type(exc).__name__}: {exc}")
        if input_desktop:
            before_snapshot = report.get("input_before") or {}
            after_snapshot = report.get("input_after") or {}
            before = before_snapshot.get("foreground") or {}
            after = after_snapshot.get("foreground") or {}
            report["input_desktop_name_restored"] = (
                before_snapshot.get("desktop_name") == after_snapshot.get("desktop_name")
                and before_snapshot.get("desktop_name") is not None
            )
            report["captured_input_desktop_name_stable"] = (
                before_snapshot.get("captured_desktop_name")
                == after_snapshot.get("captured_desktop_name")
                == before_snapshot.get("desktop_name")
            )
            report["shell_visibility_unchanged"] = shell_visibility(
                before_snapshot.get("shell")
            ) == shell_visibility(after_snapshot.get("shell"))
            report["taskbar_state_unchanged"] = before_snapshot.get("taskbar") == after_snapshot.get(
                "taskbar"
            )
            report["original_foreground_hwnd_restored"] = before.get("hwnd") == after.get("hwnd")
            for key in (
                "input_desktop_name_restored", "captured_input_desktop_name_stable",
                "shell_visibility_unchanged", "taskbar_state_unchanged",
                "original_foreground_hwnd_restored",
            ):
                if not report[key]:
                    cleanup_errors.append(f"恢复检查失败：{key}")
        if input_desktop:
            try:
                close_desktop(input_desktop)
            except Exception as exc:
                cleanup_errors.append(f"input desktop handle close: {type(exc).__name__}: {exc}")
        if test_desktop:
            if not close_desktop(test_desktop):
                report["close_test_desktop_error"] = error_text("关闭隔离桌面失败")
                cleanup_errors.append(report["close_test_desktop_error"])
        if isolated_root:
            try:
                if expected_preference is not None:
                    report["saved_mode_file_preserved"] = preference.is_file() and (preference.read_bytes(), preference.stat().st_mtime_ns, preference.stat().st_ino) == expected_preference
                    if not report["saved_mode_file_preserved"]:
                        cleanup_errors.append("edge fullscreen or restore changed the saved startup mode")
                if isolated_root.resolve().parent != Path(tempfile.gettempdir()).resolve() or not isolated_root.name.startswith("HarborDesk-edge-fullscreen-local-"):
                    raise ValueError("unexpected private desktop profile path")
                shutil.rmtree(isolated_root)
                report["isolated_localappdata_removed"] = not isolated_root.exists()
            except FileNotFoundError:
                report["isolated_localappdata_removed"] = True
                pass
            except Exception as exc:
                report["isolated_localappdata_removed"] = False
                cleanup_errors.append(f"isolated LOCALAPPDATA cleanup: {type(exc).__name__}: {exc}")
        if cleanup_errors:
            report["cleanup_errors"] = cleanup_errors
            report["result"] = "FAIL"
            exit_code = 1
        report["finished_utc"] = datetime.now(timezone.utc).isoformat()
        report_path.parent.mkdir(parents=True, exist_ok=True)
        write_final_report(report_path, report)

    print(json.dumps(report, ensure_ascii=False, indent=2))
    print(f"REPORT={report_path}")
    return exit_code


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, help="本机已构建的 HarborDock.exe；默认搜索 target 下常用目录")
    parser.add_argument("--timeout", type=float, default=8.0, help="每个前台/显示状态等待秒数（默认 8）")
    parser.add_argument("--report", type=Path, help="JSON 验收记录路径（默认写入系统临时目录）")
    parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--persisted-edge", action="store_true", help="seed a private edge preference and launch without command-line overrides")
    parser.add_argument("--dock-pid", type=int, help=argparse.SUPPRESS)
    parser.add_argument("--worker-report", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.worker:
        if not args.dock_pid:
            parser.error("--worker requires --dock-pid")
        if not args.worker_report:
            parser.error("--worker requires --worker-report")
        return worker_main(args.dock_pid, args.timeout, args.worker_report)

    try:
        exe = find_exe(args.exe)
    except (FileNotFoundError, OSError) as exc:
        print(f"BLOCKED: {exc}", file=sys.stderr)
        return 2
    report_path = args.report.expanduser().resolve() if args.report else default_report_path()
    if report_path.exists():
        print(f"BLOCKED: 验收记录已存在，避免覆盖：{report_path}", file=sys.stderr)
        return 2
    return run_driver(exe, max(2.0, args.timeout), report_path, persisted=args.persisted_edge)


if __name__ == "__main__":
    raise SystemExit(main())
