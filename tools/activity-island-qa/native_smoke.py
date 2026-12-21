"""Real local-player/island regression on one never-activated private desktop.

Writes a new, path-free result.json and raw synthetic fixture logs. Uses the
repository's existing native helpers; never calls SwitchDesktop or SendInput.
"""
import sys
sys.dont_write_bytecode = True
import argparse
import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import json
import os
import struct
import subprocess
import time
import uuid
import wave
from ctypes import wintypes as w
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from p1_window_smoke import (K, U, Proc, Startup, bind, close, create, exitcode,
                             getpid, launch, release, terminate, wait)
from native_widget_probe import (control, key, message, rect, windows, font_height, photograph)

ISLAND = "HarborDesk.ActivityIsland.v1"
PLAYER = "HarborDesk.ActivityIsland.QAPlayer.v1"
CLOSE, METRICS = 0x10, 0x8000 + 0x4D0
GET_TEXT = bind(U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
GET_RECT = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
GET_CLIENT = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
GET_MENU = bind(U, "GetMenu", w.HMENU, w.HWND)
MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
IS_VISIBLE = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
GET_DPI = bind(U, "GetDpiForWindow", w.UINT, w.HWND)
GET_PROCESS_TIMES = bind(K, "GetProcessTimes", w.BOOL, w.HANDLE, *([c.POINTER(w.FILETIME)] * 4))
GET_HANDLE_COUNT = bind(K, "GetProcessHandleCount", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
OPEN_INPUT = bind(U, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
USER_INFO = bind(U, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
SET_THREAD_DESKTOP = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
GET_FOREGROUND = bind(U, "GetForegroundWindow", w.HWND)
FILE_MAP = bind(K, "OpenFileMappingW", w.HANDLE, w.DWORD, w.BOOL, w.LPCWSTR)
MAP_VIEW = bind(K, "MapViewOfFile", c.c_void_p, w.HANDLE, w.DWORD, w.DWORD, w.DWORD, c.c_size_t)
UNMAP = bind(K, "UnmapViewOfFile", w.BOOL, c.c_void_p)
OPEN_EVENT = bind(K, "OpenEventW", w.HANDLE, w.DWORD, w.BOOL, w.LPCWSTR)
SET_EVENT = bind(K, "SetEvent", w.BOOL, w.HANDLE)


class GuiInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("flags", w.DWORD)] + [
        (name, w.HWND) for name in ("active", "focus", "capture", "menu", "move", "caret")
    ] + [("rect", w.RECT)]


GUI_INFO = bind(U, "GetGUIThreadInfo", w.BOOL, w.DWORD, c.POINTER(GuiInfo))


def require(condition, reason):
    if not condition:
        raise AssertionError(reason)


def until(predicate, reason, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.025)
    raise AssertionError(reason)


def caption(hwnd):
    buffer = c.create_unicode_buffer(8192)
    message(hwnd, 0x000D, len(buffer), c.addressof(buffer))
    return buffer.value


def status(hwnd):
    return caption(control(hwnd, 7402))


def metrics(hwnd):
    return [message(hwnd, METRICS, n) for n in range(7)]


def cpu_seconds(process):
    fields = [w.FILETIME() for _ in range(4)]
    require(GET_PROCESS_TIMES(process.hProcess, *map(c.byref, fields)), "GetProcessTimes failed")
    return sum((f.dwHighDateTime << 32) | f.dwLowDateTime for f in fields[2:]) / 10_000_000


def handles(process):
    value = w.DWORD()
    require(GET_HANDLE_COUNT(process.hProcess, c.byref(value)), "GetProcessHandleCount failed")
    return value.value


def input_identity():
    desk = OPEN_INPUT(0, False, 1)
    require(desk, "OpenInputDesktop failed")
    try:
        return desk_name(desk)
    finally:
        require(close(desk), "CloseDesktop(input) failed")


def desk_name(desk):
    name = c.create_unicode_buffer(256)
    used = w.DWORD()
    require(USER_INFO(desk, 2, name, c.sizeof(name), c.byref(used)), "desktop identity failed")
    return name.value


class Desktop:
    def __init__(self):
        self.name = "HarborIslandQA-" + uuid.uuid4().hex
        self.handle = create(self.name, None, None, 0, 0x10000000, None)
        require(self.handle, "CreateDesktop failed")
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=1)

    def gui(self, process):
        def query():
            require(SET_THREAD_DESKTOP(self.handle), "SetThreadDesktop(query) failed")
            info = GuiInfo()
            info.size = c.sizeof(info)
            require(GUI_INFO(process.tid, c.byref(info)), "GetGUIThreadInfo failed")
            return info.active, info.focus
        return self.pool.submit(query).result(timeout=4)

    def shutdown(self):
        self.pool.shutdown(wait=True)
        require(close(self.handle), "private desktop still has live resources")


class OwnedProcess:
    def __init__(self, exe, desk, local, args, cls):
        self.desk, self.cls, self.hwnd = desk, cls, None
        self.proc = Proc()
        self.forced = False
        env = dict(os.environ, LOCALAPPDATA=str(local))
        block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k, v in sorted(env.items(), key=lambda kv: kv[0].upper())) + "\0\0")
        start = Startup()
        start.cb = c.sizeof(start)
        start.lpDesktop = desk.name
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *map(str, args)]))
        require(launch(str(exe), command, None, None, False, 0x400, block, str(exe.parent), c.byref(start), c.byref(self.proc)), "CreateProcess failed")

    def window(self):
        def find():
            for h in windows(self.desk.handle, self.cls):
                owner = w.DWORD()
                getpid(h, c.byref(owner))
                if owner.value == self.proc.pid:
                    return h
            if wait(self.proc.hProcess, 0) != 258:
                raise AssertionError("host exited before native window appeared")
        self.hwnd = until(find, "native window did not appear", 20)
        return self.hwnd

    def code(self, expected=0):
        require(wait(self.proc.hProcess, 6000) == 0, "host did not naturally exit")
        code = w.DWORD()
        require(exitcode(self.proc.hProcess, c.byref(code)), "GetExitCodeProcess failed")
        require(code.value == expected, f"host exit {code.value}, expected {expected}")

    def finish(self, expected=0):
        try:
            if wait(self.proc.hProcess, 0) == 258:
                # A still-live process must have its own visible window. Never
                # count forced cleanup as a successful native exit.
                h = self.hwnd or self.window()
                message(h, CLOSE)
            self.code(expected)
        finally:
            if wait(self.proc.hProcess, 0) == 258:
                self.forced = True
                terminate(self.proc.hProcess, 71)
                wait(self.proc.hProcess, 5000)
            release(self.proc.hThread)
            release(self.proc.hProcess)


@contextlib.contextmanager
def owned(exe, desk, local, args, cls=ISLAND):
    process = OwnedProcess(exe, desk, local, args, cls)
    try:
        yield process
    finally:
        process.finish()
        require(not process.forced, "forced cleanup occurred")


class CorruptChannel:
    """Write only the explicitly launched synthetic producer's test mapping."""
    def __init__(self, ticket):
        t = json.loads(ticket.read_text(encoding="utf-8"))
        base = (f"Local\\HarborDesk.ActivityIsland.v1.{t['profile_key']}."
                f"{t['process_id']}.{t['process_created']:016x}.{t['nonce']}")
        self.mapping = FILE_MAP(6, False, base + ".state")
        self.event = OPEN_EVENT(2, False, base + ".changed")
        require(self.mapping and self.event, "owned test mapping/event unavailable")
        self.address = MAP_VIEW(self.mapping, 6, 0, 0, 4104)
        require(self.address, "owned test mapping could not be mapped")

    def inject(self, payload, length=None):
        before = c.c_uint32.from_address(self.address).value
        require(before % 2 == 0, "test producer must be quiescent")
        c.c_uint32.from_address(self.address).value = before + 1
        c.memmove(self.address + 8, payload, len(payload))
        c.c_uint32.from_address(self.address + 4).value = len(payload) if length is None else length
        c.c_uint32.from_address(self.address).value = before + 2
        require(SET_EVENT(self.event), "SetEvent(test) failed")
        return c.string_at(self.address, 4104)

    def bytes(self):
        return c.string_at(self.address, 4104)

    def close(self):
        require(UNMAP(self.address), "UnmapViewOfFile(test) failed")
        release(self.event)
        release(self.mapping)


def command(hwnd, ident):
    button = control(hwnd, ident)
    message(hwnd, 0x111, ident, button)  # real BN_CLICKED, matching lParam


def idle_measure(process, hwnd, seconds=1.6):
    remaining = 60 - time.time() % 60
    if remaining <= seconds + 0.5:
        time.sleep(remaining)
    time.sleep(0.2)
    before, cpu = metrics(hwnd), cpu_seconds(process.proc)
    started = time.monotonic()
    time.sleep(seconds)
    elapsed = time.monotonic() - started
    after, used = metrics(hwnd), cpu_seconds(process.proc) - cpu
    assert_no_idle_activity(before, after, used)
    return {"wall_seconds": round(elapsed, 4), "cpu_seconds": round(used, 6),
            "wake_delta": after[0]-before[0], "sample_delta": after[1]-before[1],
            "text_write_delta": after[2]-before[2], "timer_messages": after[4]}


def assert_no_idle_activity(before, after, used):
    require(after[:3] == before[:3], "idle/paused island woke, sampled or rewrote text")
    require(after[4] == before[4] == 0, "island received a timer")
    require(0 <= used <= 0.08, "idle island consumed more than 80 ms CPU")


def assert_stable_resources(samples):
    require(len(samples) >= 3, "too few native resource lifecycle samples")
    for metric in ("handles", "gdi", "user"):
        values = [s[metric] for s in samples[1:]]
        require(max(values) == min(values), f"resource growth across native closes: {metric}")


def check_scale_menu(hwnd, index):
    require(not GET_MENU(hwnd), "unexpected menu bar")
    menu = message(hwnd, METRICS, 7)
    states = [MENU_STATE(menu, 7440 + offset, 0) for offset in range(5)]
    require(all(value != 0xFFFFFFFF for value in states), "missing zoom entries")
    require([bool(value & 8) for value in states] == [offset == index for offset in range(5)],
            "incorrect zoom check mark")


def check_geometry(hwnd):
    parent = rect(hwnd, GET_RECT)
    visible = []
    for ident in range(7401, 7414):
        h = control(hwnd, ident)
        if IS_VISIBLE(h):
            r = rect(h, GET_RECT)
            require(r[0] >= parent[0] and r[1] >= parent[1] and r[2] <= parent[2] and r[3] <= parent[3], "control outside island")
            require(r[3]-r[1] >= font_height(h)+2, "native font line clipped")
            for other, other_r in visible:
                overlap = min(r[2], other_r[2])-max(r[0], other_r[0]) > 0 and min(r[3], other_r[3])-max(r[1], other_r[1]) > 0
                require(not overlap, f"native overlap {ident}/{other}")
            visible.append((ident, r))
    return {"size": [parent[2]-parent[0], parent[3]-parent[1]],
            "window_dpi": GET_DPI(hwnd), "visible_controls": len(visible), "heading_font_height": font_height(control(hwnd, 7401)),
            "body_font_height": font_height(control(hwnd, 7402))}


def smoke(exe, output):
    if not __debug__:
        raise ValueError("run without Python -O")
    exe = exe.resolve(strict=True)
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    local = output / "localappdata"
    local.mkdir()
    sentinel = local / "configuration-sentinel.json"
    sentinel.write_text('{"keep":"island QA configuration"}', encoding="utf-8")
    sentinel_hash = hashlib.sha256(sentinel.read_bytes()).hexdigest()
    profile = local / "HarborDesk/ActivityIsland"
    second = local / "other-profile"
    ticket, log = output / "source-ticket.private.json", output / "player.synthetic.jsonl"
    media = output / "synthetic-silence.wav"
    with wave.open(str(media), "wb") as f:
        f.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        f.writeframes(b"\0\0" * 8000 * 4)
    report = {"schema": 1, "result": "FAIL", "diagnostic_host": True,
              "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(), "checks": []}
    version = sys.getwindowsversion()
    report["host"] = {"windows": f"{version.major}.{version.minor}.{version.build}",
                      "test_surface": "never-activated private desktop"}
    input_before = input_identity()
    desk = Desktop()
    def record(name, detail):
        report["checks"].append({"name": name, "result": "PASS", "detail": detail})
    try:
        with owned(exe, desk, local, ["--island", "--profile", profile]) as island:
            hwnd = island.window()
            require("空闲" in status(hwnd), "unbound island must say idle")
            record("unbound_idle_no_spin", idle_measure(island, hwnd))
            with owned(exe, desk, local, ["--island", "--profile", second]) as other:
                other.window()
                duplicate = OwnedProcess(exe, desk, local, ["--island", "--profile", profile], ISLAND)
                try:
                    duplicate.code()
                finally:
                    duplicate.finish()
                require(len(windows(desk.handle, ISLAND)) == 2, "profile instance isolation failed")
                key(other.hwnd, 0x1B)
                other.code()
            record("independent_profiles_and_duplicate", {"simultaneous_windows": 2, "duplicate_exit": 0})

        with owned(exe, desk, local, ["--player", "--profile", profile, "--media", media,
                 "--ticket-out", ticket, "--log", log, "--activate-fixture"], PLAYER) as player:
            player.window()
            until(ticket.exists, "real producer ticket not published")
            prior_active, prior_focus = desk.gui(player.proc)
            require(prior_focus, "private sentinel has no keyboard focus evidence")
            args = ["--island", "--profile", profile, "--ticket", ticket]
            with owned(exe, desk, local, args) as island:
                hwnd = island.window()
                require("空闲" in status(hwnd), "bound player starts idle")
                after_active, after_focus = desk.gui(player.proc)
                island_active, island_focus = desk.gui(island.proc)
                require((prior_active, prior_focus) == (after_active, after_focus), "island stole sentinel focus")
                require(not island_focus, "island acquired initial keyboard focus")
                record("passive_initial_focus", {"sentinel_focus_preserved": True, "island_has_focus": False})
                command(player.hwnd, 7801)
                until(lambda: "正在播放" in status(hwnd), "actual playback not observed")
                until(lambda: any(json.loads(line).get("position_ms", 0) and json.loads(line)["position_ms"] >= 1000
                                  for line in log.read_text().splitlines()), "backend position did not advance")
                command(player.hwnd, 7802)
                until(lambda: "已暂停" in status(hwnd), "actual pause not observed")
                record("actual_pause_no_spin", idle_measure(island, hwnd))
                command(player.hwnd, 7802)
                until(lambda: "正在播放" in status(hwnd), "actual resume not observed")
                command(player.hwnd, 7803)
                until(lambda: "空闲" in status(hwnd), "actual player release did not become idle")
                record("actual_play_pause_resume_release", {"backend": "Windows Media Foundation", "synthetic_media": True})

                geometry = []
                key(hwnd, 0x75)  # F6
                until(lambda: message(hwnd, METRICS, 5) == 1, "F6 did not expand")
                for index, scale in enumerate((75, 100, 125, 150, 200)):
                    message(hwnd, 0x111, 7440+index)
                    require(message(hwnd, METRICS, 6) == scale, "component scale command ignored")
                    check_scale_menu(hwnd, index)
                    geometry.append({"scale_percent": scale, **check_geometry(hwnd)})
                require(geometry[0]["size"] != geometry[-1]["size"], "scale extremes did not change size")
                message(hwnd, 0x111, 7441)
                photograph(desk.handle, hwnd, output / "expanded-100.png")
                # Native Tab navigation must leave the readonly multiline edit.
                key(hwnd, 9)
                until(lambda: desk.gui(island.proc)[1] == control(hwnd, 7404), "Tab did not enter first button")
                key(control(hwnd, 7404), 9)
                until(lambda: desk.gui(island.proc)[1] == control(hwnd, 7405), "Tab did not reach close")
                key(control(hwnd, 7405), 9)
                until(lambda: desk.gui(island.proc)[1] == control(hwnd, 7406), "Tab did not reach details")
                key(control(hwnd, 7406), 9)
                until(lambda: desk.gui(island.proc)[1] == control(hwnd, 7404), "Tab trapped in details")
                record("five_scales_and_native_keyboard", geometry)

                channel = CorruptChannel(ticket)
                try:
                    for name, body, category, length in [
                        ("corrupt", b"{broken", "损坏", None),
                        ("future", b'{"version":99,"future":true}', "较新版本", None),
                        ("oversize", b"{}", "损坏", 5000),
                    ]:
                        before = channel.inject(body, length)
                        until(lambda: category in status(hwnd), f"{name} state not surfaced")
                        time.sleep(0.15)
                        require(channel.bytes() == before, "reader modified bad source bytes")
                        record(f"{name}_read_only", {"source_bytes_preserved": True})
                    command(player.hwnd, 7801)
                    until(lambda: "正在播放" in status(hwnd), "valid transition did not recover bad state")
                    until(lambda: "播放结束" in status(hwnd), "natural backend end not observed", 12)
                    record("recovery_and_natural_completion", {"corrupt_state_recovered": True, "natural_end": True})
                finally:
                    channel.close()

                before_handles = handles(island.proc)
                command(player.hwnd, 7804)
                until(lambda: "活动源已关闭" in status(hwnd), "publisher close not observed")
                until(lambda: handles(island.proc) <= before_handles-3, "source subscription handles not released")
                record("publisher_close_releases_subscription", {"released_handles_at_least": 3})
                key(control(hwnd, 7404), 0x1B)
                island.code()

            # Same ticket cannot be opened for a different profile.
            with owned(exe, desk, local, ["--island", "--profile", second, "--ticket", ticket]) as wrong:
                wrong.window()
                require("profile 不匹配" in status(wrong.hwnd), "wrong-profile source accepted")
                record("wrong_profile_rejected", {"visible_category": "WrongProfile"})

        # A ticket belonging to the now normally-exited producer is stale.
        with owned(exe, desk, local, ["--island", "--profile", profile, "--ticket", ticket]) as stale:
            stale.window()
            require("不可用" in status(stale.hwnd), "dead producer reported as active")
            record("dead_source_not_active", {"visible_unavailable": True})

        # Full Unicode titles are native edit text, including literal '&'.
        # Close the actual source window while the reader is still connected.
        long_title = "QA & 原生长标题 " + "音乐测试" * 124
        ticket2, log2 = output / "long-source-ticket.private.json", output / "long-player.synthetic.jsonl"
        with owned(exe, desk, local, ["--player", "--profile", profile, "--media", media,
                "--title", long_title, "--ticket-out", ticket2, "--log", log2], PLAYER) as player:
            player.window()
            until(ticket2.exists, "long-title source ticket missing")
            with owned(exe, desk, local, ["--island", "--profile", profile, "--ticket", ticket2]) as island:
                hwnd = island.window()
                command(player.hwnd, 7801)
                until(lambda: "正在播放" in status(hwnd), "long-title actual playback missing")
                command(player.hwnd, 7802)
                until(lambda: "已暂停" in status(hwnd), "long-title actual pause missing")
                require(caption(control(hwnd, 7403)) == long_title, "title was altered")
                key(hwnd, 0x75)
                until(lambda: message(hwnd, METRICS, 5) == 1, "long-title expand missing")
                details = control(hwnd, 7406)
                require(long_title in caption(details), "full title missing from accessible detail text")
                lines = message(details, 0x00BA)  # EM_GETLINECOUNT
                require(lines > 10, "long title not wrapped into readable lines")
                message(details, 0x00B1, 0, 0)  # EM_SETSEL start
                message(details, 0x00B7)  # EM_SCROLLCARET
                first = message(details, 0x00CE)
                key(details, 0x22)  # PageDown: retained by readonly EDIT
                until(lambda: message(details, 0x00CE) > first, "PageDown swallowed in readonly details")
                record("long_title_and_readonly_scroll", {"title_chars": len(long_title), "native_wrapped_lines": lines,
                    "literal_ampersand_preserved": True, "page_down_scrolls": True})
                message(player.hwnd, CLOSE)
                player.code()
                until(lambda: "活动源已关闭" in status(hwnd) or "活动源已退出" in status(hwnd), "live source normal exit not observed")
                record("live_source_normal_exit", {"producer_exit_code": 0, "reader_not_active": True})

        cycles_report = output / "cycles.json"
        cycles_records = output / "cycle-records"
        cycles_records.mkdir()
        cycles = OwnedProcess(exe, desk, local, ["--island", "--profile", profile,
                    "--cycles", "12", "--report", cycles_report, "--cycle-records", cycles_records], ISLAND)
        try:
            for index in range(12):
                h = cycles.window()
                message(h, CLOSE)
                # Explicit completed-cycle marker avoids racing HWND reuse.
                until(lambda: (cycles_records / f"cycle-{index+1:02}.json").exists(), "cycle close not processed", 5)
                cycles.hwnd = None
            cycles.code()
        finally:
            cycles.finish()
        samples = json.loads(cycles_report.read_text())["after_close"]
        assert_stable_resources(samples)
        record("twelve_normal_open_close_cycles", {"after_close": samples, "stable_after_warmup": True})
        require(hashlib.sha256(sentinel.read_bytes()).hexdigest() == sentinel_hash, "configuration sentinel changed")
        require(not profile.exists() and not second.exists(), "island created profile files")
        record("profile_read_only", {"sentinel_unchanged": True, "profile_directories_created": False})
        report["result"] = "PASS"
    except Exception as error:
        report["error"] = {"type": type(error).__name__, "message": str(error).replace(str(output), "<qa>").replace(str(exe), "<host>")}
        raise
    finally:
        try:
            desk.shutdown()
            report["private_desktop_closed"] = True
            report["input_desktop_preserved"] = input_identity() == input_before
            require(report["input_desktop_preserved"], "physical input desktop changed")
        except Exception as error:
            report["result"] = "FAIL"
            report["cleanup_error"] = type(error).__name__ + ": " + str(error)
            raise
        finally:
            report["physical_desktop_switches"] = 0
            report["system_settings_changed"] = False
            with (output / "result.json").open("x", encoding="utf-8") as f:
                json.dump(report, f, ensure_ascii=False, indent=2)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(smoke(args.exe, args.output), ensure_ascii=False))
