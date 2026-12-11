"""Owned opaque windows on the parent's NON-INPUT private desktop only."""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path

from native import OwnedWindow, Win32, bind
from provenance import Rect, check_geometry, compare_owned, sample_own_paint


LRESULT = c.c_ssize_t
WNDPROC = c.WINFUNCTYPE(LRESULT, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
COMPLETED_CASES = []


class WndClass(c.Structure):
    _fields_ = [("size", w.UINT), ("style", w.UINT), ("proc", WNDPROC),
                ("cls_extra", c.c_int), ("wnd_extra", c.c_int), ("instance", w.HINSTANCE),
                ("icon", w.HICON), ("cursor", w.HANDLE), ("brush", w.HBRUSH),
                ("menu", w.LPCWSTR), ("name", w.LPCWSTR), ("small_icon", w.HICON)]


class Paint(c.Structure):
    _fields_ = [("dc", w.HDC), ("erase", w.BOOL), ("rect", w.RECT),
                ("restore", w.BOOL), ("update", w.BOOL), ("reserved", c.c_ubyte * 32)]


class BitmapInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("width", w.LONG), ("height", w.LONG),
                ("planes", w.WORD), ("bits", w.WORD), ("compression", w.DWORD),
                ("image_size", w.DWORD), ("xppm", w.LONG), ("yppm", w.LONG),
                ("used", w.DWORD), ("important", w.DWORD), ("palette", w.DWORD * 1)]


def need(value, label):
    if not value:
        raise AssertionError(label)


class Fixture:
    def __init__(self):
        self.api = a = Win32()
        self.frame, self.error, self.windows = 0, None, []
        self.default = bind(a.u, "DefWindowProcW", LRESULT, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
        self.begin = bind(a.u, "BeginPaint", w.HDC, w.HWND, c.POINTER(Paint))
        self.end = bind(a.u, "EndPaint", w.BOOL, w.HWND, c.POINTER(Paint))
        self.fill = bind(a.u, "FillRect", c.c_int, w.HDC, c.POINTER(w.RECT), w.HBRUSH)
        self.brush = bind(a.g, "CreateSolidBrush", w.HBRUSH, w.DWORD)
        self.create = bind(a.u, "CreateWindowExW", w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD,
                           c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU, w.HINSTANCE, c.c_void_p)
        self.destroy = bind(a.u, "DestroyWindow", w.BOOL, w.HWND)
        self.setpos = bind(a.u, "SetWindowPos", w.BOOL, w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
        self.setregion = bind(a.u, "SetWindowRgn", c.c_int, w.HWND, w.HANDLE, w.BOOL)
        self.show = bind(a.u, "ShowWindow", w.BOOL, w.HWND, c.c_int)
        self.update = bind(a.u, "UpdateWindow", w.BOOL, w.HWND)
        self.invalidate = bind(a.u, "InvalidateRect", w.BOOL, w.HWND, c.c_void_p, w.BOOL)
        self.send = bind(a.u, "SendMessageTimeoutW", LRESULT, w.HWND, w.UINT, w.WPARAM, w.LPARAM,
                         w.UINT, w.UINT, c.POINTER(c.c_size_t))
        self.memdc = bind(a.g, "CreateCompatibleDC", w.HDC, w.HDC)
        self.deletedc = bind(a.g, "DeleteDC", w.BOOL, w.HDC)
        self.select = bind(a.g, "SelectObject", w.HANDLE, w.HDC, w.HANDLE)
        self.dib = bind(a.g, "CreateDIBSection", w.HBITMAP, w.HDC, c.POINTER(BitmapInfo), w.UINT,
                        c.POINTER(c.c_void_p), w.HANDLE, w.DWORD)
        self.flush = bind(a.g, "GdiFlush", w.BOOL)
        self.resources = bind(a.u, "GetGuiResources", w.DWORD, w.HANDLE, w.DWORD)
        self.current = bind(a.k, "GetCurrentProcess", w.HANDLE)
        self.instance = bind(a.k, "GetModuleHandleW", w.HMODULE, w.LPCWSTR)(None)
        self.unregister = bind(a.u, "UnregisterClassW", w.BOOL, w.LPCWSTR, w.HINSTANCE)
        self.name = "HarborQA.RoiProvenance." + str(os.getpid())

        @WNDPROC
        def proc(hwnd, message, wp, lp):
            try:
                if message == 0xF:
                    paint = Paint()
                    dc = self.begin(hwnd, c.byref(paint))
                    try:
                        self.draw(hwnd, dc)
                    finally:
                        self.end(hwnd, c.byref(paint))
                    return 0
                if message == 0x318:  # WM_PRINTCLIENT, only our owned memory HDC
                    self.draw(hwnd, wp)
                    return 0
                if message == 2:
                    return 0
                return self.default(hwnd, message, wp, lp)
            except Exception as exc:
                self.error = type(exc).__name__
                return 0

        self.proc = proc
        wc = WndClass()
        wc.size, wc.proc, wc.instance, wc.name = c.sizeof(wc), proc, self.instance, self.name
        need(bind(a.u, "RegisterClassExW", w.WORD, c.POINTER(WndClass))(c.byref(wc)), "register_class")

    def draw(self, hwnd, dc):
        client = w.RECT()
        need(self.api.client(hwnd, c.byref(client)), "paint_client")
        for rect, color in [(client, 0x00563412), (w.RECT(70, 20, 82, 32), 0x00EEEEEE if self.frame % 2 else 0x00111111)]:
            brush = self.brush(color)
            need(brush, "paint_brush")
            try:
                need(self.fill(dc, c.byref(rect), brush), "paint_fill")
            finally:
                self.api.delete(brush)

    def add(self, *, decorated=False, x=40, y=40, width=160, height=100):
        style = 0x00CF0000 if decorated else 0x80000000
        hwnd = self.create(0x08000080, self.name, "", style, x, y, width, height, None, None, self.instance, None)
        need(hwnd, "create_window")
        self.windows.append(hwnd)
        self.full_region(hwnd)
        self.show(hwnd, 4)  # SW_SHOWNOACTIVATE on the non-input desktop
        self.update(hwnd)
        return hwnd, OwnedWindow(self.api, hwnd)

    def full_region(self, hwnd):
        rect = w.RECT()
        need(self.api.window(hwnd, c.byref(rect)), "region_window")
        region = self.api.new_region(0, 0, rect.right - rect.left, rect.bottom - rect.top)
        need(region, "full_region_create")
        if not self.setregion(hwnd, region, False):
            self.api.delete(region)
            raise AssertionError("set_full_region")

    def hole(self, hwnd, box):
        region = self.api.new_region(0, 0, 160, 100)
        hole = self.api.new_region(*box.values())
        need(region and hole, "hole_regions")
        try:
            need(self.api.combine(region, region, hole, 4), "subtract_hole")
            if not self.setregion(hwnd, region, False):
                raise AssertionError("set_hole")
            region = None  # USER32 owns it
        finally:
            self.api.delete(hole)
            if region:
                self.api.delete(region)

    def render(self, hwnd, roi):
        client = w.RECT()
        need(self.api.client(hwnd, c.byref(client)), "print_client")
        dc, bitmap, previous = self.memdc(None), None, None
        need(dc, "owned_memory_dc")
        try:
            info = BitmapInfo()
            info.size, info.width, info.height = 40, client.right, -client.bottom
            info.planes, info.bits = 1, 32
            pointer = c.c_void_p()
            bitmap = self.dib(dc, c.byref(info), 0, c.byref(pointer), None, 0)
            need(bitmap and pointer.value, "owned_dib")
            previous = self.select(dc, bitmap)
            need(previous and previous != c.c_void_p(-1).value, "select_owned_dib")
            result = c.c_size_t()
            need(self.send(hwnd, 0x318, dc, 4, 2, 1500, c.byref(result)), "owned_print_timeout")
            need(self.flush(), "gdi_flush")
            need(self.error is None, "wndproc_error")
            return b"".join(c.string_at(pointer.value + (y * client.right + roi.left) * 4, roi.width * 4)
                            for y in range(roi.top, roi.bottom))
        finally:
            if previous:
                self.select(dc, previous)
            if bitmap:
                self.api.delete(bitmap)
            need(self.deletedc(dc), "release_owned_memory_dc")

    def paint(self, hwnd, frame):
        self.frame = frame
        need(self.invalidate(hwnd, None, False), "invalidate_owned")
        self.update(hwnd)

    def close(self):
        for hwnd in reversed(self.windows):
            need(self.destroy(hwnd), "destroy_owned_window")
        self.windows.clear()
        need(self.unregister(self.name, self.instance), "unregister_class")


def desktop_name(api, handle):
    get = bind(api.u, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
    buffer, used = c.create_unicode_buffer(256), w.DWORD()
    need(get(handle, 2, buffer, c.sizeof(buffer), c.byref(used)), "desktop_name")
    return buffer.value


def run():
    a = Win32()
    expected = os.environ.get("HARBOR_ROI_DESKTOP", "")
    need(expected.startswith("HarborRoiFixture-"), "parent_desktop_required")
    # CPython STARTUPINFO doesn't forward lpDesktop. Attach this new, windowless
    # main thread explicitly; SetThreadDesktop never switches the input desktop.
    owned_desktop = bind(a.u, "OpenDesktopW", w.HANDLE, w.LPCWSTR, w.DWORD, w.BOOL, w.DWORD)(
        expected, 0, False, 0x10000000)
    need(owned_desktop, "open_parent_desktop")
    need(bind(a.u, "SetThreadDesktop", w.BOOL, w.HANDLE)(owned_desktop), "attach_private_thread")
    need(bind(a.u, "SetProcessDpiAwarenessContext", w.BOOL, c.c_void_p)(c.c_void_p(-4)), "physical_dpi_context")
    thread_desktop = bind(a.u, "GetThreadDesktop", w.HANDLE, w.DWORD)
    input_desktop = bind(a.u, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
    close_desktop = bind(a.u, "CloseDesktop", w.BOOL, w.HANDLE)
    foreground = bind(a.u, "GetForegroundWindow", w.HWND)
    need(desktop_name(a, thread_desktop(a.thread_id())) == expected, "private_thread_desktop")
    original_input = input_desktop(0, False, 1)
    need(original_input, "input_desktop_readonly")
    input_name, original_foreground = desktop_name(a, original_input), foreground()
    close_desktop(original_input)
    need(input_name != expected, "must_not_be_input_desktop")
    resources = bind(a.u, "GetGuiResources", w.DWORD, w.HANDLE, w.DWORD)
    current = bind(a.k, "GetCurrentProcess", w.HANDLE)()
    counts = lambda: [resources(current, flag) for flag in (0, 1)]
    initial_resources = counts()
    # Exercise the same caption/nonclient and bitmap paths once before the
    # measured lifetime: USER32/theme can lazily allocate process GDI caches.
    # Both initial and warmed counts are retained; measured cycles must plateau.
    warmup = Fixture()
    warm_hwnd, warm_target = warmup.add()
    check_geometry(warm_target, Rect(10, 10, 20, 20))
    warmup.render(warm_hwnd, Rect(5, 5, 15, 15))
    warmup.hole(warm_hwnd, Rect(50, 25, 51, 26))
    check_geometry(warm_target, Rect(45, 20, 55, 30))
    warm_caption, warm_decorated = warmup.add(decorated=True, x=320, width=190, height=150)
    warmup.render(warm_caption, Rect(5, 5, 15, 15))
    check_geometry(warm_decorated, Rect(5, 5, 15, 15))
    warm_cover, _ = warmup.add(x=52, y=52, width=1, height=1)
    check_geometry(warm_target, Rect(10, 10, 20, 20))
    warmup.close()
    baseline = counts()
    fixture = Fixture()
    cases = COMPLETED_CASES

    def record(name, details, condition):
        cases.append({"case": name, "qa_pass": bool(condition), "details": details,
                      "process_gdi_user_counts": counts()})
        need(condition, name)

    try:
        hwnd, target = fixture.add()
        roi, control = Rect(10, 10, 110, 50), Rect(12, 12, 28, 28)
        render = lambda r: fixture.render(hwnd, r)
        first = sample_own_paint(target, roi, render)
        second = sample_own_paint(target, roi, render)
        stable = compare_owned([first, second])
        record("static_owned_pattern", {"samples": [first, second], "comparison": stable}, stable["changes"] == 0)
        # Independent expected byte pattern verifies that WM_PRINTCLIENT didn't
        # return a blank/unchanged bitmap. GDI's unused alpha byte is zero.
        expected_pixels = b"".join((b"\x11\x11\x11\x00" if 70 <= x < 82 and 20 <= y < 32
                                     else b"\x56\x34\x12\x00") for y in range(10, 50) for x in range(10, 110))
        record("fixed_pattern_readback", {"expected_sha256": hashlib.sha256(expected_pixels).hexdigest()},
               first["sha256"] == hashlib.sha256(expected_pixels).hexdigest())
        changed, controls = [], []
        for frame in (0, 1, 2):
            fixture.paint(hwnd, frame)
            changed.append(sample_own_paint(target, roi, render))
            controls.append(sample_own_paint(target, control, render))
        local, quiet = compare_owned(changed), compare_owned(controls)
        record("local_animation_and_static_control", {"animation": local, "control": quiet,
               "animation_samples": changed, "control_samples": controls}, local["changes"] == 2 and quiet["changes"] == 0)
        pinned = Rect(*first["geometry"]["screen_roi"])
        need(fixture.setpos(hwnd, None, 60, 55, 0, 0, 0x15), "move_owned_window")
        stale = check_geometry(target, roi, expected_screen=pinned)
        fresh = check_geometry(target, roi)
        record("stale_screen_roi_after_move", {"stale": stale, "fresh": fresh},
               stale["reason"] == "screen_roi_mismatch" and fresh["geometry_verified_at_checks"])
        during = check_geometry(target, roi, _checkpoint=lambda: need(
            fixture.setpos(hwnd, None, 61, 55, 0, 0, 0x15), "inflight_move"))
        record("inflight_one_pixel_move", during, during["reason"] == "geometry_changed_during_check")
        during_render = sample_own_paint(target, roi, render, _checkpoint=lambda: need(
            fixture.setpos(hwnd, None, 62, 55, 0, 0, 0x15), "render_move"))
        record("move_during_owned_render_discards_hash", during_render,
               not during_render["usable"] and during_render["sha256"] is None)
        # Four corners still hit; a one-pixel central hole must invalidate ROI.
        fixture.hole(hwnd, Rect(50, 25, 51, 26))
        g = target.snapshot()
        screen = g.screen(roi)
        corners = all(target.point_is_target(x, y) for x in (screen.left, screen.right - 1)
                      for y in (screen.top, screen.bottom - 1))
        hole = sample_own_paint(target, roi, lambda _: (_ for _ in ()).throw(AssertionError("must_not_render_hole")))
        hole_hit = target.point_is_target(g.client_screen.left + 50, g.client_screen.top + 25)
        record("one_pixel_region_hole_with_four_good_corners", {"four_corners_hit": corners,
               "hole_hit_is_target": hole_hit, "sample": hole}, corners and not hole_hit
               and hole["geometry"]["reason"] == "window_region_excludes_roi")
        fixture.full_region(hwnd)
        cover, _ = fixture.add(x=screen.left + 48, y=screen.top + 16, width=1, height=1)
        covered = check_geometry(target, roi)
        record("one_pixel_owned_overlay_stops_at_non_target", covered,
               covered["reason"] == "non_target_hit" and covered["non_target_hit"]
               and covered["points_checked"] < roi.width * roi.height)
        fixture.show(cover, 0)
        restored = check_geometry(target, roi)
        record("overlay_removed_recovers", restored, restored["geometry_verified_at_checks"])
        # Window-region coordinates are relative to the WHOLE window. A caption
        # makes the client/window origin offset real, rather than a fake model.
        caption, decorated = fixture.add(decorated=True, x=320, y=40, width=190, height=150)
        caption_check = check_geometry(decorated, Rect(5, 5, 15, 15))
        cg = decorated.snapshot()
        record("nonclient_offset_client_to_screen", caption_check,
               caption_check["geometry_verified_at_checks"] and cg.window.top != cg.client_screen.top)
        fixture.show(caption, 0)
        hidden = check_geometry(decorated, Rect(5, 5, 15, 15))
        record("hidden_window_rejected", hidden, hidden["reason"] == "target_not_visible")
        need(fixture.error is None, "callback_errors")
    finally:
        fixture.close()
    after = counts()
    record("native_resources_released_after_warmup", {"cold": initial_resources, "before": baseline, "after": after},
           after == baseline)
    repeated = Fixture()
    repeat_hwnd, _ = repeated.add(decorated=True, width=190, height=150)
    repeated.render(repeat_hwnd, Rect(5, 5, 15, 15))
    repeated.close()
    repeat_after = counts()
    record("second_lifetime_has_no_resource_growth", {"before": baseline, "after": repeat_after},
           repeat_after == baseline)
    current_input = input_desktop(0, False, 1)
    need(current_input, "final_input_desktop")
    try:
        unchanged = desktop_name(a, current_input) == input_name and foreground() == original_foreground
    finally:
        close_desktop(current_input)
    need(unchanged, "physical_context_changed")
    return {"schema": 1, "result": "fixture_pass_cleanup_pending", "cases": cases,
            "private_desktop": True, "physical_context_unchanged": unchanged,
            "physical_screen_capture": False, "desktop_pixels_read": 0,
            "pixel_source": "owned_wm_printclient_dib", "dock_launched": False,
            "composition_provenance": "not_tested", "r2_attribution": "unresolved"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", required=True, type=Path)
    args = parser.parse_args()
    try:
        report = run()
        code = 0
    except Exception as exc:
        report = {"schema": 1, "result": "fixture_failed", "error_type": type(exc).__name__,
                  "error_code": str(exc) if isinstance(exc, AssertionError) else "native_failure",
                  "completed_cases": COMPLETED_CASES,
                  "r2_attribution": "unresolved", "composition_provenance": "not_tested"}
        code = 1
    with args.report.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2, allow_nan=False)
        output.write("\n")
    print(json.dumps({"result": report["result"], "cases": len(report.get("cases", []))}))
    raise SystemExit(code)
