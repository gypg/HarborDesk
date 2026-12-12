"""Exercise the extracted Start-Trial script, two actual Dock versions and one shared trial profile."""
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import subprocess
import sys
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from p1_window_smoke import K, U, Proc, Startup, bind, create, close, launch, wait, release, exitcode, terminate, getpid
from native_widget_probe import windows
from dock_appearance_smoke import CONFIG, MATERIALS, saved_preset
from edge_startup_smoke import DOCK, message, get_menu, get_submenu, get_menu_state, get_menu_item_count, get_menu_item_id, wait_for
from performance_panel_smoke import menu_entries, verify_menu
from pack_pair import need, PINS, sha
from host_invocation import shell_args

new_job = bind(K, 'CreateJobObjectW', w.HANDLE, c.c_void_p, w.LPCWSTR)
assign = bind(K, 'AssignProcessToJobObject', w.BOOL, w.HANDLE, w.HANDLE)
in_job = bind(K, 'IsProcessInJob', w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL))
resume = bind(K, 'ResumeThread', w.DWORD, w.HANDLE)
kill_job = bind(K, 'TerminateJobObject', w.BOOL, w.HANDLE, w.UINT)
open_proc = bind(K, 'OpenProcess', w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
query_image = bind(K, 'QueryFullProcessImageNameW', w.BOOL, w.HANDLE, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD))
foreground = bind(U, 'GetForegroundWindow', w.HWND)


def selected(hwnd):
    top = get_menu(hwnd)
    for i in range(get_menu_item_count(top)):
        sub = get_submenu(top, i)
        if not sub or not any(get_menu_item_id(sub, x) == 101 for x in range(get_menu_item_count(sub))):
            continue
        message(hwnd, 0x117, sub, i)  # WM_INITMENUPOPUP
        checked = [name for ident, (name, _) in MATERIALS.items() if get_menu_state(sub, ident, 0) & 8]
        need(len(checked) == 1, 'ambiguous material selection')
        return checked[0]
    raise ValueError('missing material menu')


def trial(shell, kit, trial_dir, v, expected, change):
    executable = trial_dir / str(v) / 'HarborDock.exe'
    need(sha(executable.read_bytes()) == PINS[v][3], 'different trial image')
    path = trial_dir / 'profile/local' / CONFIG
    prior = (path.stat().st_ino, path.stat().st_mtime_ns, path.read_bytes()) if path.is_file() else None
    name = 'HarborFieldPair-' + uuid.uuid4().hex
    desk, job, child, h, attached, done = create(name, None, None, 0, 0x10000000, None), new_job(None, None), Proc(), None, False, False
    try:
        need(desk and job, 'cannot create private desktop and owned job')
        st = Startup(); st.cb = c.sizeof(st); st.lpDesktop = name
        cmd = c.create_unicode_buffer(subprocess.list2cmdline(shell_args(shell,kit/'Start-Trial.ps1',trial_dir,v)))
        need(launch(str(shell), cmd, None, None, False, 0x08000004, None, str(kit), c.byref(st), c.byref(child)), 'packaged launcher did not start')
        attached = bool(assign(job, child.hProcess)); need(attached, 'launcher job assignment failed')
        need(resume(child.hThread) != 0xffffffff, 'launcher resume failed')
        def find():
            need(wait(child.hProcess, 0) == 258, 'launcher exited before its Dock was observed')
            found = windows(desk, DOCK); need(len(found) <= 1, 'multiple Docks in isolated desktop')
            return found and found[0]
        hwnd = wait_for(find, 'packaged launcher window on private desktop', 25)
        pid = w.DWORD(); getpid(hwnd, c.byref(pid)); h = open_proc(0x101000, False, pid.value)
        owned = w.BOOL(); size = w.DWORD(32768); buf = c.create_unicode_buffer(size.value)
        need(h and in_job(h, job, c.byref(owned)) and owned.value and query_image(h, 0, buf, c.byref(size)) and
             Path(buf.value).samefile(executable), 'Dock window does not belong to the chosen extraction and launcher')
        verify_menu(menu_entries(hwnd), previous=v == 24)
        need(selected(hwnd) == expected, 'running version did not restore the previous material')
        if prior:
            need((path.stat().st_ino, path.stat().st_mtime_ns, path.read_bytes()) == prior, 'read-only launch changed appearance record')
        if change:
            ident = next(k for k,(label,_) in MATERIALS.items() if label == change)
            message(hwnd, 0x111, ident); message(hwnd, 0x111, 166)
            wait_for(lambda: path.is_file() and saved_preset(path) == change, 'saved appearance in trial configuration')
        message(hwnd, 0x10)
        err = w.DWORD()
        for handle in (h, child.hProcess):
            need(wait(handle, 20000) == 0 and exitcode(handle, c.byref(err)) and err.value == 0,
                 'Dock or packaged trial launcher did not exit normally')
        need(not windows(desk, DOCK), 'Dock window survived close')
        done = True
        return dict(version=v, image_sha256=PINS[v][3], read_material=expected, saved_material=change,
                    observed_performance_menu=v == 25, window_image_and_job_matched=True, dock_and_launcher_exited=True)
    finally:
        if not done and child.hProcess:
            if attached: kill_job(job, 1)
            else: terminate(child.hProcess, 1)
            wait(child.hProcess, 5000)
        for handle in (h, child.hThread, child.hProcess, job):
            if handle: release(handle)
        if desk: close(desk)


def round_trip(shell, kit, trial_dir):
    before = foreground()
    rows = [trial(shell, kit, trial_dir, *phase) for phase in
            ((25,'liquid','frosted'), (24,'frosted','transparent'), (25,'transparent',None))]
    need(foreground() == before, 'ordinary desktop foreground changed during trial')
    return dict(sequence=rows, foreground_preserved=True, never_activated_private_desktops=True)
