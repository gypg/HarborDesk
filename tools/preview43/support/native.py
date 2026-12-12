"""Owned HWND operations; uses only the vendored standard-library QA support."""
from __future__ import annotations

import contextlib
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sandbox as s

need, until = s.require, s.wait_for
DOCK = "HarborDesk.IndependentDock.Interactive"
ICONS = "HarborDesk.DesktopIcons.v1"
TASKBAR = "HarborDesk.TaskbarPreview.Development.v1"
GET_ANCESTOR = s.bind(s.U, "GetAncestor", w.HWND, w.HWND, w.UINT)
GET_PARENT = s.bind(s.U, "GetParent", w.HWND, w.HWND)
GET_ID = s.bind(s.U, "GetDlgCtrlID", c.c_int, w.HWND)
ENUM_CHILD = s.bind(s.U, "EnumChildWindows", w.BOOL, w.HWND, s.CB, w.LPARAM)
IN_JOB = s.bind(s.K, "IsProcessInJob", w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL))
OPEN_INPUT = s.bind(s.U, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
OBJECT_INFO = s.bind(s.U, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int,
                     c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
THREAD_DESKTOP = s.bind(s.U, "GetThreadDesktop", w.HANDLE, w.DWORD)
CURRENT_THREAD = s.bind(s.K, "GetCurrentThreadId", w.DWORD)
LOCAL_FREE = s.bind(s.K, "LocalFree", w.HANDLE, w.HANDLE)
SHELL = c.WinDLL("shell32", use_last_error=True)
ARGV = s.bind(SHELL, "CommandLineToArgvW", c.POINTER(w.LPWSTR), w.LPCWSTR, c.POINTER(c.c_int))
NT = c.WinDLL("ntdll")
QUERY_PROCESS = s.bind(NT, "NtQueryInformationProcess", w.LONG, w.HANDLE, c.c_int,
                       c.c_void_p, w.ULONG, c.POINTER(w.ULONG))


def exact_environment_block(values):
    # PrivateDesktop.spawn supplies the complete environment. Do not merge
    # omitted inherited QA overrides back into it at the final API boundary.
    need(all(isinstance(k, str) and isinstance(v, str) and k and "=" not in k
             and "\0" not in k + v for k, v in values.items()), "invalid_environment")
    merged = {k.upper(): v for k, v in values.items()}
    return c.create_unicode_buffer("\0".join(k + "=" + v for k, v in sorted(merged.items())) + "\0\0")


s.environment_block = exact_environment_block


class UnicodeString(c.Structure):
    _fields_ = [("length", w.USHORT), ("maximum", w.USHORT), ("buffer", c.c_void_p)]


class ProcessBasic(c.Structure):
    _fields_ = [("reserved", c.c_void_p), ("peb", c.c_void_p),
                ("reserved2", c.c_void_p * 2), ("pid", c.c_size_t), ("parent", c.c_size_t)]


def desktop_name(handle):
    buf, size = c.create_unicode_buffer(512), w.DWORD()
    need(handle and OBJECT_INFO(handle, 2, buf, c.sizeof(buf), c.byref(size)),
         "desktop_identity_unavailable")
    return buf.value


def input_name():
    handle = OPEN_INPUT(0, False, 1)
    need(handle, "input_desktop_unavailable")
    try:
        return desktop_name(handle)
    finally:
        s.close(handle)


def argv(line):
    count = c.c_int()
    ptr = ARGV(line, c.byref(count))
    need(ptr and 0 < count.value < 256, "process_argv_invalid")
    try:
        return [ptr[i] for i in range(count.value)]
    finally:
        LOCAL_FREE(c.cast(ptr, w.HANDLE))


def process_details(handle):
    basic = ProcessBasic()
    need(QUERY_PROCESS(handle, 0, c.byref(basic), c.sizeof(basic), None) >= 0,
         "parent_process_query_failed")
    size = w.ULONG()
    QUERY_PROCESS(handle, 60, None, 0, c.byref(size))
    need(c.sizeof(UnicodeString) <= size.value <= 131072, "command_line_query_size_invalid")
    buf = c.create_string_buffer(size.value)
    need(QUERY_PROCESS(handle, 60, buf, len(buf), c.byref(size)) >= 0,
         "command_line_query_failed")
    value = UnicodeString.from_buffer(buf)
    start = c.addressof(buf)
    need(value.length % 2 == 0 and start <= (value.buffer or 0)
         and value.buffer + value.length <= start + len(buf), "command_line_buffer_invalid")
    return int(basic.parent), argv(c.wstring_at(value.buffer, value.length // 2))


def environment(profile):
    # Remove inherited testing ports and product overrides, case-insensitively.
    result = {k.upper(): v for k, v in os.environ.items()
              if not k.upper().startswith(("HARBOR", "RUST_LOG"))}
    result.update(s.profile_environment(profile))
    return result


class OwnedDesktop(s.PrivateDesktop):
    def __exit__(self, *_):
        self.close_results = []
        if self.job:
            self.close_results.append(("job", bool(s.release(self.job))))
            self.job = None
        for proc in self.processes:
            if proc.hProcess:
                s.wait(proc.hProcess, 5000)
                self.close_results.append(("process", bool(s.release(proc.hProcess))))
                proc.hProcess = None
            if proc.hThread:
                self.close_results.append(("thread", bool(s.release(proc.hThread))))
                proc.hThread = None
        self.close_results.append(("desktop", bool(s.close(self.desktop))))


class Run:
    def __init__(self, directory, profile, receipt):
        self.directory, self.profile, self.receipt = Path(directory), Path(profile), receipt
        self.directory.mkdir(parents=True, exist_ok=False)
        self.env = environment(self.profile)
        self.resources = contextlib.ExitStack()
        self.sequence = 0
        self.records = {}
        self.open_windows = {}
        self.before_input = input_name()
        self.before_foreground = s.FOREGROUND()

    def __enter__(self):
        self.desk = self.resources.enter_context(OwnedDesktop())
        need(self.desk.name != self.before_input, "private_desktop_is_input")
        self.receipt.update(desktop="owned_never_activated", activated=False,
                            processes=[], messages=[], forced_cleanup=False)
        self.env["HARBOR_CAPTURE_TEST_DESKTOP"] = self.desk.name
        return self

    def check_desktop(self):
        need(input_name() == self.before_input, "input_desktop_changed")

    def spawn(self, exe, args):
        self.check_desktop()
        exe = Path(exe).resolve(strict=True)
        self.sequence += 1
        prefix = self.directory / ("process-%02d" % self.sequence)
        streams = [self.resources.enter_context(open(os.devnull, "rb")),
                   self.resources.enter_context(prefix.with_suffix(".stdout.log").open("xb")),
                   self.resources.enter_context(prefix.with_suffix(".stderr.log").open("xb"))]
        proc = self.desk.spawn(exe, args, self.env, streams=streams)
        rec = dict(pid=int(proc.pid), args=list(args), origin="driver", natural_exit=False)
        self.records[proc.pid] = (proc.hProcess, rec)
        self.receipt["processes"].append(rec)
        return proc, streams

    def owned(self, hwnd):
        need(s.IS_WINDOW(hwnd), "owned_window_gone")
        root = GET_ANCESTOR(hwnd, 2)
        need(root in self.desk.windows(), "window_outside_owned_desktop")
        pid = s.pid(hwnd)
        need(pid in self.records, "window_process_not_registered")
        handle, _ = self.records[pid]
        value = w.BOOL()
        need(IN_JOB(handle, self.desk.job, c.byref(value)) and value.value,
             "window_process_not_in_owned_job")
        tid = s.getpid(hwnd, None)
        need(desktop_name(THREAD_DESKTOP(tid)) == self.desk.name, "window_thread_desktop_mismatch")
        self.check_desktop()
        return pid

    def message(self, hwnd, msg, wp=0, lp=0):
        self.owned(hwnd)
        budget = 15000 if msg in (0x10, 0xF5, 0x117) else 2000
        value, start = c.c_size_t(), time.monotonic()
        ok = s.send(hwnd, msg, wp, lp, 2, budget, c.byref(value))
        self.receipt["messages"].append(dict(message=msg, budget_ms=budget, returned=bool(ok),
                                             elapsed_seconds=round(time.monotonic() - start, 6)))
        need(ok, "owned_window_message_timeout")
        return c.c_ssize_t(value.value).value

    def post(self, hwnd, msg, wp=0, lp=0):
        self.owned(hwnd)
        need(s.POST(hwnd, msg, wp, lp), "owned_window_post_failed")

    def text(self, hwnd):
        length = self.message(hwnd, 0xE)
        need(0 <= length <= 8192, "owned_text_length_invalid")
        buf = c.create_unicode_buffer(length + 1)
        self.message(hwnd, 0xD, len(buf), c.addressof(buf))
        return buf.value

    def window(self, cls, pid=None, timeout=20):
        def find():
            items = self.desk.windows(cls, pid, visible_only=True)
            need(len(items) <= 1, "multiple_matching_owned_windows")
            return items[0] if items else None
        return until(find, "expected_owned_window_missing:" + cls, timeout)

    def dock(self, exe):
        proc, _ = self.spawn(exe, ["--windowed"])
        hwnd = self.window(DOCK, proc.pid, 30)
        self.open_windows[hwnd] = proc.pid
        self.owned(hwnd)
        return proc, hwnd

    def adopt(self, hwnd, exe, parent_pid, flag):
        pid = s.pid(hwnd)
        need(pid != parent_pid and pid not in self.records, "panel_not_independent_child")
        handle = s.OPEN_PROCESS(0x101000, False, pid)
        need(handle, "panel_process_open_failed")
        self.resources.callback(s.release, handle)
        member = w.BOOL()
        need(IN_JOB(handle, self.desk.job, c.byref(member)) and member.value,
             "panel_escaped_owned_job")
        path, size = c.create_unicode_buffer(32768), w.DWORD(32768)
        need(s.PROCESS_IMAGE(handle, 0, path, c.byref(size)), "panel_image_unavailable")
        need(Path(path.value).samefile(exe), "panel_not_same_executable_path")
        parent, args = process_details(handle)
        need(parent == parent_pid, "panel_parent_mismatch")
        need(len(args) == 2 and Path(args[0]).samefile(exe) and args[1] == flag,
             "panel_command_line_mismatch")
        rec = dict(pid=pid, parent_pid=parent, args=[flag], origin="real_menu",
                   same_executable_path=True, image_sha256=s.sha256(exe),
                   job_member=True, command_line_verified=True, natural_exit=False)
        self.records[pid] = handle, rec
        self.receipt["processes"].append(rec)
        self.open_windows[hwnd] = pid
        self.owned(hwnd)
        return rec

    def menu(self, dock):
        self.owned(dock)
        top = s.GET_MENU(dock)
        menu = s.GET_SUBMENU(top, 2) if top else 0
        need(menu, "real_panel_menu_missing")
        self.message(dock, 0x117, menu, 2)
        count = s.MENU_COUNT(menu)
        need(0 < count < 128, "real_panel_menu_size_invalid")
        rows = []
        for index in range(count):
            label = c.create_unicode_buffer(256)
            s.MENU_TEXT(menu, index, label, len(label), 0x400)
            state = s.MENU_STATE(menu, index, 0x400)
            need(state != 0xFFFFFFFF, "real_menu_item_state_unavailable")
            rows.append(dict(id=int(s.MENU_ID(menu, index)), label=label.value,
                             disabled=bool(state & 3)))
        return menu, rows

    def choose(self, dock, command):
        menu, rows = self.menu(dock)
        found = [i for i, row in enumerate(rows) if row["id"] == command]
        need(len(found) == 1 and not rows[found[0]]["disabled"], "menu_command_missing_or_disabled")
        index, pid = found[0], s.pid(dock)
        self.post(dock, 0x112, 0xF100, ord("p"))
        popups = lambda: self.desk.windows("#32768", pid, visible_only=True)
        try:
            handles = until(popups, "real_popup_missing")
            need(len(handles) == 1, "multiple_real_popups")
            need(self.message(handles[0], 0x1E1) == menu, "wrong_real_popup")
            highlights = []
            for _ in range(len(rows) + 2):
                if s.MENU_STATE(menu, index, 0x400) & 0x80:
                    break
                old = [j for j in range(len(rows)) if s.MENU_STATE(menu, j, 0x400) & 0x80]
                self.post(dock, 0x100, 40, 1)
                def changed():
                    now = [j for j in range(len(rows)) if s.MENU_STATE(menu, j, 0x400) & 0x80]
                    return now if now and now != old else None
                current = until(changed, "real_menu_highlight_timeout")
                highlights += [rows[j]["id"] for j in current]
            need(s.MENU_STATE(menu, index, 0x400) & 0x80, "real_menu_selection_not_highlighted")
            self.post(dock, 0x100, 13, 1)
            until(lambda: not popups(), "real_popup_retained_after_selection")
            return dict(command=command, label=rows[index]["label"], actual_popup=True,
                        route="owned_dock_down_enter", observed_highlights=highlights)
        finally:
            if popups():
                self.message(dock, 0x1F)
                until(lambda: not popups(), "real_popup_cancel_failed")

    def controls(self, hwnd, ids):
        self.owned(hwnd)
        client = w.RECT()
        need(s.GET_CLIENT(hwnd, c.byref(client)), "panel_client_unavailable")
        result = {}
        children = []
        @s.CB
        def visit(child, _):
            if GET_PARENT(child) == hwnd:
                children.append(child)
            return True
        ENUM_CHILD(hwnd, visit, 0)
        need(sorted(GET_ID(h) for h in children) == sorted(ids), "panel_controls_missing_or_extra")
        for ident in ids:
            child = s.GET_CHILD(hwnd, ident)
            self.owned(child)
            rc = w.RECT()
            need(s.GET_RECT(child, c.byref(rc)), "control_rect_unavailable")
            points = (w.POINT * 2)(w.POINT(rc.left, rc.top), w.POINT(rc.right, rc.bottom))
            s.MAP_POINTS(0, hwnd, points, 2)
            bounds = [points[0].x, points[0].y, points[1].x, points[1].y]
            need(0 <= bounds[0] < bounds[2] <= client.right
                 and 0 <= bounds[1] < bounds[3] <= client.bottom, "control_outside_panel_client")
            result[str(ident)] = dict(text=self.text(child), enabled=bool(s.ENABLED(child)),
                                      visible=bool(s.VISIBLE(child)), bounds=bounds,
                                      **{"class": s.class_name(child)})
        return dict(title=self.text(hwnd), class_name=s.class_name(hwnd),
                    client=[client.right, client.bottom], controls=result)

    def finish_process(self, pid, timeout=15, allowed_exit_codes=(0,)):
        handle, rec = self.records[pid]
        start = time.monotonic()
        status = s.wait(handle, int(timeout * 1000))
        rec["exit_wait_seconds"] = round(time.monotonic() - start, 6)
        rec["exit_wait_result"] = int(status)
        need(status == 0, "owned_process_natural_exit_timeout")
        code = w.DWORD()
        need(s.exitcode(handle, c.byref(code)), "owned_process_exit_code_unavailable")
        rec.update(exit_code=int(code.value), natural_exit=True, allowed_exit_codes=list(allowed_exit_codes))
        need(code.value in allowed_exit_codes, "owned_process_unexpected_exit")

    def close(self, hwnd, *, via="wm_close", close_id=None):
        pid = self.owned(hwnd)
        self.records[pid][1]["close_route"] = via
        if via == "button":
            button = s.GET_CHILD(hwnd, close_id)
            need(button and s.ENABLED(button), "close_button_unavailable")
            self.message(button, 0xF5)
        elif via == "escape":
            self.post(hwnd, 0x100, 27, 1)
        else:
            self.message(hwnd, 0x10)
        self.finish_process(pid)
        need(not s.IS_WINDOW(hwnd), "panel_window_retained_after_process_exit")
        self.open_windows.pop(hwnd, None)

    def cli(self, exe, args):
        proc, streams = self.spawn(exe, args)
        self.finish_process(proc.pid, 25)
        values = []
        for stream in streams[1:]:
            stream.flush()
            raw = Path(stream.name).read_bytes()
            need(len(raw) <= 131072, "cli_output_size_exceeded")
            values.append(raw.decode("utf-8-sig").strip())
        need(not self.desk.windows(visible_only=True), "cli_left_owned_window")
        return values

    def finish(self):
        self.desk.empty_job()
        need(not self.open_windows, "registered_window_retained")
        need(all(rec.get("natural_exit") and rec.get("exit_code") in rec.get("allowed_exit_codes", [0])
                 for _, rec in self.records.values()), "process_lifecycle_incomplete")
        self.check_desktop()

    def __exit__(self, *error):
        if error and error[0] is not None:
            self.receipt["failure_cleanup"] = []
            for hwnd, pid in list(self.open_windows.items()):
                if not s.IS_WINDOW(hwnd) or s.wait(self.records[pid][0], 0) == 0:
                    continue
                try:
                    self.close(hwnd)
                    self.receipt["failure_cleanup"].append(dict(role=self.records[pid][1]["args"],
                                                                natural_exit=True))
                except Exception as cleanup_error:
                    self.receipt["failure_cleanup"].append(dict(role=self.records[pid][1]["args"],
                                                                natural_exit=False,
                                                                error_type=type(cleanup_error).__name__))
        active = self.desk.active_processes()
        self.receipt["active_before_cleanup"] = active
        self.receipt["forced_cleanup"] = active != 0
        self.receipt["input_desktop_unchanged"] = input_name() == self.before_input
        # User activity may change the physical foreground independently; it is
        # an observation, not a false failure when another chat is active.
        self.receipt["foreground_unchanged_observed"] = s.FOREGROUND() == self.before_foreground
        self.resources.__exit__(*error)
        self.receipt["handle_close_results"] = [dict(kind=k, returned=v) for k, v in self.desk.close_results]
        self.receipt["desktop_handle_released"] = any(k == "desktop" and v for k, v in self.desk.close_results)
        if not error or error[0] is None:
            need(all(v for _, v in self.desk.close_results), "owned_handle_close_failed")
