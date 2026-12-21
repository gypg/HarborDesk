"""Real Dock menu -> native closed list -> original browser restore after rebinding."""
from pathlib import Path
import argparse
import ctypes as c
from ctypes import wintypes as w
import importlib.util
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

R = Path(__file__).resolve().parent
TOOLS = R.parent if (R.parent / "edge_history_ui_smoke.py").is_file() else R.parent / "product50-5/source/tools"
sys.path.insert(0, str(TOOLS))
from edge_history_ui_smoke import (DockSession, _digest, _wait_for, _drop_shortcut,
    _edge_context, _menu_rows, _activate_menu_id, _message, EDGE_PROFILE, OPEN_PROCESS, _process_image)
from edge_real_profile_smoke import OwnedJob, _windows, POST, WM_CLOSE
from p1_window_smoke import K, U, bind, wait, getpid, release
from p2_actions_smoke import window
from owned_job import active

spec = importlib.util.spec_from_file_location("current_chromium_ws", R / "replay_chromium.py")
WS = importlib.util.module_from_spec(spec)
spec.loader.exec_module(WS)
WebSocket = WS.WebSocket
EXIT = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
CHILD = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
TEXT = bind(U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)


def text(hwnd):
    buffer = c.create_unicode_buffer(16384)
    TEXT(hwnd, buffer, len(buffer))
    return buffer.value


def shortcut(path, executable, arguments):
    payload = {"path": str(path), "exe": str(executable), "args": subprocess.list2cmdline(arguments)}
    script = r'''$ErrorActionPreference='Stop'
$p=ConvertFrom-Json $env:HARBOR_G2_OWNED_SHORTCUT
$s=New-Object -ComObject WScript.Shell
$l=$s.CreateShortcut($p.path)
$l.TargetPath=$p.exe
$l.Arguments=$p.args
$l.Save()
'''
    result = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
        env={**os.environ, "HARBOR_G2_OWNED_SHORTCUT": json.dumps(payload, ensure_ascii=False)},
        capture_output=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    if result.returncode or not path.is_file():
        raise RuntimeError("Owned native shortcut creation failed: " + result.stderr.decode(errors="replace"))


def main():
    parser = argparse.ArgumentParser()
    for name in ("out", "product", "extension"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--edge", type=Path, default=Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"))
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() or not out.name.startswith("HarborEdgeHistoryUI-"):
        raise RuntimeError("Fresh explicitly owned Dock shortcut QA root required")
    out.mkdir(parents=True)
    local, fixtures = out / "local", out / "fixtures"
    local.mkdir()
    fixtures.mkdir()
    user, other_user = local / "e", out / "other-edge-data"
    user.mkdir(parents=True)
    other_user.mkdir()
    primary_args = [f"--user-data-dir={user}", f"--profile-directory={EDGE_PROFILE}"]
    other_args = [f"--user-data-dir={other_user}", "--profile-directory=Other"]
    primary_link, other_link = fixtures / "primary.lnk", fixtures / "other.lnk"
    shortcut(primary_link, args.edge.resolve(), primary_args)
    shortcut(other_link, args.edge.resolve(), other_args)
    docs = []
    for letter in ("A", "B", "Other"):
        file = out / ("owned-" + letter + ".html")
        document = {"title": f"Harbor G2 Dock {letter} {out.name}", "url": file.as_uri(),
            "marker": f"owned-dock-{letter}-{out.name}"}
        file.write_text(f'<!doctype html><meta charset="utf-8"><title>{document["title"]}</title><p id="proof">{document["marker"]}</p>', "utf8")
        docs.append(document)
    proof = {"schema": 1, "passed": False, "kind": "actual_dock_menu_and_captured_browser_profile_restore",
        "product": str(args.product.resolve()), "product_sha256": _digest(args.product),
        "browser": str(args.edge.resolve()), "browser_sha256": _digest(args.edge),
        "extension_files": {p.name: _digest(p) for p in args.extension.iterdir() if p.is_file()},
        "documents": docs, "personal_profile_copied": False, "global_input": False}
    job, sockets, child_handle = OwnedJob(), [], None
    try:
        with DockSession(args.product, local, out) as dock:
            job.assign(dock.process.hProcess)
            proof["desktop"] = dock.name
            proof["dock_pid"] = dock.process.pid
            service = local / "HarborDesk/InteractiveDock"
            endpoint_file = service / "browser-session-endpoint-v1.json"
            _wait_for(endpoint_file.is_file, "actual Dock-owned sessions server", 15)
            endpoint = json.loads(endpoint_file.read_text("utf8"))
            if endpoint["pid"] != dock.process.pid:
                raise AssertionError("Sessions server is not owned by the tested Dock")
            proof["service_pid"] = endpoint["pid"]
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

            def request(port, path, body=None, secret=None, method=None):
                data = json.dumps(body).encode("utf8") if body is not None else None
                headers = {"Content-Type": "application/json"}
                if secret:
                    headers["X-Harbor-Token"] = secret
                req = urllib.request.Request(f"http://127.0.0.1:{port}" + path, data, headers, method=method)
                deadline = time.monotonic() + 5
                while True:
                    try:
                        with opener.open(req, timeout=max(.1, min(2, deadline-time.monotonic()))) as response:
                            raw = response.read().decode("utf8")
                            try:
                                return json.loads(raw)
                            except json.JSONDecodeError:
                                return raw
                    except (urllib.error.URLError, ConnectionError, TimeoutError) as error:
                        proof.setdefault("bounded_transport_attempts", []).append({"path": path.split("?")[0], "error": repr(error)})
                        if time.monotonic() >= deadline:
                            raise
                        time.sleep(.05)

            def bound(arguments):
                path = service / "dock-layout-v2.json"
                if not path.is_file():
                    return None
                row = json.loads(path.read_text("utf8"))
                entries = [e for e in row.get("entries", []) if e.get("browser") == 0]
                return row if len(entries) == 1 and entries[0].get("pin", {}).get("args") == arguments and Path(entries[0]["pin"]["path"]).resolve() == args.edge.resolve() else None

            _drop_shortcut(dock.hwnd, dock.desktop, args.product, primary_link, local)
            proof["primary_dock_binding"] = _wait_for(lambda: bound(primary_args), "native dropped primary profile exact argv", 15)
            binding = {"browser": "edge", "executable": str(args.edge.resolve()), "args": primary_args,
                "profile": str(user / EDGE_PROFILE), "label": EDGE_PROFILE}
            link = request(endpoint["port"], "/register", binding, endpoint["secret"])["link"]
            argv = [*primary_args, "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check",
                "--disable-sync", "--disable-background-networking", "--disable-background-mode",
                f"--load-extension={args.extension.resolve()}", f"--disable-extensions-except={args.extension.resolve()}", "about:blank"]
            browser = job.spawn(args.edge.resolve(), argv, dock.name, local, out)
            _wait_for((user / "DevToolsActivePort").is_file, "primary Edge CDP", 25)
            port = int((user / "DevToolsActivePort").read_text("utf8").splitlines()[0])
            proof["browser_version"] = request(port, "/json/version")
            connection = {"port": endpoint["port"], "token": link["token"], "browser": "edge", "label": EDGE_PROFILE}
            options = "chrome-extension://" + WS.EXTENSION_ID + "/options.html#" + urllib.parse.quote(json.dumps(connection, separators=(",", ":")), safe="")
            target = request(port, "/json/new?" + urllib.parse.quote(options, safe=""), method="PUT")
            _wait_for(lambda: next((t for t in request(port, "/json/list") if t["id"] == target["id"] and t.get("title") == "HarborDock 浏览器会话连接"), None), "installed profile extension", 20)

            def snapshot():
                return request(endpoint["port"], "/snapshot", {"token": link["token"]}, endpoint["secret"])

            _wait_for(lambda: snapshot().get("live"), "Dock native service receives primary extension", 20)
            targets = []
            for document in docs[:2]:
                target = request(port, "/json/new?" + urllib.parse.quote(document["url"], safe=""), method="PUT")
                targets.append(target)
                _wait_for(lambda: next((t for t in request(port, "/json/list") if t["id"] == target["id"] and t.get("title") == document["title"]), None), "owned primary document", 15)
            request(port, "/json/close/" + targets[1]["id"])

            def closed():
                value = snapshot()
                return value if value.get("live") and any(t["title"] == docs[1]["title"] and t["url"] == docs[1]["url"] for t in value.get("state", {}).get("detail", [])) else None

            proof["closed_snapshot"] = _wait_for(closed, "Dock server actual closed B", 20)
            other = job.spawn(args.edge.resolve(), [*other_args, "--remote-debugging-port=0", "--no-first-run",
                "--no-default-browser-check", "--disable-background-networking", "--disable-background-mode", docs[2]["url"]], dock.name, local, out)
            _wait_for((other_user / "DevToolsActivePort").is_file, "other independent Edge CDP", 25)
            other_port = int((other_user / "DevToolsActivePort").read_text("utf8").splitlines()[0])

            def other_page():
                return next((t for t in request(other_port, "/json/list") if t.get("url") == docs[2]["url"] and t.get("title") == docs[2]["title"]), None)

            proof["other_page_before"] = _wait_for(other_page, "other profile exact page before action", 15)
            popup, menu = _edge_context(dock.hwnd, dock.desktop, local)
            rows = _menu_rows(menu)
            proof["actual_menu"] = rows
            if len([r for r in rows if r["id"] == 217 and not r["disabled"]]) != 1:
                raise AssertionError("Actual Dock recently-closed menu missing")
            _activate_menu_id(dock.hwnd, dock.desktop, menu, rows, 217)
            panel = _wait_for(lambda: window(dock.desktop, "HarborDesk.BrowserClosedSessions.v1"), "Dock-created native closed sessions window", 15)
            pid = w.DWORD()
            getpid(panel, c.byref(pid))
            child_handle = OPEN_PROCESS(0x100000 | 0x1000, False, pid.value)
            if not child_handle or _process_image(child_handle) != args.product.resolve():
                raise AssertionError("Dock-created panel image identity mismatch")
            proof["panel_pid"] = pid.value
            proof["panel_title_before"] = text(panel)
            listing = CHILD(panel, 6811)

            def native_rows():
                count = _message(listing, 0x18B)
                result = []
                for index in range(count):
                    length = _message(listing, 0x18A, index)
                    buffer = c.create_unicode_buffer(length + 1)
                    _message(listing, 0x189, index, c.cast(buffer, c.c_void_p).value)
                    result.append(buffer.value)
                return result

            proof["native_list_before"] = _wait_for(lambda: (r if any(docs[1]["title"] in t and docs[1]["url"] in t for t in r) else None) if (r := native_rows()) else None, "native Dock panel exact closed title/URL", 15)
            _drop_shortcut(dock.hwnd, dock.desktop, args.product, other_link, local)
            proof["rebound_dock_binding"] = _wait_for(lambda: bound(other_args), "Dock now bound to Other while child retains primary", 15)
            proof["panel_title_after_rebind"] = text(panel)
            if proof["panel_title_after_rebind"] != proof["panel_title_before"] or EDGE_PROFILE not in text(panel):
                raise AssertionError("Panel lost its captured primary profile identity")
            current_rows = native_rows()
            selected = next(i for i, value in enumerate(current_rows) if docs[1]["title"] in value and docs[1]["url"] in value)
            _message(listing, 0x186, selected)
            _message(panel, 0x111, 6814, 0)
            proof["actual_native_restore_status"] = text(CHILD(panel, 6812))
            proof["restore_ack"] = request(endpoint["port"], "/result", {"token": link["token"]}, endpoint["secret"])["ack"]
            deadline = time.monotonic() + 15
            restored = _wait_for(lambda: next((t for t in request(port, "/json/list") if t.get("url") == docs[1]["url"] and t.get("title") == docs[1]["title"]), None), "native-panel restored exact B page", 15)
            ws = WebSocket(restored["webSocketDebuggerUrl"])
            sockets.append(ws)
            expected = {k: docs[1][k] for k in ("title", "url", "marker")}

            def restored_document():
                value = ws.evaluate('({title:document.title,url:location.href,marker:document.getElementById("proof")?.textContent})')
                proof.setdefault("restored_observations", []).append(value)
                return value if value == expected else None

            proof["restored_document"] = _wait_for(restored_document, "native-panel restored B exact DOM", max(.1, deadline-time.monotonic()))
            proof["other_page_after"] = other_page()
            if not proof["other_page_after"] or proof["other_page_after"]["id"] != proof["other_page_before"]["id"]:
                raise AssertionError("Native restore changed the other browser profile")
            proof["restore_method"] = "actual Dock menu217 -> native list6811 -> native button6814 -> captured-profile sessions.restore; no navigation after B close"
            for ws in sockets:
                ws.close()
            sockets = []
            _message(panel, WM_CLOSE)
            if wait(child_handle, 10000) == 258:
                raise RuntimeError("Native panel natural exit deadline")
            code = w.DWORD()
            EXIT(child_handle, c.byref(code))
            proof["panel_natural_exit_code"] = code.value
            for process in (browser, other):
                for native in _windows(dock.desktop, process.pid):
                    POST(native["hwnd"], WM_CLOSE, 0, 0)
                if wait(process.hProcess, 10000) == 258:
                    raise RuntimeError("Owned browser natural exit deadline")
                EXIT(process.hProcess, c.byref(code))
                proof.setdefault("browser_natural_exits", []).append({"pid": process.pid, "exit_code": code.value})
            _message(dock.hwnd, WM_CLOSE)
            if wait(dock.process.hProcess, 10000) == 258:
                raise RuntimeError("Actual Dock server natural exit deadline")
            EXIT(dock.process.hProcess, c.byref(code))
            proof["dock_natural_exit_code"] = code.value
            _wait_for(lambda: active(job) == 0, "actual Dock/browser/panel Job naturally empty", 10)
            proof["job_active_before_close"] = active(job)
            proof["passed"] = proof["restore_ack"].get("ok") is True and proof["restored_document"] == expected and proof["panel_natural_exit_code"] == proof["dock_natural_exit_code"] == 0 and all(r["exit_code"] == 0 for r in proof["browser_natural_exits"])
    except BaseException as error:
        proof["error"] = repr(error)
        try:
            proof["job_active_on_error"] = active(job)
        except OSError:
            pass
    finally:
        for ws in sockets:
            ws.close()
        if child_handle:
            release(child_handle)
        job.close()
        with (out / "verified.json").open("x", encoding="utf8") as stream:
            json.dump(proof, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
    print(json.dumps({k: v for k, v in proof.items() if k in ("passed", "error", "restore_method", "job_active_before_close")}, ensure_ascii=False), flush=True)
    return 0 if proof["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
