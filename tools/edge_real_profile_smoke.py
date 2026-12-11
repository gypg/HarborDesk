"""Test real Edge history and tab restoration in a disposable, private profile.

Run on Windows with rustc and a matching, Microsoft-signed EdgeDriver::

    python tools/edge_real_profile_smoke.py HarborDock.exe --driver msedgedriver.exe

Alternatively, --download-driver retrieves the matching official driver into
the temporary test directory. The requested pages are two generated file:
documents and Edge's own version/history pages. Browser-generated new tabs are
reported with their query strings removed. All GUI windows use an unactivated
private desktop. The report separates the real Dock command, standalone
real-browser experiment, and actual browser restoration. Exit codes: 0 all
three layers passed, 2 measured partial result, 1 experiment/setup error.
Standard output and --report contain only publication fields. Full internal
evidence requires --private-report inside Q, the candidate EXE's grandparent
directory, outside this source checkout.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import ctypes as c
import html
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile
from ctypes import wintypes as w
from datetime import datetime, timezone
from pathlib import Path

from edge_history_ui_smoke import (
    DockSession,
    EDGE_PROFILE,
    _activate_menu_id,
    _create_shortcut,
    _desktop_name,
    _digest,
    _drop_shortcut,
    _inspect_edge_menu,
    menu_contract,
    _process_image,
    _read_bound_config,
    _wait_for,
)
from p1_window_smoke import (
    CB, K, U, Proc, Startup, bind, enum, getclass, getpid,
    launch, release, terminate, visible, wait,
)


FORMAT = "HarborDesk.EdgeRealProfile.v1"
PUBLIC_FORMAT = "HarborDesk.EdgeRealProfile.Public.v1"
CANDIDATE_LABEL = "0.6.0-preview.22-candidate.2"
CANDIDATE_SHA256 = "c66b12baee5b9991e574b1f38c132fdfb0288104136104bdebb2b9dafd7be713"
CREATE_SUSPENDED = 0x00000004
CREATE_UNICODE_ENVIRONMENT = 0x00000400
CREATE_NO_WINDOW = 0x08000000
WAIT_TIMEOUT = 258
WM_CLOSE = 0x0010
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
STATE = c.c_ubyte * 256

POST = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
THREAD_DESKTOP = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)
SET_THREAD_DESKTOP = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
ATTACH_INPUT = bind(U, "AttachThreadInput", w.BOOL, w.DWORD, w.DWORD, w.BOOL)
GET_KEY_STATE = bind(U, "GetKeyboardState", w.BOOL, c.POINTER(c.c_ubyte))
SET_KEY_STATE = bind(U, "SetKeyboardState", w.BOOL, c.POINTER(c.c_ubyte))
CURRENT_THREAD = bind(K, "GetCurrentThreadId", w.DWORD)
RESUME_THREAD = bind(K, "ResumeThread", w.DWORD, w.HANDLE)
CREATE_JOB = bind(K, "CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR)
SET_JOB = bind(K, "SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD)
ASSIGN_JOB = bind(K, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
OPEN_INPUT_DESKTOP = bind(U, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
CLOSE_DESKTOP = bind(U, "CloseDesktop", w.BOOL, w.HANDLE)
FOREGROUND = bind(U, "GetForegroundWindow", w.HWND)


class BasicLimits(c.Structure):
    _fields_ = [
        ("process_time", c.c_int64), ("job_time", c.c_int64),
        ("flags", w.DWORD), ("min_working_set", c.c_size_t),
        ("max_working_set", c.c_size_t), ("active_processes", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class IoCounters(c.Structure):
    _fields_ = [(name, c.c_uint64) for name in (
        "reads", "writes", "other", "read_bytes", "write_bytes", "other_bytes"
    )]


class ExtendedLimits(c.Structure):
    _fields_ = [
        ("basic", BasicLimits), ("io", IoCounters),
        ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
        ("peak_process_memory", c.c_size_t), ("peak_job_memory", c.c_size_t),
    ]


class OwnedJob:
    """Kill-on-close applies only to processes started or explicitly owned here."""

    def __init__(self):
        self.handle = CREATE_JOB(None, None)
        self.processes: list[Proc] = []
        if not self.handle:
            raise c.WinError(c.get_last_error())
        limits = ExtendedLimits()
        limits.basic.flags = 0x00002000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not SET_JOB(self.handle, 9, c.byref(limits), c.sizeof(limits)):
            release(self.handle)
            raise c.WinError(c.get_last_error())

    def assign(self, process_handle: int):
        if not ASSIGN_JOB(self.handle, process_handle):
            raise c.WinError(c.get_last_error())

    def spawn(self, exe: Path, args: list[str], desktop: str, local: Path, cwd: Path) -> Proc:
        values = {key: value for key, value in os.environ.items()
                  if key.upper() != "LOCALAPPDATA"}
        values["LOCALAPPDATA"] = str(local)
        env = c.create_unicode_buffer("\0".join(
            f"{key}={value}" for key, value in
            sorted(values.items(), key=lambda pair: pair[0].upper())
        ) + "\0\0")
        start = Startup()
        start.cb = c.sizeof(start)
        start.lpDesktop = desktop
        process = Proc()
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
        if not launch(str(exe), command, None, None, False,
                      CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                      c.cast(env, c.c_void_p), str(cwd), c.byref(start), c.byref(process)):
            raise c.WinError(c.get_last_error())
        self.processes.append(process)
        try:
            self.assign(process.hProcess)
            if RESUME_THREAD(process.hThread) == 0xFFFFFFFF:
                raise c.WinError(c.get_last_error())
        except BaseException:
            terminate(process.hProcess, 1)
            wait(process.hProcess, 5_000)
            raise
        return process

    def close(self):
        if self.handle:
            release(self.handle)
            self.handle = None
        for process in self.processes:
            wait(process.hProcess, 5_000)
            release(process.hThread)
            release(process.hProcess)
        self.processes.clear()


def signed_binary(path: Path) -> dict:
    """Inspect only the explicitly selected binary, without registry lookup."""
    path = path.resolve(strict=True)
    script = r"""
$ErrorActionPreference = 'Stop'
$s = Get-AuthenticodeSignature -LiteralPath $env:HARBOR_EDGE_REAL_BINARY
$v = [Diagnostics.FileVersionInfo]::GetVersionInfo($env:HARBOR_EDGE_REAL_BINARY)
@{status=[string]$s.Status; signer=[string]$s.SignerCertificate.Subject;
  file_version=[string]$v.FileVersion} | ConvertTo-Json -Compress
"""
    completed = subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
        env={**os.environ, "HARBOR_EDGE_REAL_BINARY": str(path),
             "PSModulePath": str(Path(os.environ["SystemRoot"]) /
                                 "System32/WindowsPowerShell/v1.0/Modules")},
        capture_output=True, text=True, encoding="utf-8", errors="replace",
        timeout=30, creationflags=CREATE_NO_WINDOW,
    )
    if completed.returncode:
        raise RuntimeError(f"Microsoft signature inspection failed: {completed.stderr.strip()}")
    data = json.loads(completed.stdout.lstrip("\ufeff"))
    if data["status"] != "Valid" or not re.search(r"(?:^|,\s*)O=Microsoft Corporation(?:,|$)", data["signer"]):
        raise RuntimeError(f"selected binary lacks a valid Microsoft signature: {path}: {data}")
    data.update(path=str(path), sha256=_digest(path))
    return data


def _find_edge() -> Path:
    for folder in ("ProgramFiles(x86)", "ProgramFiles"):
        if os.environ.get(folder):
            candidate = Path(os.environ[folder]) / "Microsoft/Edge/Application/msedge.exe"
            if candidate.is_file():
                return candidate.resolve(strict=True)
    raise FileNotFoundError("Microsoft Edge not found; pass --edge with its actual local EXE")


def _driver(args, root: Path, version: str, proof: dict) -> Path:
    if args.driver:
        return args.driver.resolve(strict=True)
    if not args.download_driver:
        located = shutil.which("msedgedriver.exe")
        if located:
            return Path(located).resolve(strict=True)
        raise FileNotFoundError("matching EdgeDriver is absent; pass --driver or --download-driver")
    if not re.fullmatch(r"\d+\.\d+\.\d+\.\d+", version):
        raise RuntimeError(f"unexpected Edge version for official driver lookup: {version!r}")
    url = f"https://msedgedriver.microsoft.com/{version}/edgedriver_win64.zip"
    archive = root / "edgedriver_win64.zip"
    request = urllib.request.Request(url, headers={"User-Agent": "HarborDesk isolated QA"})
    with urllib.request.urlopen(request, timeout=30) as response:
        data = response.read(40 * 1024 * 1024 + 1)
    if len(data) > 40 * 1024 * 1024:
        raise RuntimeError("official EdgeDriver archive exceeded 40 MiB")
    archive.write_bytes(data)
    target = root / "msedgedriver.exe"
    with zipfile.ZipFile(archive) as package:
        members = [info for info in package.infolist()
                   if Path(info.filename).name.casefold() == "msedgedriver.exe"]
        if len(members) != 1 or members[0].file_size > 80 * 1024 * 1024:
            raise RuntimeError("official archive did not contain one bounded EdgeDriver EXE")
        target.write_bytes(package.read(members[0]))
    proof["driver_download"] = {"url": url, "bytes": len(data), "sha256": _digest(archive)}
    return target


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class WebDriver:
    """Small W3C client; the endpoint and browser are created by this run."""

    def __init__(self, port: int):
        self.endpoint = f"http://127.0.0.1:{port}"
        self.session = None
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(self, method: str, path: str, data=None):
        request = urllib.request.Request(
            self.endpoint + path,
            data=json.dumps(data).encode("utf-8") if data is not None else None,
            method=method, headers={"Content-Type": "application/json"},
        )
        try:
            with self.opener.open(request, timeout=35) as response:
                result = json.load(response)
        except urllib.error.HTTPError as error:
            detail = json.loads(error.read())
            value = detail.get("value", {})
            raise RuntimeError(f"WebDriver {method} {path}: {value.get('error')}: {value.get('message')}") from error
        value = result.get("value")
        if isinstance(value, dict) and value.get("error"):
            raise RuntimeError(f"WebDriver {value['error']}: {value.get('message')}")
        return value

    def attach_owned(self, debug_port: int):
        value = self.request("POST", "/session", {"capabilities": {"alwaysMatch": {
            "browserName": "MicrosoftEdge",
            "ms:edgeOptions": {"debuggerAddress": f"127.0.0.1:{debug_port}"},
        }}})
        self.session = value["sessionId"]
        self.call("POST", "/timeouts", {"implicit": 0, "pageLoad": 20_000, "script": 10_000})
        return value["capabilities"]

    def call(self, method: str, path: str, data=None):
        return self.request(method, f"/session/{self.session}{path}", data)

    def script(self, source: str, *args):
        return self.call("POST", "/execute/sync", {"script": source, "args": list(args)})

    def handles(self) -> list[str]:
        return self.call("GET", "/window/handles")

    def switch(self, handle: str):
        self.call("POST", "/window", {"handle": handle})

    def navigate(self, url: str):
        self.call("POST", "/url", {"url": url})

    def url(self) -> str:
        return self.call("GET", "/url")

    def new_tab(self) -> str:
        handle = self.call("POST", "/window/new", {"type": "tab"})["handle"]
        self.switch(handle)
        return handle

    def close(self):
        if self.session:
            try:
                self.request("DELETE", f"/session/{self.session}")
            finally:
                self.session = None


def _windows(desktop, pid: int) -> list[dict]:
    rows = []

    @CB
    def collect(hwnd, _):
        owner = w.DWORD()
        thread = getpid(hwnd, c.byref(owner))
        name = c.create_unicode_buffer(180)
        if (owner.value == pid and visible(hwnd) and getclass(hwnd, name, len(name))
                and name.value == "Chrome_WidgetWin_1"):
            rows.append({"hwnd": int(hwnd), "pid": pid, "class": name.value,
                         "desktop": _desktop_name(THREAD_DESKTOP(thread))})
        return True

    enum(desktop, collect, 0)
    return rows


def _input_desktop() -> str:
    handle = OPEN_INPUT_DESKTOP(0, False, 0x0001)
    if not handle:
        raise c.WinError(c.get_last_error())
    try:
        return _desktop_name(handle)
    finally:
        CLOSE_DESKTOP(handle)


def _retry(description: str, fn, timeout=15.0):
    latest = None

    def probe():
        nonlocal latest
        try:
            return fn()
        except (AssertionError, OSError, RuntimeError, ValueError) as error:
            latest = str(error)
            return None

    try:
        return _wait_for(probe, description, timeout)
    except RuntimeError as error:
        raise RuntimeError(f"{description}: {latest or str(error)}") from error


def _document(wd: WebDriver, item: dict) -> dict:
    result = wd.script("""
        const p = document.getElementById('proof');
        return {url: location.href, title: document.title, marker: p?.textContent || null};
    """)
    if result != {"url": item["url"], "title": item["title"], "marker": item["marker"]}:
        raise RuntimeError(f"synthetic document verification failed: {result}")
    return result


def _history(wd: WebDriver, documents: list[dict]) -> dict:
    result = wd.script("""
        const expected = arguments[0];
        const texts = [document.body?.innerText || ''];
        const roots = [document];
        while (roots.length) {
            const root = roots.pop();
            for (const el of root.querySelectorAll('*')) {
                if (el.shadowRoot) {
                    texts.push(el.shadowRoot.textContent || '');
                    roots.push(el.shadowRoot);
                }
            }
        }
        return {url: location.href, title: document.title,
            owned_entries: expected.map(x => ({title:x.title, url:x.url,
                title_seen:texts.some(t => t.includes(x.title)),
                url_seen:texts.some(t => t.includes(x.url))}))};
    """, [{"title": item["title"], "url": item["url"]} for item in documents])
    if result["url"] not in {"edge://history/", "edge://history/all", "edge://history/all/"}:
        raise RuntimeError(f"browser did not load its built-in history page: {result['url']}")
    if not all(item["title_seen"] and item["url_seen"] for item in result["owned_entries"]):
        raise RuntimeError("owned synthetic document titles/URLs are not yet visible in Edge history")
    return result


def _restore_tab(desktop, target: int, wd: WebDriver, before: list[str]) -> list[str]:
    """Ctrl+Shift+T in the private target's input queue; never SendInput."""
    def worker():
        if not SET_THREAD_DESKTOP(desktop):
            raise c.WinError(c.get_last_error())
        snapshot = STATE()
        if not GET_KEY_STATE(snapshot):
            raise c.WinError(c.get_last_error())
        own, owner = CURRENT_THREAD(), getpid(target, None)
        if not ATTACH_INPUT(own, owner, True):
            raise c.WinError(c.get_last_error())
        try:
            if not GET_KEY_STATE(snapshot):
                raise c.WinError(c.get_last_error())
            changed = STATE(*snapshot)
            changed[0x10] |= 0x80  # Shift
            changed[0x11] |= 0x80  # Ctrl
            if not SET_KEY_STATE(changed) or not POST(target, WM_KEYDOWN, ord("T"), 1):
                raise c.WinError(c.get_last_error())
            return _wait_for(
                lambda: [handle for handle in wd.handles() if handle not in before],
                "browser Ctrl+Shift+T to restore a closed tab", 10.0,
            )
        finally:
            POST(target, WM_KEYUP, ord("T"), 0xC0000001)
            SET_KEY_STATE(snapshot)
            ATTACH_INPUT(own, owner, False)

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        return pool.submit(worker).result(timeout=20)


BRIDGE_SOURCE = r'''#![windows_subsystem = "windows"]
use std::{env, fs, io::Write, path::Path, process::Command};
const EDGE: &str = __EDGE__;
const USER_DATA: &str = __USER_DATA__;
const OWN_EXE: &str = __OWN_EXE__;
const RECEIPT: &str = __RECEIPT__;
fn main() {
    let own = env::current_exe().expect("current_exe");
    assert_eq!(fs::canonicalize(own).unwrap(), fs::canonicalize(OWN_EXE).unwrap());
    assert!(Path::new(USER_DATA).is_absolute());
    assert!(Path::new(USER_DATA).parent().unwrap().file_name().unwrap()
        .to_string_lossy().starts_with("HarborEdgeHistoryUI-"));
    let received: Vec<String> = env::args().skip(1).collect();
    assert_eq!(received, ["--profile-directory=QA Edge Profile", "--new-window", "edge://history/"]);
    let mut forwarded = vec![format!("--user-data-dir={USER_DATA}"),
        "--no-first-run".into(), "--no-default-browser-check".into()];
    forwarded.extend(received.iter().cloned());
    let mut child = Command::new(EDGE).args(&forwarded).spawn().expect("real Edge spawn");
    let child_pid = child.id();
    let status = child.wait().expect("real Edge launcher exit");
    let target = Path::new(RECEIPT);
    let staged = target.with_extension("tmp");
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&staged).unwrap();
    writeln!(file, "bridge_pid\t{}\nchild_pid\t{child_pid}\nedge\t{EDGE}", std::process::id()).unwrap();
    for arg in received { writeln!(file, "received\t{arg}").unwrap(); }
    for arg in forwarded { writeln!(file, "forwarded\t{arg}").unwrap(); }
    writeln!(file, "exit\t{}\ncomplete\tyes", status.code().unwrap_or(-1)).unwrap();
    file.flush().unwrap(); file.sync_all().unwrap(); drop(file);
    fs::rename(staged, target).unwrap();
}
'''


def _bridge(root: Path, edge: Path, user_data: Path) -> tuple[Path, Path]:
    fixtures = root / "fixtures"
    fixtures.mkdir(exist_ok=True)
    source, exe = fixtures / "real_edge_bridge.rs", fixtures / "msedge.exe"
    receipt = fixtures / "bridge.tsv"
    text = BRIDGE_SOURCE
    for key, value in {"EDGE": edge, "USER_DATA": user_data,
                       "OWN_EXE": exe, "RECEIPT": receipt}.items():
        text = text.replace(f"__{key}__", json.dumps(str(value), ensure_ascii=False))
    source.write_text(text, encoding="utf-8")
    subprocess.run(["rustc", "--edition=2021", "--crate-name=real_edge_bridge",
                    str(source), "-o", str(exe)], check=True, capture_output=True,
                   timeout=120, creationflags=CREATE_NO_WINDOW)
    return exe, receipt


def _bridge_receipt(path: Path, edge: Path, user_data: Path) -> dict:
    fields, received, forwarded = {}, [], []
    for line in path.read_text(encoding="utf-8").splitlines():
        key, sep, value = line.partition("\t")
        if not sep:
            raise RuntimeError("malformed test bridge receipt")
        if key == "received":
            received.append(value)
        elif key == "forwarded":
            forwarded.append(value)
        elif key in fields:
            raise RuntimeError(f"duplicate test bridge field: {key}")
        else:
            fields[key] = value
    expected = [f"--profile-directory={EDGE_PROFILE}", "--new-window", "edge://history/"]
    if (fields.get("complete") != "yes" or fields.get("exit") != "0"
            or fields.get("edge") != str(edge) or received != expected
            or forwarded != [f"--user-data-dir={user_data}", "--no-first-run",
                             "--no-default-browser-check", *expected]):
        raise RuntimeError(f"test bridge did not forward the verified request: {fields}")
    return {"bridge_pid": int(fields["bridge_pid"]), "edge_launcher_pid": int(fields["child_pid"]),
            "edge_image": fields["edge"], "received_argv": received,
            "forwarded_argv": forwarded, "launcher_exit": 0, "complete": True}


def _new_history(wd: WebDriver, old: list[str], docs: list[dict]) -> dict | None:
    for handle in wd.handles():
        if handle not in old:
            wd.switch(handle)
            if wd.url().startswith("edge://history/"):
                return {"handle": handle, **_history(wd, docs)}
    return None


def _new_pages(wd: WebDriver, old: list[str], docs: list[dict]) -> list[dict]:
    """Read current QA tabs; never dump arbitrary history records or URL queries."""
    rows = []
    for handle in wd.handles():
        if handle in old:
            continue
        wd.switch(handle)
        raw = wd.url()
        parts = urllib.parse.urlsplit(raw)
        clean = urllib.parse.urlunsplit((parts.scheme, parts.netloc, parts.path, "", ""))
        row = {"handle": handle, "url_without_query_or_fragment": clean,
               "query_or_fragment_removed": bool(parts.query or parts.fragment),
               "title": wd.call("GET", "/title")}
        for item in docs:
            if raw == item["url"]:
                row["owned_document"] = _document(wd, item)
        rows.append(row)
    return rows


def _observe_history(wd: WebDriver, previous: list[str], docs: list[dict],
                     timeout: float = 12.0) -> dict:
    """A timeout is a measured browser outcome, not success inferred from argv."""
    try:
        history = _retry("new browser tab displays the requested owned-profile history",
                         lambda: _new_history(wd, previous, docs), timeout)
        return {"history_observed": True, "browser_history": history,
                "new_pages": _new_pages(wd, previous, docs)}
    except RuntimeError as error:
        return {"history_observed": False, "observation_error": str(error),
                "new_pages": _new_pages(wd, previous, docs)}


def _cli_control(job: OwnedJob, edge: Path, user_data: Path, desktop: str,
                 local: Path, root: Path, wd: WebDriver, docs: list[dict],
                 url: str) -> dict:
    """Independent real Edge CLI comparison, executed after the Dock observation."""
    previous = wd.handles()
    argv = [f"--user-data-dir={user_data}", "--no-first-run",
            "--no-default-browser-check", f"--profile-directory={EDGE_PROFILE}",
            "--new-window", url]
    process = job.spawn(edge, argv, desktop, local, root)
    if wait(process.hProcess, 10_000) == WAIT_TIMEOUT:
        raise RuntimeError("owned Edge CLI control launcher did not exit within 10 seconds")
    exit_code = w.DWORD()
    get_exit = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
    if not get_exit(process.hProcess, c.byref(exit_code)):
        raise c.WinError(c.get_last_error())
    result = {"requested_url": url, "argv": argv, "pid": process.pid,
              "launcher_exit": exit_code.value,
              "entry_method": "direct CreateProcessW of the real Edge; separate from Dock"}
    if exit_code.value:
        raise RuntimeError(f"owned Edge CLI control exited with {exit_code.value}")
    if url == "edge://history/":
        result.update(_observe_history(wd, previous, docs))
    else:
        def loaded_document():
            pages = _new_pages(wd, previous, docs)
            return pages if any(row.get("owned_document", {}).get("url") == url
                                for row in pages) else None
        try:
            pages = _retry("real Edge CLI opens the owned local document", loaded_document)
            result.update(owned_document_observed=True, new_pages=pages)
        except RuntimeError as error:
            result.update(owned_document_observed=False, observation_error=str(error),
                          new_pages=_new_pages(wd, previous, docs))
    return result


def experiment(args, proof: dict):
    exe = args.exe.resolve(strict=True)
    edge = (args.edge or _find_edge()).resolve(strict=True)
    if not exe.is_file() or not edge.is_file():
        raise FileNotFoundError("selected Dock/Edge binary is not a local file")
    proof["candidate"] = {"label": CANDIDATE_LABEL, "path": str(exe), "sha256": _digest(exe)}
    if proof["candidate"]["sha256"] != CANDIDATE_SHA256:
        raise RuntimeError("the selected EXE does not match the supplied .22-candidate.2 SHA256")
    version = subprocess.run([str(exe), "--version"], capture_output=True, text=True,
                             check=True, timeout=15, creationflags=CREATE_NO_WINDOW).stdout.strip()
    proof["candidate"]["reported_version"] = version
    if version != "HarborDesk Dock 0.6.0-preview.22":
        raise RuntimeError(f"expected the supplied .22 candidate, got {version!r}")
    proof["edge"] = signed_binary(edge)
    root = Path(tempfile.mkdtemp(prefix="HarborEdgeHistoryUI-")).resolve()
    proof["temporary_root"] = str(root)
    proof["workdir_retained"] = args.keep_workdir
    job, wd = None, None
    input_before, foreground_before = _input_desktop(), int(FOREGROUND() or 0)
    try:
        driver = _driver(args, root, proof["edge"]["file_version"], proof)
        proof["driver"] = signed_binary(driver)
        driver_version = subprocess.run([str(driver), "--version"], check=True,
                                        capture_output=True, text=True, timeout=15,
                                        creationflags=CREATE_NO_WINDOW).stdout.strip()
        proof["driver"]["reported_version"] = driver_version
        if proof["edge"]["file_version"] not in driver_version:
            raise RuntimeError(f"EdgeDriver must match the installed Edge: {driver_version}")
        user_data, local = root / "edge-user-data", root / "dock-localappdata"
        user_data.mkdir()
        local.mkdir()
        proof["isolation"] = {"localappdata": str(local), "user_data_dir": str(user_data),
                              "profile_directory": EDGE_PROFILE,
                              "personal_profile_copied": False, "registry_modified": False,
                              "desktop_switched": False, "global_input_used": False}
        docs = []
        stamp = uuid.uuid4().hex[:12]
        for name in ("A", "B"):
            path = root / f"owned-{name}.html"
            title, marker = f"Harbor Edge QA {name} {stamp}", f"owned-document-{name}-{stamp}"
            path.write_text(f'<!doctype html><meta charset="utf-8"><title>{html.escape(title)}</title>'
                            f'<h1>{html.escape(title)}</h1><p id="proof">{marker}</p>', encoding="utf-8")
            docs.append({"path": str(path), "url": path.as_uri(), "title": title,
                         "marker": marker, "sha256": _digest(path)})
        proof["documents"] = docs
        bridge, receipt = _bridge(root, edge, user_data)
        proof["test_bridge"] = {
            "path": str(bridge), "sha256": _digest(bridge),
            "source_sha256": _digest(bridge.with_name("real_edge_bridge.rs")),
            "purpose": "forward only the exact 214 request into this run's fixed Edge user-data-dir",
            "product_argument_whitelist_changed": False,
        }
        link = root / "fixtures" / "QA real Edge profile.lnk"
        _create_shortcut(link, bridge, link.parent)
        job = OwnedJob()
        with DockSession(exe, local, root) as dock:
            job.assign(dock.process.hProcess)  # bridge children belong to this run's job
            proof["isolation"]["desktop"] = dock.name
            proof["dock_process"] = {"pid": dock.process.pid, "hwnd": int(dock.hwnd),
                                     "image": str(_process_image(dock.process.hProcess)),
                                     "desktop": dock.name}
            edge_args = [f"--user-data-dir={user_data}", f"--profile-directory={EDGE_PROFILE}",
                         "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check",
                         "--disable-sync", "--disable-extensions", "--disable-background-networking",
                         "--disable-background-mode", "about:blank"]
            browser = job.spawn(edge, edge_args, dock.name, local, root)
            native = _wait_for(lambda: _windows(dock.desktop, browser.pid),
                               "real Edge window on the private desktop", 25.0)
            if any(row["desktop"] != dock.name for row in native):
                raise RuntimeError("owned Edge window is on the wrong desktop")
            if _process_image(browser.hProcess) != edge:
                raise RuntimeError("browser process image is not the selected Microsoft Edge")
            proof["browser_process"] = {"pid": browser.pid, "image": str(edge),
                                        "argv": edge_args, "native_windows": native,
                                        "visible_on_private_desktop": True}
            port_path = user_data / "DevToolsActivePort"
            _wait_for(port_path.is_file, "owned Edge's fresh automation endpoint", 15.0)
            debug_port = int(port_path.read_text(encoding="utf-8").splitlines()[0])
            port = _free_port()
            driver_process = job.spawn(driver, [f"--port={port}", "--host=127.0.0.1",
                                                 f"--log-path={root / 'webdriver.log'}"],
                                       dock.name, local, root)
            wd = WebDriver(port)
            _retry("official EdgeDriver ready", lambda: wd.request("GET", "/status"))
            caps = wd.attach_owned(debug_port)
            proof["webdriver"] = {
                "pid": driver_process.pid, "browser_version": caps.get("browserVersion"),
                "driver_version": caps.get("msedge", {}).get("msedgedriverVersion"),
                "connection": "official EdgeDriver attached only to the fresh endpoint of this owned process",
                "other_process_debugging": False,
            }
            wd.navigate("edge://version/")
            identity = wd.script("""
                return {profile_path:document.getElementById('profile_path')?.textContent,
                        command_line:document.getElementById('command_line')?.textContent};
            """)
            expected_profile = user_data / EDGE_PROFILE
            if Path(identity["profile_path"]).resolve(strict=True) != expected_profile.resolve(strict=True):
                raise RuntimeError("real Edge reports a profile path outside the owned temporary profile")
            if f'--user-data-dir="{user_data}"' not in identity["command_line"] and f"--user-data-dir={user_data}" not in identity["command_line"]:
                raise RuntimeError("real Edge command line did not retain the fixed temporary user-data-dir")
            proof["isolation"]["browser_reported_profile_path"] = identity["profile_path"]

            standalone = proof["layers"]["browser_standalone"]
            wd.navigate(docs[0]["url"])
            tab_a = wd.call("GET", "/window")
            doc_a = _document(wd, docs[0])
            tab_b = wd.new_tab()
            wd.navigate(docs[1]["url"])
            doc_b = _document(wd, docs[1])
            standalone.update(status="documents_loaded", document_a=doc_a, document_b=doc_b)
            restore = proof["layers"]["browser_restore"]
            wd.call("DELETE", "/window")
            wd.switch(tab_a)
            remaining = wd.handles()
            if tab_b in remaining or len(remaining) != 1:
                raise RuntimeError("browser did not actually close synthetic document B")
            restore.update(status="closed", original_handle=tab_b,
                           close_method="W3C WebDriver close-window on B's actual tab",
                           handles_after_close=remaining)
            try:
                targets = _windows(dock.desktop, browser.pid)
                if len(targets) != 1:
                    raise RuntimeError(f"expected one owned browser window for Ctrl+Shift+T, got {targets}")
                added = _restore_tab(dock.desktop, targets[0]["hwnd"], wd, remaining)
                if len(added) != 1:
                    raise RuntimeError("browser restore did not create exactly one new tab")
                wd.switch(added[0])
                restored = _retry("restored original B page", lambda: _document(wd, docs[1]))
                restore.update(status="passed", method="native browser Ctrl+Shift+T in private input queue",
                               restored_handle=added[0], restored_document=restored,
                               navigated_to_b_after_close=False)
            except (OSError, RuntimeError) as error:
                restore.update(status="not_observed", error=str(error))
            wd.new_tab()
            wd.navigate("edge://history/")
            standalone.update(status="passed", requested_history_url="edge://history/",
                              entry_method="official W3C WebDriver navigation in the owned real browser",
                              history=_retry("standalone Edge history lists both owned documents",
                                             lambda: _history(wd, docs)))
            # Close the independent experiment's history tab. A pre-existing
            # history page must never count as the result of Dock command 214.
            standalone["closed_before_dock_command"] = True
            wd.call("DELETE", "/window")
            wd.switch(tab_a)

            dock_layer = proof["layers"]["dock_actual_command"]
            _drop_shortcut(dock.hwnd, dock.desktop, exe, link, local)
            binding = _retry("Dock binds the explicit temporary test shortcut",
                             lambda: _read_bound_config(local, bridge))
            config = local / "HarborDesk/InteractiveDock/dock-layout-v2.json"
            original = (config.read_bytes(), config.stat().st_mtime_ns)
            dock_layer.update(status="bound", binding=binding, shortcut=str(link))
            rows, (_, menu) = _inspect_edge_menu(dock.hwnd, dock.desktop, local,
                                               expected_title=EDGE_PROFILE, **menu_contract('.22'))
            dock_layer["menu"] = rows
            previous = wd.handles()
            _activate_menu_id(dock.hwnd, dock.desktop, menu, rows, 214)
            dock_layer.update(status="command_selected", command_id=214,
                              method="native Dock right-click menu, keyboard select and Enter")
            _wait_for(receipt.is_file, "real Edge bridge completion", 15.0)
            dock_layer["bridge"] = _bridge_receipt(receipt, edge, user_data)
            observation = _observe_history(wd, previous, docs, 20.0)
            dock_layer.update(status="passed" if observation["history_observed"]
                              else "history_not_observed", command_dispatch="passed",
                              real_edge_launcher="passed", **observation,
                              new_browser_windows=_windows(dock.desktop, browser.pid))
            if (config.read_bytes(), config.stat().st_mtime_ns) != original:
                raise RuntimeError("opening history rewrote the bound Dock profile")
            dock_layer["binding_unchanged_after_command"] = True

            # These controls cannot contribute to Dock success: its result has
            # already been captured, and the independent history tab was closed.
            controls = standalone["external_cli_controls"] = []
            controls.append(_cli_control(job, edge, user_data, dock.name, local,
                                         root, wd, docs, "edge://history/"))
            controls.append(_cli_control(job, edge, user_data, dock.name, local,
                                         root, wd, docs, docs[0]["url"]))
            proof["assessment"] = {
                "dock_history_observed": observation["history_observed"],
                "same_history_request_observed_outside_dock": controls[0]["history_observed"],
                "same_history_failure_reproduced_outside_dock":
                    not observation["history_observed"] and not controls[0]["history_observed"],
                "local_document_cli_control_passed": controls[1]["owned_document_observed"],
                "independent_cli_control_counted_as_dock_success": False,
                "root_cause": "not attributed; record the current Edge version's observed behavior",
                "summary_zh": (
                    "Dock 214 已经通过临时测试绑定启动真实 Edge；历史页已出现。"
                    if observation["history_observed"] else
                    "Dock 214 已经通过临时测试绑定启动真实 Edge；未观察到所请求的历史页，"
                    "实际新页面见 new_pages。独立浏览器历史页和关闭后恢复按各层实际结果计入。"
                ),
            }
            wd.close()
            wd = None
            for row in _windows(dock.desktop, browser.pid):
                POST(row["hwnd"], WM_CLOSE, 0, 0)
            proof["cleanup"] = {"browser_main_exited_normally": wait(browser.hProcess, 10_000) == 0,
                                "owned_process_tree_cleanup": "kill-on-close job; only this test's processes"}
        proof["status"] = "passed" if all(layer["status"] == "passed"
                                           for layer in proof["layers"].values()) else "partial"
    finally:
        if wd:
            try:
                wd.close()
            except (OSError, RuntimeError) as error:
                proof.setdefault("cleanup", {})["webdriver_error"] = str(error)
        if job:
            job.close()
            proof.setdefault("cleanup", {})["owned_job_closed"] = True
        proof.setdefault("isolation", {}).update(
            input_desktop_unchanged=_input_desktop() == input_before,
            foreground_window_unchanged=int(FOREGROUND() or 0) == foreground_before,
        )
        if not args.keep_workdir:
            # Check the resolved directory before recursive removal. It was
            # created by this invocation, and contains only its owned fixtures.
            if root.parent != Path(tempfile.gettempdir()).resolve() or not root.name.startswith("HarborEdgeHistoryUI-"):
                raise RuntimeError(f"unexpected temporary cleanup target: {root}")
            try:
                shutil.rmtree(root)
                proof.setdefault("cleanup", {})["temporary_directory_removed"] = True
            except OSError as error:
                proof.setdefault("cleanup", {})["temporary_directory_removed"] = False
                proof["cleanup"]["temporary_directory_error"] = str(error)


def publication_report(proof: dict) -> dict:
    """Project measured results through an allowlist; never copy raw subtrees."""
    def version(value, prefix=""):
        if not isinstance(value, str) or not value.startswith(prefix):
            return None
        value = value[len(prefix):]
        return value if re.fullmatch(r"\d+(?:\.\d+){2,3}(?:-[A-Za-z0-9.-]+)?", value) else None

    def digest(value):
        return value if isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) else None

    def matches(actual, expected, keys):
        return bool(expected) and all(key in actual and key in expected
                                      and actual[key] == expected[key] for key in keys)

    candidate, edge, driver = (proof.get(key, {}) for key in ("candidate", "edge", "driver"))
    layers = proof.get("layers", {})
    dock, standalone, restore = (layers.get(key, {}) for key in
                                ("dock_actual_command", "browser_standalone", "browser_restore"))
    docs = proof.get("documents", [])
    history_entries = standalone.get("history", {}).get("owned_entries", [])

    def synthetic_case(index, key):
        expected = docs[index] if index < len(docs) else {}
        entry = next((item for item in history_entries
                      if matches(item, expected, ("title", "url"))), {})
        return {
            "loaded": matches(standalone.get(key, {}), expected, ("url", "title", "marker")),
            "history_title_matched": entry.get("title_seen") is True,
            "history_url_matched": entry.get("url_seen") is True,
        }

    bridge = dock.get("bridge", {})
    expected_received = [f"--profile-directory={EDGE_PROFILE}", "--new-window", "edge://history/"]
    user_data = proof.get("isolation", {}).get("user_data_dir")
    expected_forwarded = [f"--user-data-dir={user_data}", "--no-first-run",
                          "--no-default-browser-check", *expected_received]
    controls = standalone.get("external_cli_controls", [])
    history_control = next((item for item in controls
                            if item.get("requested_url") == "edge://history/"), {})
    pages = dock.get("new_pages", [])
    control_pages = history_control.get("new_pages", [])
    page_results = {item.get("url_without_query_or_fragment") for item in pages}
    control_results = {item.get("url_without_query_or_fragment") for item in control_pages}
    document_b = docs[1] if len(docs) > 1 else {}
    restored = restore.get("restored_document", {})
    closed_handle = restore.get("original_handle")
    remaining = restore.get("handles_after_close", [])
    restored_handle = restore.get("restored_handle")
    edge_version = version(edge.get("file_version"))
    driver_version = version(driver.get("file_version"))
    status = proof.get("status")
    return {
        "format": PUBLIC_FORMAT,
        "status": status if status in {"passed", "partial", "failed"} else "failed",
        "versions": {
            "candidate": version(candidate.get("label")),
            "dock": version(candidate.get("reported_version"), "HarborDesk Dock "),
            "edge": edge_version,
            "webdriver": driver_version,
        },
        "sha256": {
            "candidate": digest(candidate.get("sha256")),
            "edge": digest(edge.get("sha256")),
            "webdriver": digest(driver.get("sha256")),
            "tested_script": digest(proof.get("script_sha256")),
        },
        "synthetic_cases": {
            "document_a": synthetic_case(0, "document_a"),
            "document_b": synthetic_case(1, "document_b"),
            "standalone_history_passed": standalone.get("status") == "passed",
        },
        "dock_actual_command": {
            "command_dispatched": dock.get("command_dispatch") == "passed",
            "real_browser_launched": dock.get("real_edge_launcher") == "passed",
            "requested_history_observed": dock.get("history_observed") is True,
            "new_tab_observed": "https://ntp.msn.cn/edge/ntp" in page_results,
            "binding_unchanged": dock.get("binding_unchanged_after_command") is True,
        },
        "matching": {
            "candidate_hash_matches": candidate.get("sha256") == CANDIDATE_SHA256,
            "driver_browser_versions_match": bool(edge_version) and edge_version == driver_version,
            "bound_profile_arguments_match": bridge.get("received_argv") == expected_received,
            "isolated_forwarding_arguments_match": bool(user_data)
                and bridge.get("forwarded_argv") == expected_forwarded,
            "standalone_history_closed_before_dock":
                standalone.get("closed_before_dock_command") is True,
        },
        "independent_reproduction": {
            "history_request_failure_reproduced":
                proof.get("assessment", {}).get("same_history_failure_reproduced_outside_dock") is True,
            "same_browser_page_result": bool(page_results) and page_results == control_results,
            "history_observed": history_control.get("history_observed") is True,
            "local_document_cli_passed":
                proof.get("assessment", {}).get("local_document_cli_control_passed") is True,
        },
        "browser_restore": {
            "passed": restore.get("status") == "passed",
            "original_tab_closed": bool(closed_handle) and bool(remaining) and closed_handle not in remaining,
            "new_tab_handle_observed": bool(restored_handle) and restored_handle != closed_handle
                and restored_handle not in remaining,
            "original_url_matched": matches(restored, document_b, ("url",)),
            "original_title_matched": matches(restored, document_b, ("title",)),
            "original_content_matched": matches(restored, document_b, ("marker",)),
            "restored_without_navigation": restore.get("status") == "passed"
                and restore.get("navigated_to_b_after_close") is False,
        },
    }


def _private_report_path(exe: Path, destination: Path) -> Path:
    """Full diagnostics stay in Q, outside the publication source checkout."""
    qa_root = exe.resolve(strict=True).parent.parent
    checkout = Path(__file__).resolve().parent.parent
    target = destination.resolve()
    if (not target.is_relative_to(qa_root) or target.is_relative_to(checkout)
            or not target.parent.is_dir() or target.exists()):
        raise ValueError("--private-report must name a new file inside Q, outside the source checkout")
    return target


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="actual .22-candidate.2 HarborDock.exe")
    parser.add_argument("--edge", type=Path, help="installed Microsoft-signed msedge.exe")
    driver = parser.add_mutually_exclusive_group()
    driver.add_argument("--driver", type=Path, help="matching Microsoft-signed msedgedriver.exe")
    driver.add_argument("--download-driver", action="store_true", help="download matching official EdgeDriver to the test's temporary directory")
    parser.add_argument("--report", type=Path, help="write a new allowlisted publication JSON file")
    parser.add_argument("--private-report", type=Path,
                        help="write full evidence only inside Q, the candidate EXE's grandparent directory")
    parser.add_argument("--keep-workdir", action="store_true", help="retain only this test's temporary profile, bridge and synthetic documents")
    args = parser.parse_args()
    if os.name != "nt" or not __debug__:
        parser.error("run on Windows without Python -O")
    if args.report and (args.report.exists() or not args.report.resolve().parent.is_dir()):
        parser.error("--report must name a new file in an existing directory")
    if args.private_report:
        try:
            args.private_report = _private_report_path(args.exe, args.private_report)
        except (OSError, ValueError) as error:
            parser.error(str(error))
    proof = {"format": FORMAT, "status": "running",
             "observed_at": datetime.now(timezone.utc).isoformat(),
             "windows_build": sys.getwindowsversion().build,
             "script_sha256": _digest(Path(__file__).resolve()),
             "layers": {name: {"status": "not_run"} for name in
                        ("dock_actual_command", "browser_standalone", "browser_restore")},
             "scope": {"browser": "real installed Microsoft Edge",
                       "browsing_data": "fresh temporary user-data-dir; two generated local documents",
                       "browser_generated_pages": "reported separately; query strings omitted",
                       "system_recent_frequent": "not a source of Edge closed tabs",
                       "restoration": "browser's own Ctrl+Shift+T, independently observed",
                       "dock_isolation": "explicit test .lnk to a dedicated fixed-profile bridge",
                       "argv_recorder_used_as_browser_evidence": False}}
    try:
        experiment(args, proof)
    except Exception as error:
        proof.update(status="failed", error=f"{type(error).__name__}: {error}")
    proof["finished_at"] = datetime.now(timezone.utc).isoformat()
    proof["exit_code"] = {"passed": 0, "partial": 2, "failed": 1}[proof["status"]]
    proof["reproduction_argv"] = [sys.executable, "-B", str(Path(__file__).resolve()),
                                *sys.argv[1:]]
    if args.report:
        proof["report_file"] = str(args.report.resolve())
    if args.private_report:
        with args.private_report.open("x", encoding="utf-8") as stream:
            json.dump(proof, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
    public = publication_report(proof)
    if args.report:
        with args.report.open("x", encoding="utf-8") as stream:
            json.dump(public, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
    print(json.dumps(public, ensure_ascii=True, indent=2))
    return proof["exit_code"]


if __name__ == "__main__":
    raise SystemExit(main())
