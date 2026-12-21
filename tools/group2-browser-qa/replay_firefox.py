"""Firefox's real Marionette/session API on a disposable, unactivated desktop."""
from pathlib import Path
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
import socket
import sys
import time
import urllib.parse
import urllib.request
import zipfile

R = Path(__file__).resolve().parent
TOOLS = R.parent if (R.parent / "edge_history_ui_smoke.py").is_file() else R.parent / "product50-5/source/tools"
sys.path.insert(0, str(TOOLS))
from edge_history_ui_smoke import DockSession, _digest, _wait_for
from edge_real_profile_smoke import OwnedJob
from p1_window_smoke import K, bind, wait
from owned_job import active

EXIT = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))


class Marionette:
    def __init__(self, port):
        self.socket = socket.create_connection(("127.0.0.1", port), timeout=2)
        self.socket.settimeout(20)
        self.id = 0
        self.greeting = self.read()
        if self.greeting.get("marionetteProtocol") != 3:
            raise RuntimeError("Unknown real Marionette protocol: " + str(self.greeting))

    def exact(self, size):
        result = b""
        while len(result) < size:
            part = self.socket.recv(size - len(result))
            if not part:
                raise EOFError("Owned Firefox Marionette closed")
            result += part
        return result

    def read(self):
        length = b""
        while True:
            byte = self.exact(1)
            if byte == b":":
                break
            length += byte
            if len(length) > 10 or not length.isdigit():
                raise ValueError("Marionette invalid length prefix")
        size = int(length)
        if size > 2 * 1024 * 1024:
            raise ValueError("Marionette bounded message exceeded")
        return json.loads(self.exact(size))

    def call(self, name, parameters=None):
        self.id += 1
        data = json.dumps([0, self.id, name, parameters or {}], ensure_ascii=False).encode("utf8")
        self.socket.sendall(str(len(data)).encode("ascii") + b":" + data)
        response = self.read()
        if not isinstance(response, list) or len(response) != 4 or response[:2] != [1, self.id]:
            raise RuntimeError("Marionette response identity mismatch: " + str(response))
        if response[2] is not None:
            raise RuntimeError(name + ": " + json.dumps(response[2], ensure_ascii=False))
        return response[3]

    def execute(self, script, args=None, asynchronous=False):
        response = self.call("WebDriver:ExecuteAsyncScript" if asynchronous else "WebDriver:ExecuteScript",
            {"script": script, "args": args or [], "newSandbox": True, "sandbox": "default",
             "line": 1, "filename": "HarborDock-owned-Firefox-QA"})
        return response.get("value") if isinstance(response, dict) and "value" in response else response

    def close(self):
        self.socket.close()


def unused_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def new_json(path, value):
    with path.open("x", encoding="utf8") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def main():
    parser = argparse.ArgumentParser()
    for name in ("out", "server", "extension", "firefox"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--harness-product", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists():
        raise RuntimeError("New Firefox attempt identity required")
    out.mkdir(parents=True)
    local, profile, service = out / "local", out / "firefox-profile", out / "service"
    for folder in (local, profile, service):
        folder.mkdir()
    proof = {"schema": 1, "passed": False, "kind": "actual_firefox_native_sessions_and_rust_restore",
        "server": str(args.server.resolve()), "server_sha256": _digest(args.server),
        "browser": str(args.firefox.resolve()), "browser_sha256": _digest(args.firefox),
        "extension_files": {p.name: _digest(p) for p in args.extension.iterdir() if p.is_file()},
        "other_browser_processes_touched": False, "personal_profile_copied": False,
        "protocol_source": str(R / "REFERENCES.md")}
    documents = []
    for letter in ("A", "B"):
        file = out / ("owned-" + letter + ".html")
        doc = {"title": f"Harbor G2 Firefox {letter} {out.name}", "url": file.as_uri(),
               "marker": f"owned-firefox-marker-{letter}-{out.name}"}
        file.write_text(f'<!doctype html><meta charset="utf-8"><title>{doc["title"]}</title><p id="proof">{doc["marker"]}</p>', "utf8")
        doc["sha256"] = _digest(file)
        documents.append(doc)
    proof["documents"] = documents
    manifest = json.loads((args.extension / "manifest-firefox.json").read_text("utf8"))
    extension_id = manifest["browser_specific_settings"]["gecko"]["id"]
    addon = out / "HarborDock-browser-sessions-owned.xpi"
    with zipfile.ZipFile(addon, "x", zipfile.ZIP_DEFLATED) as archive:
        for file in sorted(args.extension.iterdir()):
            if file.is_file() and file.name not in ("manifest.json", "manifest-firefox.json"):
                archive.write(file, file.name)
        archive.writestr("manifest.json", json.dumps(manifest, ensure_ascii=False).encode("utf8"))
    proof["addon"] = {"path": str(addon), "sha256": _digest(addon), "id": extension_id}
    port = unused_port()
    preferences = {"marionette.port": port, "browser.shell.checkDefaultBrowser": False,
        "browser.tabs.warnOnClose": False, "browser.warnOnQuitShortcut": False,
        "browser.sessionstore.interval": 1000, "browser.startup.homepage": "about:blank",
        "browser.startup.page": 0, "browser.aboutwelcome.enabled": False,
        "datareporting.policy.dataSubmissionEnabled": False,
        "toolkit.telemetry.reportingpolicy.firstRun": False}
    (profile / "user.js").write_text("\n".join("user_pref(" + json.dumps(k) + ", " + json.dumps(v) + ");" for k, v in preferences.items()) + "\n", "utf8")
    stop = out / "stop-service"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    job, protocol = OwnedJob(), None
    try:
        with DockSession(args.harness_product, local, out) as dock:
            proof["desktop"] = dock.name
            server = job.spawn(args.server.resolve(), ["serve", str(service), str(stop)], dock.name, local, out)
            _wait_for((service / "browser-session-endpoint-v1.json").is_file, "owned Rust sessions endpoint", 15)
            endpoint = json.loads((service / "browser-session-endpoint-v1.json").read_text("utf8"))

            def request(path, body):
                data = json.dumps(body).encode("utf8")
                req = urllib.request.Request(f'http://127.0.0.1:{endpoint["port"]}' + path, data,
                    {"Content-Type": "application/json", "X-Harbor-Token": endpoint["secret"]})
                deadline = time.monotonic() + 5
                while True:
                    try:
                        with opener.open(req, timeout=max(0.1, min(2, deadline - time.monotonic()))) as response:
                            return json.loads(response.read())
                    except (ConnectionError, TimeoutError, urllib.error.URLError) as error:
                        proof.setdefault("bounded_transport_attempts", []).append({"path": path, "error": repr(error)})
                        if time.monotonic() >= deadline:
                            raise
                        time.sleep(0.05)

            binding = {"browser": "firefox", "executable": str(args.firefox.resolve()),
                "args": ["-profile", str(profile)], "profile": str(profile), "label": "Owned Firefox"}
            registered = request("/register", binding)
            link = registered["link"]
            proof["binding"] = binding
            proof["link_sha256"] = hashlib.sha256(link["token"].encode()).hexdigest()
            previous_access = os.environ.get("MOZ_REMOTE_ALLOW_SYSTEM_ACCESS")
            os.environ["MOZ_REMOTE_ALLOW_SYSTEM_ACCESS"] = "1"
            try:
                browser = job.spawn(args.firefox.resolve(), ["-no-remote", "-profile", str(profile), "--marionette",
                    "--remote-allow-system-access", "about:blank"], dock.name, local, out)
            finally:
                if previous_access is None:
                    os.environ.pop("MOZ_REMOTE_ALLOW_SYSTEM_ACCESS", None)
                else:
                    os.environ["MOZ_REMOTE_ALLOW_SYSTEM_ACCESS"] = previous_access
            proof["owned_browser_environment"] = {"MOZ_REMOTE_ALLOW_SYSTEM_ACCESS": "1"}
            proof["browser_pid"] = browser.pid

            def connect():
                try:
                    return Marionette(port)
                except (OSError, EOFError):
                    return None

            protocol = _wait_for(connect, "owned Firefox Marionette endpoint", 30)
            proof["greeting"] = protocol.greeting
            proof["session"] = protocol.call("WebDriver:NewSession", {"pageLoadStrategy": "normal", "timeouts": {"script": 10000, "pageLoad": 20000, "implicit": 0}})
            proof["installed_addon"] = protocol.call("Addon:Install", {"path": str(addon), "temporary": True})
            protocol.call("Marionette:SetContext", {"value": "chrome"})
            uuids = protocol.execute('return Services.prefs.getStringPref("extensions.webextensions.uuids", "{}");')
            uuid = json.loads(uuids)[extension_id]
            proof["extension_uuid"] = uuid
            protocol.call("Marionette:SetContext", {"value": "content"})
            options_handle = protocol.call("WebDriver:GetWindowHandle")
            if isinstance(options_handle, dict):
                options_handle = options_handle["value"]
            connection = {"port": endpoint["port"], "token": link["token"], "browser": "firefox", "label": binding["label"]}
            options = "moz-extension://" + uuid + "/options.html#" + urllib.parse.quote(json.dumps(connection, separators=(",", ":")), safe="")
            protocol.call("WebDriver:Navigate", {"url": options})
            proof["options_observation"] = protocol.execute('return {title:document.title,origin:location.origin,status:document.getElementById("status").textContent};')

            def snapshot():
                return request("/snapshot", {"token": link["token"]})

            _wait_for(lambda: snapshot().get("live"), "real Firefox extension paired", 20)
            proof["connected"] = True
            handles = []
            for document in documents:
                created = protocol.call("WebDriver:NewWindow", {"type": "tab"})
                handle = created["handle"]
                handles.append(handle)
                protocol.call("WebDriver:SwitchToWindow", {"handle": handle})
                protocol.call("WebDriver:Navigate", {"url": document["url"]})
                actual = protocol.execute('return {title:document.title,url:location.href,marker:document.getElementById("proof").textContent};')
                if actual != {k: document[k] for k in ("title", "url", "marker")}:
                    raise AssertionError("Owned Firefox original document mismatch")
            protocol.call("WebDriver:CloseWindow")
            protocol.call("WebDriver:SwitchToWindow", {"handle": options_handle})

            def closed_snapshot():
                state = snapshot()
                rows = state.get("state", {}).get("detail", [])
                return state if state.get("live") and any(row["title"] == documents[1]["title"] and row["url"] == documents[1]["url"] for row in rows) else None

            measured = _wait_for(closed_snapshot, "Rust sees actual Firefox closed B identity/title/URL", 20)
            tab = next(row for row in measured["state"]["detail"] if row["url"] == documents[1]["url"])
            proof["closed_snapshot"] = measured
            proof["restored_session_id"] = tab["session_id"]
            command = request("/restore", {"token": link["token"], "revision": measured["revision"], "session_id": tab["session_id"]})

            def ack():
                value = request("/result", {"token": link["token"]}).get("ack")
                return value if value and value.get("request_id") == command["request_id"] else None

            proof["restore_ack"] = _wait_for(ack, "Firefox browser.sessions.restore ACK", 10)
            expected = {k: documents[1][k] for k in ("title", "url", "marker")}
            proof["original_B_handle"] = handles[1]

            def restored():
                current = protocol.call("WebDriver:GetWindowHandles")
                if isinstance(current, dict):
                    current = current["value"]
                for handle in current:
                    if handle in [*handles, options_handle]:
                        continue
                    protocol.call("WebDriver:SwitchToWindow", {"handle": handle})
                    actual = protocol.execute('return {title:document.title,url:location.href,marker:document.getElementById("proof")?.textContent};')
                    proof.setdefault("restored_observations", []).append({"handle": handle, "document": actual})
                    if actual == expected:
                        return {"handle": handle, "document": actual}
                return None

            proof["restored"] = _wait_for(restored, "Firefox restored B exact DOM without navigating B", 15)
            proof["restore_method"] = "extension browser.sessions.restore(sessionId), no post-close navigation to B"
            proof["quit_response"] = protocol.call("Marionette:Quit", {"flags": ["eAttemptQuit"]})
            protocol.close()
            protocol = None
            shutdown_limit = proof["session"]["capabilities"].get("moz:shutdownTimeout", 73000)
            if not isinstance(shutdown_limit, int) or not 10000 <= shutdown_limit <= 73000:
                raise RuntimeError("Unexpected real Firefox shutdown contract")
            proof["firefox_official_shutdown_timeout_ms"] = shutdown_limit
            shutdown_start = time.monotonic()
            if wait(browser.hProcess, shutdown_limit) == 258:
                proof["firefox_shutdown_elapsed_seconds"] = time.monotonic() - shutdown_start
                raise RuntimeError("Owned Firefox official shutdown deadline")
            proof["firefox_shutdown_elapsed_seconds"] = time.monotonic() - shutdown_start
            code = w.DWORD()
            EXIT(browser.hProcess, c.byref(code))
            proof["browser_natural_exit_code"] = code.value
            stop.write_text("stop this owned Rust service", "utf8")
            if wait(server.hProcess, 10000) == 258:
                raise RuntimeError("Owned Rust service natural exit deadline")
            EXIT(server.hProcess, c.byref(code))
            proof["service_natural_exit_code"] = code.value
            _wait_for(lambda: active(job) == 0, "Firefox/Rust Job naturally empty", 10)
            proof["job_active_before_close"] = active(job)
            proof["passed"] = proof["restore_ack"].get("ok") is True and proof["restored"]["document"] == expected and proof["browser_natural_exit_code"] == proof["service_natural_exit_code"] == 0
    except BaseException as error:
        proof["error"] = repr(error)
        try:
            proof["job_active_on_error"] = active(job)
        except OSError:
            pass
    finally:
        if protocol:
            protocol.close()
        job.close()
        new_json(out / "verified.json", proof)
    print(json.dumps({k: v for k, v in proof.items() if k in ("passed", "connected", "error", "browser_natural_exit_code", "service_natural_exit_code", "job_active_before_close")}, ensure_ascii=False), flush=True)
    return 0 if proof["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
