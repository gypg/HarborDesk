"""Real Dock/music/island integration on never-activated private desktops.

Each invocation creates a new receipt directory. Only generated silent WAVs
and isolated LOCALAPPDATA are used. A forced cleanup always fails the run.
"""
import sys
sys.dont_write_bytecode = True
import argparse
import ctypes as c
import concurrent.futures
import importlib.util
import hashlib
import json
import os
import subprocess
import time
import wave
from ctypes import wintypes as w
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS / "spectrum30-native/_support"))
spec = importlib.util.spec_from_file_location("island31_original_native", TOOLS / "spectrum30-native/native_smoke.py")
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)
require, sha, profile = base.require, base.sha, base.profile
DOCK, MUSIC, ISLAND = base.DOCK, "HarborDesk.MusicPanel.v1", "HarborDesk.ActivityIsland.v1"
WM_CLOSE, WM_COMMAND, BM_CLICK = 0x10, 0x111, 0xf5
METRICS = 0x8000 + 0x4d0


class GuiInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("flags", w.DWORD)] + [
        (name, w.HWND) for name in ("active", "focus", "capture", "menu", "move", "caret")
    ] + [("rect", w.RECT)]


def save_new(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write("\n")


def validate_inputs(exe, expected, previous, old_expected):
    for p, digest in ((exe, expected), (previous, old_expected)):
        require(len(digest) == 64 and all(v in "0123456789abcdef" for v in digest), "explicit_sha256_required")
        require(sha(p) == digest, "executable_sha256_mismatch")
    require(expected != old_expected, "same_executable_is_not_a_version_pair")


class Session(base.Session):
    def __enter__(self):
        super().__enter__()
        n = self.native
        getinfo = base.bind(n.u, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                            w.DWORD, c.POINTER(w.DWORD))
        name, used = c.create_unicode_buffer(256), w.DWORD()
        require(getinfo(self.desktop, 2, name, c.sizeof(name), c.byref(used)), "private_desktop_name_unavailable")
        self.desktop_name = name.value
        return self

    def spawn(self, args):
        n = self.native
        startup = base.Startup(); startup.cb = c.sizeof(startup)
        startup.desktop, startup.flags, startup.show = self.desktop_name, 1, 4
        process = base.Process()
        cmd = c.create_unicode_buffer(subprocess.list2cmdline([str(self.exe), *map(str, args)]))
        env = c.create_unicode_buffer("\0".join(k + "=" + v for k, v in sorted(self.env.items(), key=lambda e: e[0].upper())) + "\0\0")
        require(n.CreateProcessW(str(self.exe), cmd, None, None, False, 0x08000000 | 0x400 | 4,
                                env, str(self.exe.parent), c.byref(startup), c.byref(process)), "create_extra_owned_process_failed")
        try:
            require(n.AssignProcessToJobObject(self.job, process.process), "assign_extra_process_failed")
            self.children[process.pid] = process.process
            require(n.ResumeThread(process.thread) != 0xffffffff, "resume_extra_process_failed")
        finally:
            n.CloseHandle(process.thread)
        return process.pid

    def wait_exit(self, pid, timeout=5000):
        n = self.native
        handle = self.children[pid]
        require(n.WaitForSingleObject(handle, timeout) == 0, "extra_process_did_not_exit_naturally")
        code = w.DWORD()
        require(n.GetExitCodeProcess(handle, c.byref(code)) and code.value == 0, "extra_process_exit_failed")
        self.closed_codes.append(code.value)
        n.CloseHandle(self.children.pop(pid))

    def ready(self, cls):
        self.wait(lambda: (h := self.window(cls)) and self.native.IsWindowVisible(h), "native_window_not_ready:" + cls)
        h = self.window(cls)
        require(self.InputIdle(self.owned(self.native.pid(h)), 7000) == 0, "native_input_idle_failed:" + cls)
        return h

    def caption(self, hwnd):
        value = c.create_unicode_buffer(8192)
        self.send(hwnd, 0xd, len(value), c.addressof(value))
        return value.value

    def child_text(self, hwnd, id_):
        return self.caption(self.control(hwnd, id_))

    def control(self, hwnd, id_):
        h = self.native.GetDlgItem(hwnd, id_)
        require(h and self.native.GetParent(h) == hwnd and self.native.pid(h) == self.native.pid(hwnd), "owned_control_missing:" + str(id_))
        return h

    def click(self, hwnd, id_):
        self.send(self.control(hwnd, id_), BM_CLICK)

    def island(self, hwnd, state, title=None):
        def matches():
            return state in self.child_text(hwnd, 7402) and (title is None or title in self.child_text(hwnd, 7403))
        self.wait(matches, lambda: "island_state_mismatch:" + state + ":" + self.child_text(hwnd, 7402))
        return {"status": self.child_text(hwnd, 7402), "title": self.child_text(hwnd, 7403)}

    def cpu(self, hwnd):
        n = self.native
        get = base.bind(n.k, "GetProcessTimes", w.BOOL, w.HANDLE, *([c.POINTER(w.FILETIME)] * 4))
        parts = [w.FILETIME() for _ in range(4)]
        require(get(self.owned(n.pid(hwnd)), *map(c.byref, parts)), "owned_cpu_query_failed")
        return sum((f.dwHighDateTime << 32) | f.dwLowDateTime for f in parts[2:]) / 10000000

    def idle(self, hwnd):
        self.send(hwnd, 0xf)  # finish pending first paint before the idle interval
        before = [self.send(hwnd, METRICS, i) for i in range(5)]
        start, cpu = time.monotonic(), self.cpu(hwnd)
        time.sleep(1.6)
        after = [self.send(hwnd, METRICS, i) for i in range(5)]
        used = self.cpu(hwnd) - cpu
        require(before[:3] == after[:3] and before[4] == after[4] == 0, "idle_or_paused_island_sampled_or_rewrote")
        require(0 <= used <= .08, "idle_island_cpu_exceeded_80ms")
        return {"seconds": round(time.monotonic()-start, 3), "cpu_seconds": round(used, 6),
                "source_wakes": after[0]-before[0], "samples": after[1]-before[1], "text_writes": after[2]-before[2], "timer_messages": after[4]}

    def resources(self):
        n = self.native
        get = base.bind(n.k, "GetProcessHandleCount", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
        gui = base.bind(n.u, "GetGuiResources", w.DWORD, w.HANDLE, w.DWORD)
        handles = w.DWORD()
        require(get(self.proc.process, c.byref(handles)), "dock_handle_count_failed")
        return {"handles": handles.value, "gdi": gui(self.proc.process, 0), "user": gui(self.proc.process, 1)}

    def gui(self, hwnd):
        n = self.native
        tid = n.GetWindowThreadProcessId(hwnd, None)
        setdesk = base.bind(n.u, "SetThreadDesktop", w.BOOL, w.HANDLE)
        getgui = base.bind(n.u, "GetGUIThreadInfo", w.BOOL, w.DWORD, c.POINTER(GuiInfo))
        def query():
            require(setdesk(self.desktop), "private_query_thread_desktop_failed")
            info = GuiInfo(); info.size = c.sizeof(info)
            require(getgui(tid, c.byref(info)), "private_gui_thread_query_failed")
            return info.active, info.focus
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            return pool.submit(query).result(timeout=4)

    def files_released(self, paths):
        n = self.native
        create = base.bind(n.k, "CreateFileW", w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                           c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
        for path in paths:
            handle = create(str(path), 0x80000000, 0, None, 3, 0x80, None)
            require(handle not in (None, c.c_void_p(-1).value), "closed_player_still_holds_generated_wav")
            require(n.CloseHandle(handle), "exclusive_generated_wav_handle_close_failed")

    def close(self):
        # The inherited owner guard verifies both Job membership and EXE SHA.
        try:
            if self.desktop:
                for cls in (ISLAND, MUSIC):
                    for hwnd, _, _ in self.windows(cls):
                        self.close_window(hwnd)
        finally:
            super().close()


class OwnedWire:
    """Fault injection into ONLY the explicitly owned music process mapping."""
    def __init__(self, session, profile_dir):
        self.s, self.n = session, session.native
        key = hashlib.sha256(str(Path(profile_dir).resolve()).replace("/", "\\").rstrip("\\").lower().encode("utf-8")).hexdigest()
        self.openmap = base.bind(self.n.k, "OpenFileMappingW", w.HANDLE, w.DWORD, w.BOOL, w.LPCWSTR)
        self.mapview = base.bind(self.n.k, "MapViewOfFile", c.c_void_p, w.HANDLE, w.DWORD, w.DWORD, w.DWORD, c.c_size_t)
        self.unmap = base.bind(self.n.k, "UnmapViewOfFile", w.BOOL, c.c_void_p)
        self.openevent = base.bind(self.n.k, "OpenEventW", w.HANDLE, w.DWORD, w.BOOL, w.LPCWSTR)
        self.setevent = base.bind(self.n.k, "SetEvent", w.BOOL, w.HANDLE)
        directory = "Local\\HarborDesk.ActivityIsland.v1." + key + ".music-directory"
        handle, address = self.mapping(directory, 4)
        try:
            _, payload = self.read(address)
            ticket = json.loads(payload.decode("utf-8"))
        finally:
            self.unmap(address); self.n.CloseHandle(handle)
        require(ticket["profile_key"] == key, "owned_wire_profile_mismatch")
        process = self.s.owned(ticket["process_id"])
        get = base.bind(self.n.k, "GetProcessTimes", w.BOOL, w.HANDLE, *([c.POINTER(w.FILETIME)] * 4))
        times = [w.FILETIME() for _ in range(4)]
        require(get(process, *map(c.byref, times)), "owned_wire_process_creation_unavailable")
        require((times[0].dwHighDateTime << 32) | times[0].dwLowDateTime == ticket["process_created"], "owned_wire_process_identity_mismatch")
        name = (f"Local\\HarborDesk.ActivityIsland.v1.{key}.{ticket['process_id']}."
                f"{ticket['process_created']:016x}.{ticket['nonce']}")
        self.handle, self.address = self.mapping(name + ".state", 6)
        self.event = self.openevent(2, False, name + ".changed")
        if not self.event:
            self.unmap(self.address); self.n.CloseHandle(self.handle)
            raise base.Failure("owned_wire_event_unavailable")

    def mapping(self, name, access):
        handle = self.openmap(access, False, name)
        require(handle, "owned_wire_mapping_unavailable")
        address = self.mapview(handle, access, 0, 0, 4104)
        if not address:
            self.n.CloseHandle(handle)
            raise base.Failure("owned_wire_view_unavailable")
        return handle, address

    @staticmethod
    def read(address):
        for _ in range(3):
            seq = c.c_uint32.from_address(address).value
            length = c.c_uint32.from_address(address+4).value
            require(0 < length <= 4096, "owned_wire_invalid_length")
            payload = c.string_at(address+8, length)
            if seq and not seq & 1 and c.c_uint32.from_address(address).value == seq:
                return seq, payload
        raise base.Failure("owned_wire_busy")

    def inject(self, payload):
        require(0 < len(payload) <= 4096, "fault_payload_out_of_bounds")
        seq, _ = self.read(self.address)
        c.c_uint32.from_address(self.address).value = seq+1
        c.memmove(self.address+8, payload, len(payload))
        c.c_uint32.from_address(self.address+4).value = len(payload)
        c.c_uint32.from_address(self.address).value = seq+2
        require(self.setevent(self.event), "owned_wire_fault_notification_failed")

    def close(self):
        require(self.unmap(self.address), "owned_wire_view_release_failed")
        require(self.n.CloseHandle(self.handle), "owned_wire_mapping_release_failed")
        require(self.n.CloseHandle(self.event), "owned_wire_event_release_failed")


def synthetic_wav(path, seconds):
    with wave.open(str(path), "wb") as f:
        f.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        f.writeframes(b"\0\0" * round(8000 * seconds))


def preserve(root):
    return {p.relative_to(root).as_posix(): {"sha256": sha(p), "mtime_ns": p.stat().st_mtime_ns,
                                          "file_id": p.stat().st_ino}
            for p in sorted(root.rglob("*")) if p.is_file()}


def version_check(exe, env, output, expected):
    with Session(exe, ["--version"], env, (output / "version.stdout", output / "version.stderr")) as s:
        n = s.native
        require(n.WaitForSingleObject(s.proc.process, 7000) == 0, "version_query_did_not_exit")
        code = w.DWORD()
        require(n.GetExitCodeProcess(s.proc.process, c.byref(code)) and code.value == 0, "version_query_failed")
    text = (output / "version.stdout").read_text("utf-8").strip()
    require(text == expected, "actual_product_version_mismatch")
    return text


def smoke(exe, previous, expected, old_expected, output):
    validate_inputs(exe, expected, previous, old_expected)
    output = Path(output).resolve()
    output.mkdir(parents=True, exist_ok=False)
    env = profile(output / "profile-a")
    other_env = profile(output / "profile-b")
    report = {"schema": 1, "result": "FAIL", "kind": "isolated-development-integration",
              "exe_sha256": expected, "previous_exe_sha256": old_expected,
              "surface": "private_desktop_never_activated", "silent_generated_wav_only": True,
              "checks": [], "normal_exit_codes": []}
    def record(name, detail):
        report["checks"].append({"name": name, "result": "PASS", "detail": detail})
    def codes(s):
        report["normal_exit_codes"].extend(s.closed_codes)
    try:
        a, b = output / "island-silent-alpha.wav", output / "island-silent-beta.wav"
        synthetic_wav(a, 8); synthetic_wav(b, 1.25)
        (output / "candidate-version").mkdir(); (output / "previous-version").mkdir()
        record("actual_versions", {"new": version_check(exe, env, output / "candidate-version", "HarborDesk Dock 0.6.0-preview.31"),
                                    "old": version_check(previous, env, output / "previous-version", "HarborDesk Dock 0.6.0-preview.30")})
        # Import via the product's public CLI, then use the actual Dock menu.
        with Session(exe, ["--music-add", str(a), str(b)], env,
                     (output / "import.stdout", output / "import.stderr")) as import_session:
            n = import_session.native
            require(n.WaitForSingleObject(import_session.proc.process, 7000) == 0, "public_music_import_did_not_exit")
            code = w.DWORD()
            require(n.GetExitCodeProcess(import_session.proc.process, c.byref(code)) and code.value == 0, "public_music_import_failed")
        with Session(exe, ["--windowed"], env) as s:
            dock = s.dock_ready()
            menu = s.menu(dock)
            require(menu.get(174) == "活动小岛" and menu.get(173) == "音频频谱" and menu.get(162) == "本地音乐队列", "real_menu_contract_mismatch")
            s.post(dock, WM_COMMAND, 174)
            island = s.ready(ISLAND)
            require(s.gui(island) == (None, None), "menu_island_took_activation_or_focus")
            record("menu_idle_island_first", {**s.island(island, "空闲"), **s.idle(island)})
            s.post(dock, WM_COMMAND, 162)
            music = s.ready(MUSIC)
            require(s.native.pid(music) != s.native.pid(dock), "music_must_be_dock_spawned_independent_process")
            s.click(music, 5805)
            record("late_music_play", s.island(island, "正在播放", "alpha"))
            s.click(music, 5806)
            record("actual_pause_no_idle_work", {**s.island(island, "已暂停", "alpha"), **s.idle(island)})
            wire = OwnedWire(s, Path(env["LOCALAPPDATA"]) / "HarborDesk/ActivityIsland")
            try:
                for name, payload, word in (("corrupt", b"broken", "损坏"),
                                            ("future", b'{"version":99,"unknown":true}', "较新版本")):
                    wire.inject(payload)
                    s.island(island, word)
                    held = wire.read(wire.address)
                    quiet = s.idle(island)
                    require(wire.read(wire.address) == held, "island_repaired_fault_injected_wire")
                    s.click(music, 5806)
                    s.island(island, "正在播放", "alpha")
                    s.click(music, 5806)
                    s.island(island, "已暂停", "alpha")
                    record("owned_" + name + "_wire_readonly_then_real_recovery", {"original_fault_bytes_preserved": True,
                                                                                 "real_resume_pause_recovered": True, **quiet})
            finally:
                wire.close()
            s.click(music, 5806)
            record("actual_resume", s.island(island, "正在播放", "alpha"))
            s.close_window(island)
            require("alpha" in s.child_text(music, 5810), "closing_island_affected_music")
            s.click(music, 5806)
            require("已暂停" in s.child_text(music, 5809), "music_did_not_remain_independently_playing")
            music_gui = s.gui(music)
            pid = s.spawn(["--activity-island"])
            island = s.ready(ISLAND)
            require(s.native.pid(island) == pid, "cli_island_not_owned")
            require(s.gui(island) == (None, None) and s.gui(music) == music_gui,
                    "cli_island_took_activation_or_music_focus")
            record("menu_and_cli_no_activation_or_focus", {"island_active": False, "island_focus": False,
                                                           "music_gui_unchanged": True, "physical_foreground_unchanged": True})
            record("late_island_cli_reads_paused_backend", s.island(island, "已暂停", "alpha"))
            duplicate = s.spawn(["--activity-island"])
            s.wait_exit(duplicate)
            require(s.window(ISLAND) == island, "repeat_open_replaced_original_island")
            s.click(music, 5806)
            s.island(island, "正在播放", "alpha")
            s.click(music, 5808)
            record("queue_next", s.island(island, "正在播放", "beta"))
            # beta is a real 1.25 s WAV; Media Foundation must report Ended,
            # then the existing queue advances to alpha without test commands.
            s.wait(lambda: s.send(music, 0x8000 + 0x4d1, 0) >= 1, "real_backend_natural_end_missing", seconds=6)
            record("natural_end_advances_existing_queue", s.island(island, "正在播放", "alpha"))
            s.click(music, 5814)
            record("actual_stop", {**s.island(island, "已停止", "alpha"), **s.idle(island)})
            s.click(music, 5805)
            record("same_window_play_after_stop", s.island(island, "正在播放", "alpha"))
            s.click(music, 5814)
            s.island(island, "已停止", "alpha")
            # A different LOCALAPPDATA on another private desktop cannot bind
            # the live first profile's named source.
            with Session(exe, ["--activity-island"], other_env) as other:
                h = other.ready(ISLAND)
                record("different_profile_stays_idle", {**other.island(h, "空闲"), **other.idle(h)})
                other.close_window(h)
                codes(other)
            s.close_window(music)
            s.files_released((a, b))
            s.wait(lambda: any(v in s.child_text(island, 7402) for v in ("空闲", "已关闭", "已退出")), "source_close_not_observed")
            record("source_close_releases_binding", {"status": s.child_text(island, 7402), **s.idle(island)})
            samples = []
            for _ in range(3):
                s.post(dock, WM_COMMAND, 162)
                music = s.ready(MUSIC)
                s.click(music, 5805)
                s.island(island, "正在播放", "alpha")
                s.click(music, 5814)
                s.island(island, "已停止", "alpha")
                s.close_window(music)
                s.wait(lambda: any(v in s.child_text(island, 7402) for v in ("空闲", "已关闭", "已退出")), "restarted_source_close_missing")
                samples.append(s.resources())
            require(all(v == samples[-1] for v in samples[1:]), "dock_resource_growth_after_repeated_children")
            record("three_real_source_restarts_and_resources", samples)
            s.close_window(island)
            s.post(dock, WM_COMMAND, 171)
            s.wait(lambda: (Path(env["LOCALAPPDATA"]) / "HarborDesk/Theme/dock-theme-v1.json").is_file(), "real_theme_preference_not_saved")
            s.close_window(dock)
            codes(s)
        local = Path(env["LOCALAPPDATA"])
        sentinels = local / "HarborDesk/ActivityIsland"
        sentinels.mkdir(parents=True, exist_ok=True)
        (sentinels / "future-v99.json").write_bytes(b'{"version":99,"unknown":[1,2,3]}\n')
        (sentinels / "damaged-v1.json").write_bytes(b'\xffbroken-sidecar\x00')
        before = preserve(local)
        for product in (previous, exe, previous, exe):
            with Session(product, ["--windowed"], env) as s:
                dock = s.dock_ready()
                s.post(dock, WM_COMMAND, 162)
                music = s.ready(MUSIC)
                require(s.send(s.control(music, 5801), 0x18b) == 2, "roundtrip_queue_lost")
                s.close_window(music)
                if product == exe:
                    s.post(dock, WM_COMMAND, 174)
                    island = s.ready(ISLAND)
                    s.island(island, "空闲")
                    s.close_window(island)
                s.close_window(dock)
                codes(s)
            require(preserve(local) == before, "version_roundtrip_changed_configuration_or_unknown_sidecars")
        record("30_31_30_31_configuration_bytes_mtime_file_id", {"files": len(before), "all_unchanged": True})
        record("normal_process_and_desktop_cleanup", {"all_owned_windows_destroyed": True, "all_owned_processes_exited": True,
                                                       "forced_cleanup": False, "private_desktops_closed": True,
                                                       "wav_exclusive_read_after_close": True, "physical_foreground_unchanged": True})
        report["result"] = "PASS"
    except BaseException as error:
        report["failure"] = str(error)
        raise
    finally:
        report["finished_local"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        save_new(output / "result.json", report)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--exe-sha256", required=True)
    p.add_argument("--previous", type=Path, required=True)
    p.add_argument("--previous-sha256", required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    try:
        result = smoke(a.exe.resolve(strict=True), a.previous.resolve(strict=True), a.exe_sha256,
                       a.previous_sha256, a.output)
        print(json.dumps(result, ensure_ascii=False))
    except BaseException as error:
        print(json.dumps({"result": "FAIL", "failure": str(error)}, ensure_ascii=False))
        raise SystemExit(1)
