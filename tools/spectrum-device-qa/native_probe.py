"""Validate private GDI readback with generated bars, without any audio API.

This is an observer capability probe, never a device/product qualification.
"""
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import subprocess
import sys
import time
import uuid

from policy import Failure, Pending, require
from win_panel import Native, Panel, START, STOP, STATUS, INFO, GRAPH, HELP, bind


def serve():
    n = Native()
    # This QA-owned window has no text entry. Keep its private test thread out
    # of IME/TSF COM teardown; this never changes the product or an input desktop.
    thread_id = bind(n.k, "GetCurrentThreadId", w.DWORD)()
    imm = c.WinDLL("imm32", use_last_error=True)
    require(bind(imm, "ImmDisableIME", w.BOOL, w.DWORD)(thread_id), "probe_private_thread_ime_setup_failed")
    proc_type = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    default = bind(n.u, "DefWindowProcW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    module = bind(n.k, "GetModuleHandleW", w.HMODULE, w.LPCWSTR)(None)
    create = bind(n.u, "CreateWindowExW", w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD, c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU, w.HMODULE, c.c_void_p)
    settext = bind(n.u, "SetWindowTextW", w.BOOL, w.HWND, w.LPCWSTR)
    invalidate = bind(n.u, "InvalidateRect", w.BOOL, w.HWND, c.c_void_p, w.BOOL)
    destroy = bind(n.u, "DestroyWindow", w.BOOL, w.HWND)
    quit_ = bind(n.u, "PostQuitMessage", None, c.c_int)
    brush = bind(n.u, "GetSysColorBrush", w.HBRUSH, c.c_int)
    fill = bind(n.u, "FillRect", c.c_int, w.HDC, c.POINTER(w.RECT), w.HBRUSH)
    class Paint(c.Structure):
        _fields_ = [("dc", w.HDC), ("erase", w.BOOL), ("rect", w.RECT), ("restore", w.BOOL), ("update", w.BOOL), ("reserved", c.c_byte * 32)]
    begin = bind(n.u, "BeginPaint", w.HDC, w.HWND, c.POINTER(Paint))
    end = bind(n.u, "EndPaint", w.BOOL, w.HWND, c.POINTER(Paint))
    levels, children = [0.] * 24, {}
    @proc_type
    def graph_proc(hwnd, msg, wp, lp):
        if msg != 0x000f:
            return default(hwnd, msg, wp, lp)
        p = Paint(); dc = begin(hwnd, c.byref(p)); rect = w.RECT()
        n.GetClientRect(hwnd, c.byref(rect)); fill(dc, c.byref(rect), brush(5))
        bottom, available = rect.bottom - 4, rect.bottom - 12
        for i, level in enumerate(levels):
            height = int(level * available)
            if height:
                x = rect.right * i // 24; right = rect.right * (i + 1) // 24
                bar = w.RECT(x + 1, bottom - height, max(right - 1, x + 2), bottom)
                fill(dc, c.byref(bar), brush(13))
        baseline = w.RECT(0, bottom, rect.right, bottom + 1)
        fill(dc, c.byref(baseline), brush(8)); end(hwnd, c.byref(p))
        return 0
    @proc_type
    def window_proc(hwnd, msg, wp, lp):
        if msg == 0x0001:
            for i, (id_, class_, label, x, y, width, height) in enumerate([
                (START, "BUTTON", "Synthetic start", 10, 10, 120, 30),
                (STOP, "BUTTON", "Synthetic stop", 140, 10, 120, 30),
                (STATUS, "STATIC", "Synthetic raster only", 10, 45, 400, 25),
                (INFO, "STATIC", "No audio APIs", 10, 70, 400, 25),
                (GRAPH, "HarborSpectrumQA.Raster.v1", "", 10, 100, 480, 200),
                (HELP, "STATIC", "Private desktop observer probe", 10, 310, 480, 25),
            ]):
                children[id_] = create(0, class_, label, 0x50000000, x, y, width, height, hwnd, id_, module, None)
            return 0
        if msg == 0x0111:
            levels[:] = [0.] * 24
            if wp & 0xffff == START:
                levels[8], levels[17] = .75, .6
            settext(children[STATUS], "Synthetic raster only")
            invalidate(children[GRAPH], None, False)
            return 0
        if msg == 0x0010:
            destroy(hwnd); return 0
        if msg == 0x0002:
            quit_(0); return 0
        return default(hwnd, msg, wp, lp)
    class WndClass(c.Structure):
        _fields_ = [("size", w.UINT), ("style", w.UINT), ("proc", proc_type), ("class_extra", c.c_int), ("window_extra", c.c_int),
                    ("instance", w.HINSTANCE), ("icon", w.HICON), ("cursor", w.HANDLE), ("background", w.HBRUSH),
                    ("menu", w.LPCWSTR), ("class_name", w.LPCWSTR), ("small_icon", w.HICON)]
    register = bind(n.u, "RegisterClassExW", w.WORD, c.POINTER(WndClass))
    for name, proc in [("HarborDesk.AudioSpectrumPanel.v1", window_proc), ("HarborSpectrumQA.Raster.v1", graph_proc)]:
        wc = WndClass(); wc.size, wc.proc, wc.instance, wc.background, wc.class_name = c.sizeof(wc), proc, module, brush(5), name
        require(register(c.byref(wc)), "probe_register_class_failed")
    hwnd = create(0, "HarborDesk.AudioSpectrumPanel.v1", "Synthetic raster observer probe", 0x00cf0000, 0, 0, 540, 400, None, None, module, None)
    require(hwnd, "probe_create_window_failed")
    bind(n.u, "ShowWindow", w.BOOL, w.HWND, c.c_int)(hwnd, 4)
    get = bind(n.u, "GetMessageW", c.c_int, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT)
    translate = bind(n.u, "TranslateMessage", w.BOOL, c.POINTER(w.MSG))
    dispatch = bind(n.u, "DispatchMessageW", c.c_ssize_t, c.POINTER(w.MSG))
    msg = w.MSG()
    while get(c.byref(msg), None, 0, 0) > 0:
        translate(c.byref(msg)); dispatch(c.byref(msg))


def probe(root):
    from spectrum_device_qa import profile_environment
    root = Path(root).resolve(); root.mkdir(parents=True, exist_ok=True)
    def stage(value):
        (root / "native-stage.json").write_text(json.dumps(dict(stage=value, at=time.strftime("%Y-%m-%dT%H:%M:%S%z"))) + "\n", encoding="utf-8")
    panel = Panel(Path(sys.executable), ["-B", str(Path(__file__).resolve()), "--serve"], profile_environment(root / "profile"))
    stage("create_private_fixture")
    with panel:
        stage("initial_raster")
        panel.wait(lambda: max(panel.levels()) <= .02, "synthetic_raster_not_initially_zero")
        require(not panel.threads(), "synthetic_probe_created_capture_thread")
        panel.click(START)
        stage("started_raster")
        panel.wait(lambda: abs(panel.levels()[8] - .75) < .02 and abs(panel.levels()[17] - .6) < .02, "synthetic_raster_observer_wrong_bands")
        panel.click(STOP)
        stage("stopped_raster")
        panel.wait(lambda: max(panel.levels()) <= .02, "synthetic_raster_not_cleared")
        stage("hide_show"); panel.hide(); panel.show()
        panel.wait(lambda: max(panel.levels()) <= .02, "restored_synthetic_raster_not_zero")
        stage("normal_close")
    stage("process_reaped")
    require(not panel.forced_cleanup, "synthetic_probe_forced_cleanup")
    require(panel.native.GetForegroundWindow() == panel.foreground, "synthetic_probe_foreground_changed")
    return dict(status="pass", qualification="synthetic_observer_capability_only", audio_api_calls=0,
                graph_method=panel.capture_method, foreground_unchanged=True, owned_process_reaped=True,
                private_fixture_thread_ime_disabled=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["--serve"]:
        serve()
    elif sys.argv[1] == "--worker":
        root = Path(sys.argv[2]); root.mkdir(parents=True, exist_ok=True)
        try:
            result = probe(root)
        except (Pending, Failure) as error:
            result = dict(status="pending" if isinstance(error, Pending) else "fail",
                          qualification="synthetic_observer_capability_only", audio_api_calls=0,
                          reason=str(error))
        (root / "native-observer.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(result))
        sys.exit({"pass": 0, "fail": 1, "pending": 2}[result["status"]])
    else:
        root = Path(sys.argv[1]).resolve(); root.mkdir(parents=True, exist_ok=True)
        root = root / (time.strftime("run-%Y%m%d-%H%M%S-") + uuid.uuid4().hex[:8])
        root.mkdir()
        try:
            child = subprocess.run([sys.executable, "-B", str(Path(__file__).resolve()), "--worker", str(root)],
                                   capture_output=True, timeout=20, creationflags=subprocess.CREATE_NO_WINDOW)
            path = root / "native-observer.json"
            if path.is_file():
                result = json.loads(path.read_text(encoding="utf-8"))
            else:
                result = dict(status="fail", reason="observer_worker_result_missing", audio_api_calls=0)
        except subprocess.TimeoutExpired:
            result = dict(status="fail", reason="observer_worker_timeout_owned_job_cleanup", audio_api_calls=0)
        result["qualification"] = "synthetic_observer_capability_only"
        result["run_id"] = root.name
        (root / "native-observer.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(result))
        sys.exit({"pass": 0, "fail": 1, "pending": 2}[result["status"]])
