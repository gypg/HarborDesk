"""Owned private Desktop/Job and exact native-process/window observations."""
from __future__ import annotations

import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "support"))
from native import Run as BaseRun, s, need, until, process_details, IN_JOB
from config import sha

GET_TIMES = s.bind(s.K, "GetProcessTimes", w.BOOL, w.HANDLE,
                   *([c.POINTER(w.FILETIME)] * 4))
WAIT_IDLE = s.bind(s.U, "WaitForInputIdle", w.DWORD, w.HANDLE, w.DWORD)
SC_CLOSE = 0xF060
WM_SYSCOMMAND = 0x0112
WM_CLOSE = 0x0010


def process_identity(handle):
    image = c.create_unicode_buffer(32768)
    length = w.DWORD(len(image))
    need(s.PROCESS_IMAGE(handle, 0, image, c.byref(length)), "process_image_unavailable")
    times = [w.FILETIME() for _ in range(4)]
    need(GET_TIMES(handle, *(c.byref(value) for value in times)), "process_creation_time_unavailable")
    return {"image": str(Path(image.value).resolve()),
            "creation_filetime": (times[0].dwHighDateTime << 32) | times[0].dwLowDateTime}


class Run(BaseRun):
    def __init__(self, directory, profile, receipt):
        super().__init__(directory, profile, receipt)
        home = self.profile / "home"
        home.mkdir(exist_ok=True)
        self.env.update(USERPROFILE=str(home), HOME=str(home), HOMEDRIVE=home.drive,
                        HOMEPATH=str(home)[2:])

    def spawn(self, exe, args):
        import shutil
        exe = Path(shutil.which(str(exe)) or str(exe)).resolve(strict=True)
        index = self.sequence + 1
        process, streams = super().spawn(exe, args)
        record = self.records[process.pid][1]
        prefix = self.directory / ("process-%02d" % index)
        record.update(process_identity(self.records[process.pid][0]), image_sha256=sha(exe),
                      stdout_log=str(prefix.with_suffix(".stdout.log")),
                      stderr_log=str(prefix.with_suffix(".stderr.log")))
        return process, streams

    def finish_expected(self, pid, expected=0, timeout=30):
        handle, record = self.records[pid]
        started = time.monotonic()
        until(lambda: s.wait(handle, 0) == 0, "owned_process_natural_exit_timeout", timeout)
        code = w.DWORD()
        need(s.exitcode(handle, c.byref(code)), "owned_process_exit_code_unavailable")
        matches = code.value != 0 if expected is None else code.value == expected
        record.update(natural_exit=True, exit_code=int(code.value),
                      expected_exit="nonzero" if expected is None else expected,
                      exit_matched=matches,
                      exit_wait_seconds=round(time.monotonic() - started, 6))
        need(matches, "owned_process_exit_code_mismatch")
        return int(code.value)

    def finish_process(self, pid, timeout=30, expected=0):
        return self.finish_expected(pid, expected, timeout)

    def wait_idle(self, pid, timeout=30):
        handle, record = self.records[pid]
        started = time.monotonic()
        until(lambda: WAIT_IDLE(handle, 0) == 0, "native_gui_input_idle_timeout", timeout)
        record["input_idle_seconds"] = round(time.monotonic() - started, 6)

    def register_existing(self, pid, *, origin, expected_parent=None,
                          expected_image=None, expected_args=None):
        need(pid not in self.records, "process_registered_twice")
        handle = s.OPEN_PROCESS(0x101000, False, pid)
        need(handle, "owned_process_open_failed")
        self.resources.callback(s.release, handle)
        member = w.BOOL()
        need(IN_JOB(handle, self.desk.job, c.byref(member)) and member.value,
             "descendant_not_in_owned_job")
        parent, argv = process_details(handle)
        ident = process_identity(handle)
        if expected_parent is not None:
            need(parent == expected_parent, "actual_parent_pid_mismatch")
        if expected_image is not None:
            need(Path(ident["image"]).samefile(expected_image), "actual_image_mismatch")
        if expected_args is not None:
            need(argv[1:] == list(expected_args), "actual_command_line_mismatch")
        row = dict(pid=pid, parent_pid=parent, argv=argv, origin=origin,
                   job_member=True, natural_exit=False, image_sha256=sha(ident["image"]), **ident)
        self.records[pid] = (handle, row)
        self.receipt["processes"].append(row)
        return row

    def inspect(self, pid):
        handle = s.OPEN_PROCESS(0x101000, False, pid)
        need(handle, "process_inspection_open_failed")
        try:
            member = w.BOOL()
            need(IN_JOB(handle, self.desk.job, c.byref(member)) and member.value,
                 "inspected_process_not_in_owned_job")
            parent, argv = process_details(handle)
            return dict(pid=pid, parent_pid=parent, argv=argv, **process_identity(handle))
        finally:
            s.release(handle)

    def register_window(self, hwnd, pid):
        need(pid in self.records, "window_pid_not_registered")
        self.open_windows[hwnd] = pid
        self.owned(hwnd)
        return {"hwnd": int(hwnd), "pid": pid, "class_name": s.class_name(hwnd),
                "title": self.text(hwnd), "visible": bool(s.VISIBLE(hwnd))}

    def menu(self, dock):
        # Panel entries are static at CreateWindow; WM_INITMENUPOPUP refreshes
        # unrelated appearance/startup stores and is not needed to inspect them.
        self.owned(dock)
        top = s.GET_MENU(dock)
        menu = s.GET_SUBMENU(top, 2) if top else 0
        need(menu, "real_panel_menu_missing")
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

    def close_one(self, hwnd, route="wm_close"):
        pid = self.owned(hwnd)
        self.records[pid][1].setdefault("close_routes", []).append(route)
        if route == "sc_close":
            self.message(hwnd, WM_SYSCOMMAND, SC_CLOSE)
        elif route == "wm_close":
            self.message(hwnd, WM_CLOSE)
        else:
            raise ValueError("unregistered close route: " + route)
        until(lambda: not s.IS_WINDOW(hwnd), "native_hwnd_did_not_close", 10)
        self.open_windows.pop(hwnd, None)

    def close_all_windows(self, pid, expected_class, first_route="sc_close"):
        current = list(self.desk.windows(expected_class, pid, visible_only=True))
        need(current, "native_window_set_empty_before_close")
        observed = [self.register_window(hwnd, pid) for hwnd in current]
        def left(hwnd):
            rect = w.RECT()
            need(s.GET_RECT(hwnd, c.byref(rect)), "native_window_bounds_unavailable")
            return rect.left
        # Closing the default collection is the documented module shutdown path;
        # its Session shutdown must retire every peer HWND and the watcher.
        default = min(current, key=left)
        self.close_one(default, first_route)
        until(lambda: not self.desk.windows(expected_class, pid, visible_only=True),
              "peer_hwnds_remained_after_default_close", 10)
        for hwnd in current:
            self.open_windows.pop(hwnd, None)
        self.finish_process(pid, timeout=30)
        return {"windows_before_close": observed,
                "close_messages": list(self.records[pid][1].get("close_routes", [])),
                "remaining_windows": 0,
                "natural_exit": self.records[pid][1].get("natural_exit"),
                "exit_code": self.records[pid][1].get("exit_code")}

    def finish(self):
        self.desk.empty_job()
        need(not self.open_windows, "registered_window_retained")
        need(all(record.get("natural_exit") and record.get("exit_matched")
                 for _, record in self.records.values()), "process_lifecycle_incomplete")
        self.check_desktop()


def observe_windows(run, pid, class_name, expected_count, timeout=30):
    def find():
        windows = run.desk.windows(class_name, pid, visible_only=True)
        return windows if len(windows) == expected_count else None
    hwnds = until(find, "expected_native_hwnd_count_not_reached", timeout)
    return [run.register_window(hwnd, pid) for hwnd in hwnds]


def attach_launcher_chain(run, product_hwnd, executable, expected_args, cmd_pid):
    product_pid = s.pid(product_hwnd)
    product = run.register_existing(product_pid, origin="actual_extracted_product",
                                    expected_image=executable, expected_args=expected_args)
    need(product["parent_pid"] != cmd_pid, "product_parent_skipped_powershell")
    powershell = run.inspect(product["parent_pid"])
    need(Path(powershell["image"]).name.lower() in ("powershell.exe", "pwsh.exe"),
         "product_parent_is_not_powershell")
    need(powershell["parent_pid"] == cmd_pid, "actual_cmd_powershell_parent_chain_mismatch")
    ps_row = run.register_existing(powershell["pid"], origin="actual_cmd_powerShell_child",
                                   expected_parent=cmd_pid, expected_image=powershell["image"])
    cmd_row = run.records[cmd_pid][1]
    need(Path(cmd_row["image"]).name.lower() == "cmd.exe", "outer_process_is_not_cmd")
    need(run.records[cmd_pid][1]["natural_exit"] is False, "cmd_exited_before_native_gui")
    return [cmd_row, ps_row, product]
