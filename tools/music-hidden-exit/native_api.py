"""Local Win32 declarations for an owned private-desktop music fixture."""
import ctypes as c
from ctypes import wintypes as w
import os
from native_policy import Failure, Pending, require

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
