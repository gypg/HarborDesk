"""Observe only registered organizer HWNDs on the existing private QA desktop."""
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "taskbar34-qa"))
from native import Run, DOCK, IN_JOB, process_details, s, need


def observe(run, hwnd, ids):
    run.owned(hwnd)
    client = w.RECT()
    need(s.GET_CLIENT(hwnd, c.byref(client)), "organizer_client_unavailable")
    rows = {}
    for ident in ids:
        child = s.GET_CHILD(hwnd, ident)
        need(child, "organizer_control_missing:" + str(ident))
        run.owned(child)
        bounds = w.RECT()
        need(s.GET_RECT(child, c.byref(bounds)), "organizer_control_rect_unavailable")
        points = (w.POINT * 2)(w.POINT(bounds.left, bounds.top), w.POINT(bounds.right, bounds.bottom))
        s.MAP_POINTS(0, hwnd, points, 2)
        need(0 <= points[0].x < points[1].x <= client.right
             and 0 <= points[0].y < points[1].y <= client.bottom, "organizer_control_outside_client")
        rows[str(ident)] = dict(class_name=s.class_name(child), enabled=bool(s.ENABLED(child)),
                               visible=bool(s.VISIBLE(child)), text=run.text(child))
    need(rows["101"]["class_name"] == "SysTabControl32" and rows["102"]["class_name"] == "SysListView32",
         "organizer_native_tabs_list_missing")
    return dict(class_name=s.class_name(hwnd), client=[client.right, client.bottom],
                explicitly_observed_ids=list(ids), controls=rows)


def adopt_arguments(run, hwnd, executable, parent_pid, expected):
    pid = s.pid(hwnd)
    need(pid != parent_pid and pid not in run.records, "organizer_child_not_independent")
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, "organizer_child_open_failed")
    run.resources.callback(s.release, handle)
    member = w.BOOL()
    need(IN_JOB(handle, run.desk.job, c.byref(member)) and member.value, "organizer_child_job_mismatch")
    parent, args = process_details(handle)
    need(parent == parent_pid and len(args) == len(expected) + 1
         and Path(args[0]).samefile(executable) and args[1:] == expected, "organizer_child_argv_mismatch")
    rec = dict(pid=pid, parent_pid=parent, args=list(expected), origin="actual_packaged_launcher",
               job_member=True, command_line_verified=True, natural_exit=False)
    run.records[pid] = handle, rec
    run.receipt["processes"].append(rec)
    run.open_windows[hwnd] = pid
    run.owned(hwnd)
    return rec


def close_system(run, hwnd):
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = "system_close"
    run.message(hwnd, 0x112, 0xF060)
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "organizer_system_close_retained_window")
    run.open_windows.pop(hwnd, None)
