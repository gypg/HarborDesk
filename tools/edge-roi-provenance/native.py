"""Public USER32/GDI geometry, restricted to self or a live Popen-owned child.

No screen DC, PrintWindow, DXGI capture, enumeration of foreign windows, process
memory access, input synthesis, or desktop switching is used here.
"""
from __future__ import annotations

import ctypes as c
from ctypes import wintypes as w
import hashlib
import os
from provenance import Geometry, Rect, TargetError


def bind(dll, name, result, *arguments):
    proc = getattr(dll, name)
    proc.restype, proc.argtypes = result, list(arguments)
    return proc


class Win32:
    def __init__(self):
        self.u = c.WinDLL("user32", use_last_error=True)
        self.g = c.WinDLL("gdi32", use_last_error=True)
        self.k = c.WinDLL("kernel32", use_last_error=True)
        PRect, PPoint = c.POINTER(w.RECT), c.POINTER(w.POINT)
        self.client = bind(self.u, "GetClientRect", w.BOOL, w.HWND, PRect)
        self.window = bind(self.u, "GetWindowRect", w.BOOL, w.HWND, PRect)
        self.to_screen = bind(self.u, "ClientToScreen", w.BOOL, w.HWND, PPoint)
        self.owner = bind(self.u, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
        self.visible = bind(self.u, "IsWindowVisible", w.BOOL, w.HWND)
        self.iconic = bind(self.u, "IsIconic", w.BOOL, w.HWND)
        self.dpi = bind(self.u, "GetDpiForWindow", w.UINT, w.HWND)
        self.at = bind(self.u, "WindowFromPoint", w.HWND, w.POINT)
        self.get_region = bind(self.u, "GetWindowRgn", c.c_int, w.HWND, w.HANDLE)
        self.new_region = bind(self.g, "CreateRectRgn", w.HANDLE, c.c_int, c.c_int, c.c_int, c.c_int)
        self.combine = bind(self.g, "CombineRgn", c.c_int, w.HANDLE, w.HANDLE, w.HANDLE, c.c_int)
        self.region_data = bind(self.g, "GetRegionData", w.DWORD, w.HANDLE, w.DWORD, c.c_void_p)
        self._delete = bind(self.g, "DeleteObject", w.BOOL, w.HANDLE)
        self.process_id = bind(self.k, "GetProcessId", w.DWORD, w.HANDLE)
        self.wait = bind(self.k, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
        self.thread_id = bind(self.k, "GetCurrentThreadId", w.DWORD)
        self.dpi_context = bind(self.u, "GetThreadDpiAwarenessContext", c.c_void_p)
        self.awareness = bind(self.u, "GetAwarenessFromDpiAwarenessContext", c.c_int, c.c_void_p)

    def delete(self, handle):
        if not self._delete(handle):
            raise TargetError("gdi_object_release_failed")
        return True


class OwnedWindow:
    """The child process HANDLE is retained by the supplied Popen object.

    A numeric PID alone is not accepted for another process. Self callers must
    own the HWND on the calling thread. Non-target point results are discarded.
    The caller must serialize target destruction with checks; endpoint checks
    do not promise identity/occlusion continuity between calls.
    """
    def __init__(self, api, hwnd, *, child=None):
        self.api, self.hwnd, self.child = api, hwnd, child
        if api.awareness(api.dpi_context()) != 2:
            raise TargetError("per_monitor_dpi_context_required")
        self.pid = os.getpid() if child is None else child.pid
        self.tid = self._identity()
        if child is None and self.tid != api.thread_id():
            raise TargetError("self_window_must_be_on_calling_thread")

    def _identity(self):
        if self.child is not None:
            if (self.child.poll() is not None
                    or self.api.process_id(int(self.child._handle)) != self.pid
                    or self.api.wait(int(self.child._handle), 0) != 258):
                raise TargetError("owned_process_exited")
        pid = w.DWORD()
        tid = self.api.owner(self.hwnd, c.byref(pid))
        if not tid or pid.value != self.pid:
            raise TargetError("target_identity_changed")
        return tid

    def _region(self):
        region = self.api.new_region(0, 0, 0, 0)
        if not region:
            raise TargetError("region_allocation_failed")
        if self.api.get_region(self.hwnd, region) == 0:
            self.api.delete(region)
            raise TargetError("region_unknown_or_absent")
        return region

    def snapshot(self):
        if self._identity() != self.tid:
            raise TargetError("target_identity_changed")
        client, outer = w.RECT(), w.RECT()
        if not self.api.client(self.hwnd, c.byref(client)) or not self.api.window(self.hwnd, c.byref(outer)):
            raise TargetError("geometry_query_failed")
        a, b = w.POINT(client.left, client.top), w.POINT(client.right, client.bottom)
        if not self.api.to_screen(self.hwnd, c.byref(a)) or not self.api.to_screen(self.hwnd, c.byref(b)):
            raise TargetError("client_mapping_failed")
        region = self._region()
        try:
            size = self.api.region_data(region, 0, None)
            if not 32 <= size <= 4_194_304:
                raise TargetError("invalid_region_data_size")
            data = c.create_string_buffer(size)
            if self.api.region_data(region, size, data) != size:
                raise TargetError("region_query_failed")
            digest = hashlib.sha256(data.raw).hexdigest()
        finally:
            self.api.delete(region)
        return Geometry(Rect(outer.left, outer.top, outer.right, outer.bottom),
                        Rect(client.left, client.top, client.right, client.bottom),
                        Rect(a.x, a.y, b.x, b.y), int(self.api.dpi(self.hwnd)), digest,
                        bool(self.api.visible(self.hwnd) and not self.api.iconic(self.hwnd)))

    def region_covers(self, geometry, screen):
        region = self._region()
        local = screen.offset(-geometry.window.left, -geometry.window.top)
        wanted = self.api.new_region(*local.values())
        if not wanted:
            self.api.delete(region)
            raise TargetError("region_allocation_failed")
        try:
            # RGN_DIFF: every pixel in the ROI must belong to the window region.
            result = self.api.combine(wanted, wanted, region, 4)
            if not result:
                raise TargetError("region_difference_failed")
            return result == 1  # NULLREGION (not an API failure)
        finally:
            self.api.delete(wanted)
            self.api.delete(region)

    def point_is_target(self, x, y):
        # Do not query anything about the returned non-target HWND.
        return self.api.at(w.POINT(x, y)) == self.hwnd
