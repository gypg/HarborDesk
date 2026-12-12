"""Owned native performance windows; self-contained support, no global input."""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent / "support"))
from native import Run as BaseRun, DOCK, IN_JOB, process_details, s, need
from config import CLASS, CONTROL_IDS, OLD_CONTROL_IDS

SHOW = s.bind(s.U, "ShowWindow", w.BOOL, w.HWND, c.c_int)
ICONIC = s.bind(s.U, "IsIconic", w.BOOL, w.HWND)


class Run(BaseRun):
    def __init__(self, directory, profile, receipt):
        super().__init__(directory, profile, receipt)
        # Extend the mature LOCALAPPDATA/APPDATA sandbox to every home path.
        home = self.profile / "home"
        home.mkdir(exist_ok=True)
        self.env.update(USERPROFILE=str(home), HOME=str(home), HOMEDRIVE=home.drive,
                        HOMEPATH=str(home)[2:], PYTHONDONTWRITEBYTECODE="1", PYTHONUTF8="1")

    def capture(self, executable, arguments, timeout=325, allowed_exit_codes=(0,)):
        process, streams = self.spawn(executable, arguments)
        self.finish_process(process.pid, timeout, allowed_exit_codes)
        outputs = []
        for stream in streams[1:]:
            stream.flush()
            raw = Path(stream.name).read_bytes()
            need(len(raw) <= 1_048_576, "bounded_command_output_exceeded")
            outputs.append(raw.decode("utf-8-sig"))
        self.desk.empty_job()
        return self.records[process.pid][1], outputs

    def inspect(self, pid):
        handle = s.OPEN_PROCESS(0x101000, False, pid)
        need(handle, "ancestor_open_failed")
        try:
            member = w.BOOL()
            need(IN_JOB(handle, self.desk.job, c.byref(member)) and member.value, "ancestor_not_in_job")
            path, size = c.create_unicode_buffer(32768), w.DWORD(32768)
            need(s.PROCESS_IMAGE(handle, 0, path, c.byref(size)), "ancestor_image_unavailable")
            parent, args = process_details(handle)
            return parent, Path(path.value), args
        finally:
            s.release(handle)


def observe(run, hwnd, version=41):
    ids = CONTROL_IDS if int(version) == 41 else OLD_CONTROL_IDS
    data = run.controls(hwnd, ids)
    need(data["class_name"] == CLASS and all(v["class"] == "Static" for v in data["controls"].values()), "performance_control_class_mismatch")
    return data


def lifecycle(run, hwnd, version, *, hide=True, minimize=True):
    before = observe(run, hwnd, version)
    run.owned(hwnd)
    if hide:
        SHOW(hwnd, 0)
        s.wait_for(lambda: not s.VISIBLE(hwnd), "performance_not_hidden")
        if int(version) == 41:
            s.wait_for(lambda: "采样暂停" in run.text(s.GET_CHILD(hwnd, 4110)), "hidden_status_not_paused")
            hidden = {str(i): run.text(s.GET_CHILD(hwnd, i)) for i in CONTROL_IDS}
            # Exceed a real one-second cadence and post a stale timer message.
            run.message(hwnd, 0x113, 1)
            time.sleep(1.1)
            need(hidden == {str(i): run.text(s.GET_CHILD(hwnd, i)) for i in CONTROL_IDS}, "hidden_metrics_advanced")
        SHOW(hwnd, 4)
        s.wait_for(lambda: bool(s.VISIBLE(hwnd)), "performance_not_restored")
    if minimize:
        SHOW(hwnd, 6)
        s.wait_for(lambda: ICONIC(hwnd), "performance_not_minimized")
        if int(version) == 41:
            s.wait_for(lambda: "采样暂停" in run.text(s.GET_CHILD(hwnd, 4110)), "minimized_status_not_paused")
            paused = {str(i): run.text(s.GET_CHILD(hwnd, i)) for i in CONTROL_IDS}
            run.message(hwnd, 0x113, 1)
            time.sleep(1.1)
            need(paused == {str(i): run.text(s.GET_CHILD(hwnd, i)) for i in CONTROL_IDS}, "minimized_metrics_advanced")
        SHOW(hwnd, 9)
        s.wait_for(lambda: not ICONIC(hwnd), "performance_restore_failed")
    if int(version) == 41:
        s.wait_for(lambda: "实时" in run.text(s.GET_CHILD(hwnd, 4110)), "performance_did_not_resume", 12)
    return {"before": before, "after": observe(run, hwnd, version), "hidden_pause_observed": hide and int(version) == 41,
            "minimized_pause_observed": minimize and int(version) == 41, "resumed": True,
            "shared_resource_counts": "verified separately by actual fixture; not inferred from UI text"}


def close_system(run, hwnd):
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = "system_close"
    run.message(hwnd, 0x112, 0xF060)
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "system_close_retained_window")
    run.open_windows.pop(hwnd, None)


def session_ok(receipt):
    return bool(receipt.get("active_before_cleanup") == 0 and not receipt.get("forced_cleanup")
                and receipt.get("input_desktop_unchanged") and receipt.get("desktop_handle_released")
                and all(item["returned"] for item in receipt.get("handle_close_results", [])))
