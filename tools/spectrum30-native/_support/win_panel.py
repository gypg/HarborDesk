"""Out-of-process observation of one owned panel on a never-activated desktop."""
from __future__ import annotations

import ctypes as c
from ctypes import wintypes as w
import os
import subprocess
import time
import uuid

from policy import Failure, Pending, raster_levels, require

PANEL_CLASS = "HarborDesk.AudioSpectrumPanel.v1"
START, STOP, STATUS, INFO, GRAPH, HELP = range(4701, 4707)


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


class ThreadEntry(c.Structure):
    _fields_ = [("size", w.DWORD), ("usage", w.DWORD), ("tid", w.DWORD), ("pid", w.DWORD),
                ("base", c.c_long), ("delta", c.c_long), ("flags", w.DWORD)]


class Bitmap(c.Structure):
    _fields_ = [("size", w.DWORD), ("width", c.c_int32), ("height", c.c_int32),
                ("planes", w.WORD), ("bits", w.WORD), ("compression", w.DWORD),
                ("bytes", w.DWORD), ("xppm", c.c_int32), ("yppm", c.c_int32),
                ("used", w.DWORD), ("important", w.DWORD)]


def bind(dll, name, result, *args):
    f = getattr(dll, name)
    f.restype, f.argtypes = result, args
    return f


class Native:
    def __init__(self):
        require(os.name == "nt", "windows_required")
        self.u, self.k, self.g = (c.WinDLL(n, use_last_error=True) for n in ("user32", "kernel32", "gdi32"))
        specs = [
            (self.u, "CreateDesktopW", w.HANDLE, w.LPCWSTR, c.c_void_p, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p),
            (self.u, "CloseDesktop", w.BOOL, w.HANDLE),
            (self.u, "EnumDesktopWindows", w.BOOL, w.HANDLE, c.c_void_p, w.LPARAM),
            (self.u, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD)),
            (self.u, "GetClassNameW", c.c_int, w.HWND, w.LPWSTR, c.c_int),
            (self.u, "GetForegroundWindow", w.HWND),
            (self.u, "GetDlgItem", w.HWND, w.HWND, c.c_int),
            (self.u, "GetParent", w.HWND, w.HWND),
            (self.u, "IsWindow", w.BOOL, w.HWND),
            (self.u, "IsWindowVisible", w.BOOL, w.HWND),
            (self.u, "IsWindowEnabled", w.BOOL, w.HWND),
            (self.u, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM),
            (self.u, "SendMessageTimeoutW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t)),
            (self.u, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT)),
            (self.u, "GetDC", w.HDC, w.HWND),
            (self.u, "ReleaseDC", c.c_int, w.HWND, w.HDC),
            (self.u, "PrintWindow", w.BOOL, w.HWND, w.HDC, w.UINT),
            (self.u, "RedrawWindow", w.BOOL, w.HWND, c.c_void_p, w.HANDLE, w.UINT),
            (self.u, "GetSysColor", w.DWORD, c.c_int),
            (self.u, "ShowWindowAsync", w.BOOL, w.HWND, c.c_int),
            (self.g, "CreateCompatibleDC", w.HDC, w.HDC),
            (self.g, "CreateDIBSection", w.HBITMAP, w.HDC, c.c_void_p, w.UINT, c.POINTER(c.c_void_p), w.HANDLE, w.DWORD),
            (self.g, "SelectObject", w.HANDLE, w.HDC, w.HANDLE),
            (self.g, "DeleteObject", w.BOOL, w.HANDLE),
            (self.g, "DeleteDC", w.BOOL, w.HDC),
            (self.g, "BitBlt", w.BOOL, w.HDC, c.c_int, c.c_int, c.c_int, c.c_int, w.HDC, c.c_int, c.c_int, w.DWORD),
            (self.k, "CreateProcessW", w.BOOL, w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process)),
            (self.k, "CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR),
            (self.k, "SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD),
            (self.k, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE),
            (self.k, "TerminateJobObject", w.BOOL, w.HANDLE, w.UINT),
            (self.k, "TerminateProcess", w.BOOL, w.HANDLE, w.UINT),
            (self.k, "ResumeThread", w.DWORD, w.HANDLE),
            (self.k, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD),
            (self.k, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD)),
            (self.k, "CloseHandle", w.BOOL, w.HANDLE),
            (self.k, "CreateToolhelp32Snapshot", w.HANDLE, w.DWORD, w.DWORD),
            (self.k, "Thread32First", w.BOOL, w.HANDLE, c.POINTER(ThreadEntry)),
            (self.k, "Thread32Next", w.BOOL, w.HANDLE, c.POINTER(ThreadEntry)),
            (self.k, "OpenThread", w.HANDLE, w.DWORD, w.BOOL, w.DWORD),
            (self.k, "LocalFree", w.HANDLE, w.HANDLE),
        ]
        for dll, name, result, *args in specs:
            setattr(self, name, bind(dll, name, result, *args))
        self.GetThreadDescription = bind(self.k, "GetThreadDescription", c.c_int32, w.HANDLE, c.POINTER(c.c_void_p))
    def pid(self, hwnd):
        pid = w.DWORD()
        self.GetWindowThreadProcessId(hwnd, c.byref(pid))
        return pid.value
    def capture_threads(self, pid):
        snapshot = self.CreateToolhelp32Snapshot(4, 0)
        require(snapshot not in (None, c.c_void_p(-1).value), "thread_snapshot_failed")
        found, count = [], 0
        try:
            item = ThreadEntry(); item.size = c.sizeof(item)
            has = self.Thread32First(snapshot, c.byref(item))
            require(bool(has), "thread_snapshot_empty")
            while has:
                if item.pid == pid:
                    count += 1
                    handle = self.OpenThread(0x0800, False, item.tid)
                    if not handle and c.get_last_error() == 87:
                        has = self.Thread32Next(snapshot, c.byref(item))
                        continue  # A thread in the snapshot already exited.
                    require(bool(handle), "owned_thread_description_unavailable")
                    try:
                        raw = c.c_void_p()
                        hr = self.GetThreadDescription(handle, c.byref(raw))
                        require(hr >= 0, "owned_thread_description_failed")
                        try:
                            name = c.wstring_at(raw) if raw.value else ""
                            if name == "harbor-render-spectrum":
                                found.append(item.tid)
                        finally:
                            if raw.value:
                                self.LocalFree(raw)
                    finally:
                        self.CloseHandle(handle)
                has = self.Thread32Next(snapshot, c.byref(item))
            require(count > 0, "owned_process_has_no_observable_threads")
            return found
        finally:
            self.CloseHandle(snapshot)


class Panel:
    def __init__(self, exe, args, environment):
        self.native = Native()
        self.exe, self.args, self.environment = exe, args, environment
        self.desktop = self.job = None
        self.proc = Process()
        self.hwnd = None
        self.forced_cleanup = False
        self.exit_code = None
        self.foreground = self.native.GetForegroundWindow()
        self.capture_method = None
    def __enter__(self):
        n = self.native
        try:
            name = "HarborSpectrumDeviceQA-" + uuid.uuid4().hex
            self.desktop = n.CreateDesktopW(name, None, None, 0, 0x0001 | 0x0002 | 0x0004 | 0x0040 | 0x0080, None)
            require(bool(self.desktop), "create_private_desktop_failed")
            self.job = n.CreateJobObjectW(None, None)
            require(bool(self.job), "create_owned_job_failed")
            limits = ExtendedJob(); limits.basic.flags = 0x2000
            require(n.SetInformationJobObject(self.job, 9, c.byref(limits), c.sizeof(limits)), "configure_owned_job_failed")
            startup = Startup(); startup.cb = c.sizeof(startup)
            startup.desktop, startup.flags, startup.show = name, 1, 4
            command = c.create_unicode_buffer(subprocess.list2cmdline([str(self.exe), *self.args]))
            env = c.create_unicode_buffer("\0".join(k + "=" + v for k, v in sorted(self.environment.items(), key=lambda e: e[0].upper())) + "\0\0")
            require(n.CreateProcessW(str(self.exe), command, None, None, False, 0x08000000 | 0x400 | 4, env, str(self.exe.parent), c.byref(startup), c.byref(self.proc)), "create_owned_panel_failed")
            if not n.AssignProcessToJobObject(self.job, self.proc.process):
                n.TerminateProcess(self.proc.process, 1)
                n.WaitForSingleObject(self.proc.process, 3000)
                raise Failure("assign_suspended_owned_panel_job_failed")
            require(n.ResumeThread(self.proc.thread) != 0xffffffff, "resume_owned_panel_failed")
            n.CloseHandle(self.proc.thread); self.proc.thread = None
            self.wait(self.ready, "native_panel_controls_not_ready", seconds=7)
            self.wait(lambda: bool(n.IsWindowVisible(self.hwnd)), "owned_private_panel_not_shown", seconds=3)
            return self
        except BaseException:
            self.close()
            raise
    def guard(self):
        require(self.native.GetForegroundWindow() == self.foreground, "input_foreground_changed")
        if self.proc.process:
            require(self.native.WaitForSingleObject(self.proc.process, 0) == 258, "owned_panel_exited_early")
    def ready(self):
        n = self.native
        found = []
        @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def visit(hwnd, unused):
            name = c.create_unicode_buffer(256)
            if n.GetClassNameW(hwnd, name, len(name)) and name.value == PANEL_CLASS and n.pid(hwnd) == self.proc.pid:
                found.append(hwnd)
            return True
        c.set_last_error(0)
        enumerated = n.EnumDesktopWindows(self.desktop, visit, 0)
        error = c.get_last_error()
        # A fresh desktop with no windows returns FALSE / ERROR_SUCCESS on
        # Windows 10. Wait for creation; keep actual access/handle errors fatal.
        require(enumerated or not found and error == 0, f"enumerate_private_windows_failed:{error}")
        require(len(found) <= 1, "multiple_owned_spectrum_windows")
        if not found:
            return False
        self.hwnd = found[0]
        return all((child := n.GetDlgItem(self.hwnd, id_)) and n.GetParent(child) == self.hwnd and n.pid(child) == self.proc.pid for id_ in range(4701, 4707))
    def wait(self, predicate, reason, *, seconds=3, feed=None):
        deadline = time.monotonic() + seconds
        unavailable = None
        while True:
            self.guard()
            if feed:
                feed()
            try:
                if predicate():
                    return
                unavailable = None
            except Pending as error:
                if str(error) != "private_graph_readback_not_observable":
                    raise
                unavailable = error
            if time.monotonic() >= deadline:
                if unavailable:
                    raise unavailable
                raise Failure(reason)
            time.sleep(.01)
    def child(self, id_):
        handle = self.native.GetDlgItem(self.hwnd, id_)
        require(handle and self.native.GetParent(handle) == self.hwnd and self.native.pid(handle) == self.proc.pid, "foreign_or_missing_native_control")
        return handle
    def text(self, id_):
        # WM_GETTEXT with a timeout, limited to an owned same-integrity control.
        text = c.create_unicode_buffer(1024)
        out = c.c_size_t()
        require(self.native.SendMessageTimeoutW(self.child(id_), 0x000d, len(text), c.addressof(text), 2, 500, c.byref(out)), "owned_control_text_timeout")
        return text.value
    def click(self, id_):
        child = self.child(id_)
        require(self.native.IsWindowEnabled(child), "owned_button_not_enabled")
        require(self.native.PostMessageW(child, 0x00f5, 0, 0), "post_owned_button_failed")
    def threads(self):
        return self.native.capture_threads(self.proc.pid)
    def levels(self):
        n, graph = self.native, self.child(GRAPH)
        rect = w.RECT()
        require(n.GetClientRect(graph, c.byref(rect)), "graph_rect_failed")
        width, height = rect.right, rect.bottom
        require(48 <= width <= 4096 and 16 <= height <= 4096, "graph_capture_size_limit")
        # Force only the owned graph's pending paint to finish before readback;
        # ShowWindow can precede its first WM_PAINT on a fresh private desktop.
        require(n.RedrawWindow(graph, None, None, 0x0001 | 0x0100), "owned_graph_redraw_failed")
        dc = n.GetDC(graph)
        require(bool(dc), "owned_graph_dc_failed")
        mem = bitmap = old = None
        try:
            mem = n.CreateCompatibleDC(dc)
            require(bool(mem), "owned_graph_memory_dc_failed")
            info = Bitmap(); info.size, info.width, info.height, info.planes, info.bits = c.sizeof(info), width, -height, 1, 32
            bits = c.c_void_p()
            bitmap = n.CreateDIBSection(dc, c.byref(info), 0, c.byref(bits), None, 0)
            require(bitmap and bits.value, "owned_graph_dib_failed")
            old = n.SelectObject(mem, bitmap)
            colors = [n.GetSysColor(i) for i in (5, 13, 8)]
            # No screenshot or PCM file is written. Require actual baseline and
            # system background before accepting either offscreen readback.
            methods = list(dict.fromkeys([self.capture_method, "printwindow", "owned_window_dc"]))
            methods = [method for method in methods if method]
            for method in methods:
                c.memset(bits, 0xa5, width * height * 4)
                ok = n.PrintWindow(graph, mem, 3) if method == "printwindow" else n.BitBlt(mem, 0, 0, width, height, dc, 0, 0, 0x00cc0020)
                if not ok:
                    continue
                try:
                    levels = raster_levels(width, height, c.string_at(bits, width * height * 4), *colors)
                    self.capture_method = method
                    return levels
                except Failure:
                    continue
            raise Pending("private_graph_readback_not_observable")
        finally:
            if old:
                n.SelectObject(mem, old)
            if bitmap:
                n.DeleteObject(bitmap)
            if mem:
                n.DeleteDC(mem)
            n.ReleaseDC(graph, dc)
    def hide(self):
        require(self.native.ShowWindowAsync(self.hwnd, 0), "hide_owned_panel_failed")
        self.wait(lambda: not self.native.IsWindowVisible(self.hwnd), "owned_panel_not_hidden")
    def show(self):
        require(self.native.ShowWindowAsync(self.hwnd, 4), "show_owned_panel_failed")
        self.wait(lambda: bool(self.native.IsWindowVisible(self.hwnd)), "owned_panel_not_restored")
    def close(self):
        n = self.native
        try:
            if self.proc.process:
                if self.hwnd and n.IsWindow(self.hwnd) and n.pid(self.hwnd) == self.proc.pid:
                    out = c.c_size_t()
                    n.SendMessageTimeoutW(self.hwnd, 0x0010, 0, 0, 2, 2000, c.byref(out))
                if n.WaitForSingleObject(self.proc.process, 3000) == 258:
                    self.forced_cleanup = True
                    require(n.TerminateJobObject(self.job, 1), "terminate_owned_job_failed")
                    require(n.WaitForSingleObject(self.proc.process, 3000) == 0, "owned_process_did_not_exit")
                code = w.DWORD()
                require(n.GetExitCodeProcess(self.proc.process, c.byref(code)), "owned_exit_code_unavailable")
                self.exit_code = code.value
        finally:
            for handle in (self.proc.thread, self.proc.process, self.job):
                if handle:
                    n.CloseHandle(handle)
            self.proc = Process(); self.job = None
            if self.desktop:
                closed = n.CloseDesktop(self.desktop)
                self.desktop = None
                require(closed, "private_desktop_still_in_use")
    def __exit__(self, *unused):
        self.close()
