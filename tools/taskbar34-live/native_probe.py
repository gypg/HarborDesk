"""Owned Win32 panel messages on a never-activated desktop; no input injection."""
from __future__ import annotations
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import time
import uuid

PANEL_CLASS = "HarborDesk.TaskbarPreview.Live.v1"
ORIGINAL, CURRENT, PREVIEW, RESTORE, REFRESH, STATUS, CLOSE, MODE = range(7601, 7609)


class Startup(c.Structure):
    _fields_ = [("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR), ("title", w.LPWSTR),
                ("x", w.DWORD), ("y", w.DWORD), ("cx", w.DWORD), ("cy", w.DWORD),
                ("xchars", w.DWORD), ("ychars", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
                ("show", w.WORD), ("reserved2_size", w.WORD), ("reserved2", c.c_void_p),
                ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE)]


class Process(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class BasicJob(c.Structure):
    _fields_ = [("process_time", c.c_int64), ("job_time", c.c_int64), ("flags", w.DWORD),
                ("minimum", c.c_size_t), ("maximum", c.c_size_t), ("active", w.DWORD),
                ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD)]


class ExtendedJob(c.Structure):
    _fields_ = [("basic", BasicJob), ("io", c.c_uint64 * 6), ("process_memory", c.c_size_t),
                ("job_memory", c.c_size_t), ("peak_process", c.c_size_t), ("peak_job", c.c_size_t)]


class GuiInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("flags", w.DWORD), ("active", w.HWND), ("focus", w.HWND),
                ("capture", w.HWND), ("menu", w.HWND), ("move", w.HWND), ("caret", w.HWND), ("rect", w.RECT)]


def need(condition, code):
    if not condition:
        raise AssertionError(code)


def wait(fn, code, seconds=7):
    deadline = time.monotonic() + seconds
    while not fn():
        if time.monotonic() >= deadline:
            raise AssertionError(code)
        time.sleep(.02)


class Native:
    def __init__(self):
        self.u = c.WinDLL("user32", use_last_error=True)
        self.k = c.WinDLL("kernel32", use_last_error=True)
        for dll, name, result, args in [
            (self.u, "CreateDesktopW", w.HANDLE, [w.LPCWSTR, c.c_void_p, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p]),
            (self.u, "CloseDesktop", w.BOOL, [w.HANDLE]),
            (self.u, "EnumDesktopWindows", w.BOOL, [w.HANDLE, c.c_void_p, w.LPARAM]),
            (self.u, "GetClassNameW", c.c_int, [w.HWND, w.LPWSTR, c.c_int]),
            (self.u, "GetWindowTextW", c.c_int, [w.HWND, w.LPWSTR, c.c_int]),
            (self.u, "GetWindowThreadProcessId", w.DWORD, [w.HWND, c.POINTER(w.DWORD)]),
            (self.u, "GetDlgItem", w.HWND, [w.HWND, c.c_int]),
            (self.u, "GetParent", w.HWND, [w.HWND]),
            (self.u, "GetForegroundWindow", w.HWND, []),
            (self.u, "OpenInputDesktop", w.HANDLE, [w.DWORD, w.BOOL, w.DWORD]),
            (self.u, "GetUserObjectInformationW", w.BOOL, [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)]),
            (self.u, "GetGUIThreadInfo", w.BOOL, [w.DWORD, c.POINTER(GuiInfo)]),
            (self.u, "GetNextDlgTabItem", w.HWND, [w.HWND, w.HWND, w.BOOL]),
            (self.u, "IsWindowEnabled", w.BOOL, [w.HWND]),
            (self.u, "IsWindowVisible", w.BOOL, [w.HWND]),
            (self.u, "GetWindowRect", w.BOOL, [w.HWND, c.POINTER(w.RECT)]),
            (self.u, "GetClientRect", w.BOOL, [w.HWND, c.POINTER(w.RECT)]),
            (self.u, "MapWindowPoints", c.c_int, [w.HWND, w.HWND, c.POINTER(w.POINT), w.UINT]),
            (self.u, "PostMessageW", w.BOOL, [w.HWND, w.UINT, w.WPARAM, w.LPARAM]),
            (self.u, "SendMessageTimeoutW", c.c_ssize_t, [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t)]),
            (self.k, "CreateProcessW", w.BOOL, [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process)]),
            (self.k, "CreateJobObjectW", w.HANDLE, [c.c_void_p, w.LPCWSTR]),
            (self.k, "SetInformationJobObject", w.BOOL, [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]),
            (self.k, "AssignProcessToJobObject", w.BOOL, [w.HANDLE, w.HANDLE]),
            (self.k, "TerminateJobObject", w.BOOL, [w.HANDLE, w.UINT]),
            (self.k, "TerminateProcess", w.BOOL, [w.HANDLE, w.UINT]),
            (self.k, "ResumeThread", w.DWORD, [w.HANDLE]),
            (self.k, "WaitForSingleObject", w.DWORD, [w.HANDLE, w.DWORD]),
            (self.k, "GetExitCodeProcess", w.BOOL, [w.HANDLE, c.POINTER(w.DWORD)]),
            (self.k, "CloseHandle", w.BOOL, [w.HANDLE]),
        ]:
            fn = getattr(dll, name)
            fn.restype, fn.argtypes = result, args
            setattr(self, name, fn)

    def input_name(self):
        handle = self.OpenInputDesktop(0, False, 1)
        need(handle, "input_desktop_read_failed")
        try:
            size = w.DWORD()
            text = c.create_unicode_buffer(256)
            need(self.GetUserObjectInformationW(handle, 2, text, c.sizeof(text), c.byref(size)), "input_desktop_identity_failed")
            return text.value
        finally:
            self.CloseDesktop(handle)

    def pid(self, hwnd):
        value = w.DWORD()
        self.GetWindowThreadProcessId(hwnd, c.byref(value))
        return value.value


class Panel:
    def __init__(self, exe: Path, args, profile: Path):
        self.n = Native()
        self.exe, self.args, self.profile = exe, args, profile
        self.desktop = self.job = self.hwnd = None
        self.proc = Process()
        self.forced_cleanup = False
        self.exit_code = None
        self.foreground = self.n.GetForegroundWindow()
        self.input = self.n.input_name()

    def __enter__(self):
        try:
            n = self.n
            name = "HarborTaskbarPreviewQA-" + uuid.uuid4().hex
            self.desktop = n.CreateDesktopW(name, None, None, 0, 0x1ff, None)
            need(self.desktop, "create_private_desktop_failed")
            self.job = n.CreateJobObjectW(None, None)
            need(self.job, "create_owned_job_failed")
            limit = ExtendedJob(); limit.basic.flags = 0x2000
            need(n.SetInformationJobObject(self.job, 9, c.byref(limit), c.sizeof(limit)), "job_limit_failed")
            environment = dict(os.environ)
            environment["LOCALAPPDATA"] = str(self.profile / "LocalAppData")
            environment["APPDATA"] = str(self.profile / "AppData")
            env = c.create_unicode_buffer("\0".join(k+"="+v for k, v in sorted(environment.items(), key=lambda row: row[0].upper()))+"\0\0")
            start = Startup(); start.cb = c.sizeof(start); start.desktop = name
            command = c.create_unicode_buffer(subprocess.list2cmdline([str(self.exe), *self.args]))
            need(n.CreateProcessW(str(self.exe), command, None, None, False, 0x08000000|0x400|4,
                                 env, str(self.exe.parent), c.byref(start), c.byref(self.proc)), "create_owned_process_failed")
            if not n.AssignProcessToJobObject(self.job, self.proc.process):
                n.TerminateProcess(self.proc.process, 97)
                n.WaitForSingleObject(self.proc.process, 3000)
                raise AssertionError("assign_suspended_owned_process_failed")
            need(n.ResumeThread(self.proc.thread) != 0xffffffff, "resume_owned_process_failed")
            n.CloseHandle(self.proc.thread); self.proc.thread = None
            wait(self.ready, "private_panel_not_ready")
            self.guard_desktop()
            return self
        except BaseException:
            self.cleanup()
            raise

    def guard_desktop(self):
        need(self.n.GetForegroundWindow() == self.foreground, "foreground_changed_during_private_test")
        need(self.n.input_name() == self.input, "input_desktop_changed_during_private_test")

    def ready(self):
        n = self.n
        need(n.WaitForSingleObject(self.proc.process, 0) == 258, "owned_panel_exited_early")
        found = []
        @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def visit(hwnd, unused):
            name = c.create_unicode_buffer(160)
            if n.GetClassNameW(hwnd, name, len(name)) and name.value == PANEL_CLASS and n.pid(hwnd) == self.proc.pid:
                found.append(hwnd)
            return True
        c.set_last_error(0)
        ok = n.EnumDesktopWindows(self.desktop, visit, 0)
        need(ok or not found and c.get_last_error() == 0, "private_enumeration_failed")
        need(len(found) <= 1, "multiple_owned_panels")
        if not found:
            return False
        self.hwnd = found[0]
        return n.IsWindowVisible(self.hwnd) and all(n.GetDlgItem(self.hwnd, i) for i in range(7601, 7609))

    def child(self, id_):
        handle = self.n.GetDlgItem(self.hwnd, id_)
        need(handle and self.n.GetParent(handle) == self.hwnd and self.n.pid(handle) == self.proc.pid, "foreign_or_missing_control")
        return handle

    def send(self, hwnd, message, wp=0, lp=0):
        value = c.c_size_t()
        need(self.n.SendMessageTimeoutW(hwnd, message, wp, lp, 2, 1000, c.byref(value)), "owned_message_timeout")
        return value.value

    def text(self, id_):
        text = c.create_unicode_buffer(2048)
        self.send(self.child(id_), 0x000d, len(text), c.addressof(text))
        return text.value

    def check_title(self):
        direct = c.create_unicode_buffer(256)
        message = c.create_unicode_buffer(256)
        need(self.n.GetWindowTextW(self.hwnd, direct, len(direct)) > 0, "native_window_title_empty")
        self.send(self.hwnd, 0x000d, len(message), c.addressof(message))
        need(direct.value == message.value == "任务栏临时自动隐藏与还原", "native_title_readback_mismatch")

    def click(self, id_):
        handle = self.child(id_)
        need(self.n.IsWindowEnabled(handle), "owned_button_disabled")
        self.send(handle, 0x00f5)

    def key(self, key):
        focus_id = self.send(self.hwnd, 0x8000+62)
        need(7601 <= focus_id <= 7608, "owned_focus_missing")
        focus = self.child(focus_id)
        need(self.n.PostMessageW(focus, 0x0100, key, 1), "post_owned_key_down_failed")
        need(self.n.PostMessageW(focus, 0x0101, key, 0xc0000001), "post_owned_key_up_failed")

    def focus(self, id_):
        # Public dialog focus message; no AttachThreadInput/SendInput/global keys.
        self.send(self.hwnd, 0x0028, self.child(id_), 1)
        need(self.send(self.hwnd, 0x8000+62) == id_, "dialog_focus_failed")

    def check_geometry_and_tab(self):
        client = w.RECT()
        need(self.n.GetClientRect(self.hwnd, c.byref(client)), "owned_client_rect_failed")
        boxes = []
        for id_ in range(7601, 7609):
            rect = w.RECT()
            need(self.n.GetWindowRect(self.child(id_), c.byref(rect)), "owned_control_rect_failed")
            points = (w.POINT*2)(w.POINT(rect.left,rect.top),w.POINT(rect.right,rect.bottom))
            self.n.MapWindowPoints(0, self.hwnd, points, 2)
            box = (points[0].x,points[0].y,points[1].x,points[1].y)
            need(0 <= box[0] < box[2] <= client.right and 0 <= box[1] < box[3] <= client.bottom, "control_outside_owned_client")
            for other in boxes:
                need(max(box[0],other[0]) >= min(box[2],other[2]) or max(box[1],other[1]) >= min(box[3],other[3]), "native_control_overlap")
            boxes.append(box)
            need(self.text(id_), "missing_chinese_control_label")
        enabled = [i for i in (PREVIEW, RESTORE, REFRESH, CLOSE) if self.n.IsWindowEnabled(self.child(i))]
        for index, id_ in enumerate(enabled):
            need(self.n.GetNextDlgTabItem(self.hwnd,self.child(id_),False) == self.child(enabled[(index+1)%len(enabled)]), "native_tab_order_wrong")

    def close(self, escape=False, expected=0):
        if escape:
            self.key(27)
        else:
            need(self.n.PostMessageW(self.hwnd, 0x0010, 0, 0), "post_close_failed")
        need(self.n.WaitForSingleObject(self.proc.process, 7000) == 0, "owned_panel_close_timeout")
        code = w.DWORD()
        need(self.n.GetExitCodeProcess(self.proc.process, c.byref(code)), "owned_exit_read_failed")
        self.exit_code = code.value
        need(code.value == expected, "owned_panel_exit_mismatch")
        self.guard_desktop()

    def cleanup(self):
        n = self.n
        if self.proc.process and n.WaitForSingleObject(self.proc.process, 0) == 258:
            self.forced_cleanup = True
            if self.hwnd:
                n.PostMessageW(self.hwnd, 0x0010, 0, 0)
                n.WaitForSingleObject(self.proc.process, 1500)
            if n.WaitForSingleObject(self.proc.process, 0) == 258:
                n.TerminateJobObject(self.job, 98)
                n.WaitForSingleObject(self.proc.process, 3000)
        for handle in (self.proc.thread,self.proc.process,self.job):
            if handle:
                n.CloseHandle(handle)
        self.proc.thread = self.proc.process = self.job = None
        if self.desktop:
            n.CloseDesktop(self.desktop); self.desktop = None

    def __exit__(self, *_):
        self.cleanup()
