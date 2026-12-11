"""Verify the Dock's Edge launch arguments and Edge 158 history-page behavior.

Rust tests use a disposable ``msedge.exe`` argv recorder. A separate official
Edge WebDriver session opens only two generated local documents in a temporary
``--user-data-dir`` on an unactivated desktop, then records where
``edge://history/`` actually lands.
"""

from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import os
import socket
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile
from datetime import datetime, timezone
from pathlib import Path

from p1_window_smoke import (
    Proc,
    Startup,
    close as close_desktop,
    create as create_desktop,
    launch as create_process,
    release,
    terminate,
    wait,
)

ROOT = Path(__file__).resolve().parents[1]


def source_literal(path: Path) -> str:
    # Both Rust #[path] and a TOML basic string accept literal Unicode. JSON's
    # ASCII-mode \uXXXX escapes are NOT Rust escapes (Rust uses \u{XXXX}).
    return json.dumps(path.as_posix(), ensure_ascii=False)
SPEC_TEST_NAME = "edge::tests::history_spec_opens_selected_profile_and_preserves_bound_profile_argv"
LAUNCH_TEST_NAME = (
    "edge::tests::edge_history_smoke_launches_default_and_bound_profile_to_owned_recorder"
)
DESTINATION_TEST_NAME = (
    "tests::synthetic_recent_and_frequent_items_keep_names_targets_and_category"
)
AUMID_TEST_NAME = "tests::windows_test_aumid_read_only_probe_reports_observed_state"
PROFILE = "QA Edge Profile"
EXPECTED_DEFAULT = ["--new-window", "edge://newtab/"]
EXPECTED_BOUND = [
    f"--profile-directory={PROFILE}",
    "--new-window",
    "edge://newtab/",
]

RECORDER_SOURCE = r'''#![windows_subsystem = "windows"]
use std::{env, fs, path::PathBuf};

fn main() {
    let image = env::current_exe().expect("current_exe");
    let receipt = PathBuf::from(env::var_os("HARBOR_EDGE_HISTORY_QA_RECEIPT").expect("receipt"));
    let mut text = format!("image\t{}\n", image.display());
    for arg in env::args_os().skip(1) {
        text.push_str("argv\t");
        text.push_str(&arg.to_string_lossy());
        text.push('\n');
    }
    let temporary = receipt.with_extension("tmp");
    fs::write(&temporary, text).expect("write temporary argv receipt");
    fs::rename(&temporary, &receipt).expect("publish argv receipt");
}
'''


class _FixedFileInfo(c.Structure):
    _fields_ = [(name, c.c_uint32) for name in (
        "dwSignature", "dwStrucVersion", "dwFileVersionMS", "dwFileVersionLS",
        "dwProductVersionMS", "dwProductVersionLS", "dwFileFlagsMask",
        "dwFileFlags", "dwFileOS", "dwFileType", "dwFileSubtype",
        "dwFileDateMS", "dwFileDateLS",
    )]


def _file_version(path: Path) -> str:
    version = c.WinDLL("version", use_last_error=True)
    size_of = version.GetFileVersionInfoSizeW
    size_of.argtypes = [c.c_wchar_p, c.POINTER(c.c_uint32)]
    size_of.restype = c.c_uint32
    read_info = version.GetFileVersionInfoW
    read_info.argtypes = [c.c_wchar_p, c.c_uint32, c.c_uint32, c.c_void_p]
    read_info.restype = c.c_int
    query = version.VerQueryValueW
    query.argtypes = [c.c_void_p, c.c_wchar_p, c.POINTER(c.c_void_p), c.POINTER(c.c_uint32)]
    query.restype = c.c_int

    ignored = c.c_uint32()
    size = size_of(str(path), c.byref(ignored))
    if not size:
        raise c.WinError(c.get_last_error())
    block = c.create_string_buffer(size)
    if not read_info(str(path), 0, size, block):
        raise c.WinError(c.get_last_error())
    pointer = c.c_void_p()
    length = c.c_uint32()
    if not query(block, "\\", c.byref(pointer), c.byref(length)):
        raise c.WinError(c.get_last_error())
    info = c.cast(pointer, c.POINTER(_FixedFileInfo)).contents
    ms, ls = info.dwProductVersionMS, info.dwProductVersionLS
    return f"{ms >> 16}.{ms & 0xffff}.{ls >> 16}.{ls & 0xffff}"


def _edge_executable() -> Path:
    candidates = [
        Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"))
        / r"Microsoft\Edge\Application\msedge.exe",
        Path(os.environ.get("ProgramW6432", r"C:\Program Files"))
        / r"Microsoft\Edge\Application\msedge.exe",
        Path(os.environ.get("LOCALAPPDATA", ""))
        / r"Microsoft\Edge\Application\msedge.exe",
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError("Microsoft Edge is not installed in a standard Windows location")


def _official_driver(version: str, destination: Path) -> Path:
    archive = destination / "edgedriver.zip"
    url = f"https://msedgedriver.microsoft.com/{version}/edgedriver_win64.zip"
    request = urllib.request.Request(url, headers={"User-Agent": "HarborDock-Edge-Smoke/1"})
    with urllib.request.urlopen(request, timeout=45) as response, archive.open("wb") as output:
        if not response.geturl().startswith("https://msedgedriver.microsoft.com/"):
            raise RuntimeError("Microsoft Edge WebDriver download left its official HTTPS host")
        total = 0
        while chunk := response.read(1024 * 1024):
            total += len(chunk)
            if total > 32 * 1024 * 1024:
                raise RuntimeError("Edge WebDriver archive exceeded the 32 MiB smoke limit")
            output.write(chunk)
    with zipfile.ZipFile(archive) as bundle:
        member = next(
            (entry for entry in bundle.infolist() if Path(entry.filename).name.lower() == "msedgedriver.exe"),
            None,
        )
        if member is None:
            raise RuntimeError("official Edge WebDriver archive has no msedgedriver.exe")
        driver = destination / "msedgedriver.exe"
        with bundle.open(member) as source, driver.open("wb") as output:
            while chunk := source.read(1024 * 1024):
                output.write(chunk)
    return driver


def _matching_driver(version: str, destination: Path) -> tuple[Path | None, str | None]:
    candidates = [
        os.environ.get("HARBOR_EDGE_WEBDRIVER"),
        shutil.which("msedgedriver"),
    ]
    for candidate in candidates:
        if candidate:
            path = Path(candidate).resolve()
            if path.is_file() and _file_version(path) == version:
                return path, None
    try:
        return _official_driver(version, destination), None
    except (OSError, TimeoutError, urllib.error.URLError, zipfile.BadZipFile) as error:
        return None, f"matching official WebDriver unavailable: {type(error).__name__}"


def _webdriver_request(
    base: str, method: str, route: str, payload: dict[str, object] | None = None
) -> dict[str, object]:
    body = None if payload is None else json.dumps(payload).encode("utf-8")
    request = urllib.request.Request(
        base + route,
        data=body,
        method=method,
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=35) as response:
            decoded = json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as error:
        detail = error.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"Edge WebDriver {method} {route} returned HTTP {error.code}: {detail[:1200]}") from error
    value = decoded.get("value", {})
    if isinstance(value, dict) and value.get("error"):
        raise RuntimeError(f"Edge WebDriver {method} {route}: {value}")
    return value if isinstance(value, dict) else {"value": value}


def _safe_browser_url(value: object, fixture_dir: Path) -> str:
    url = str(value)
    if not url.startswith("file://"):
        return url
    try:
        local = Path(urllib.request.url2pathname(urllib.parse.urlsplit(url).path)).resolve()
        if local.parent == fixture_dir.resolve():
            return f"file://<temporary-fixture>/{local.name}"
    except (OSError, ValueError):
        pass
    return "file://<redacted>"


def _probe_real_edge(root: Path) -> dict[str, object]:
    """Run real Edge/WebDriver on a private desktop with a fresh profile only."""
    edge = _edge_executable()
    edge_version = _file_version(edge)
    browser_test = root / "browser-interoperability"
    browser_test.mkdir()
    driver, driver_unavailable = _matching_driver(edge_version, browser_test)
    if driver is None:
        return {
            "browser": "Microsoft Edge",
            "edge_version": edge_version,
            "status": "partial",
            "webdriver_status": driver_unavailable,
            "history_request_landed_on_newtab": None,
            "keyboard_operation_tested": False,
            "personal_browser_profile_used": False,
            "browser_history_or_cookies_read": False,
        }
    user_data = browser_test / "temporary-user-data"
    user_data.mkdir()
    isolated_local = browser_test / "localappdata"
    isolated_roaming = browser_test / "appdata"
    isolated_temp = browser_test / "temp"
    for directory in (isolated_local, isolated_roaming, isolated_temp):
        directory.mkdir()
    alpha = browser_test / "synthetic-alpha.html"
    beta = browser_test / "synthetic-beta.html"
    alpha.write_text(
        "<!doctype html><title>Harbor QA Synthetic Alpha</title><h1>Alpha</h1>",
        encoding="utf-8",
    )
    beta.write_text(
        "<!doctype html><title>Harbor QA Synthetic Beta</title><h1>Beta</h1>",
        encoding="utf-8",
    )

    desktop_name = "HarborEdgeWebDriverQA-" + uuid.uuid4().hex
    desktop = create_desktop(desktop_name, None, None, 0, 0x10000000, None)
    if not desktop:
        raise OSError("CreateDesktopW failed for the real-Edge smoke desktop")
    process = Proc()
    session_id: str | None = None
    base = ""
    try:
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        startup = Startup()
        startup.cb = c.sizeof(startup)
        startup.lpDesktop = desktop_name
        command_line = subprocess.list2cmdline([str(driver), f"--port={port}"])
        mutable_command = c.create_unicode_buffer(command_line)
        qa_environment = os.environ.copy()
        qa_environment.update(
            {
                "LOCALAPPDATA": str(isolated_local),
                "APPDATA": str(isolated_roaming),
                "TEMP": str(isolated_temp),
                "TMP": str(isolated_temp),
                "USERPROFILE": str(browser_test),
            }
        )
        environment_block = c.create_unicode_buffer(
            "\0".join(
                f"{key}={value}"
                for key, value in sorted(qa_environment.items(), key=lambda pair: pair[0].upper())
            )
            + "\0\0"
        )
        if not create_process(
            str(driver),
            mutable_command,
            None,
            None,
            False,
            subprocess.CREATE_NO_WINDOW | 0x00000400,
            c.cast(environment_block, c.c_void_p),
            str(browser_test),
            c.byref(startup),
            c.byref(process),
        ):
            raise c.WinError(c.get_last_error())

        base = f"http://127.0.0.1:{port}"
        status: dict[str, object] | None = None
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if wait(process.hProcess, 0) != 258:
                raise RuntimeError("Microsoft Edge WebDriver exited before becoming ready")
            try:
                status = _webdriver_request(base, "GET", "/status")
                if status.get("value") is not None:
                    status = status["value"]
                break
            except (OSError, RuntimeError, urllib.error.URLError):
                time.sleep(0.15)
        if not isinstance(status, dict):
            raise TimeoutError("Microsoft Edge WebDriver did not become ready on localhost")

        capabilities = {
            "capabilities": {
                "alwaysMatch": {
                    "browserName": "MicrosoftEdge",
                    "ms:edgeOptions": {
                        "binary": str(edge),
                        "args": [
                            f"--user-data-dir={user_data}",
                            f"--profile-directory={PROFILE}",
                            "--no-first-run",
                            "--no-default-browser-check",
                            "--disable-background-networking",
                            "--disable-sync",
                            "--disable-component-update",
                        ],
                    },
                }
            }
        }
        created = _webdriver_request(base, "POST", "/session", capabilities)
        session_id = str(created["sessionId"])
        session = f"/session/{session_id}"
        actual_caps = created["capabilities"]
        browser_version = str(actual_caps.get("browserVersion", ""))
        if browser_version != edge_version:
            raise AssertionError(
                f"Edge/WebDriver version mismatch: installed={edge_version}, session={browser_version}"
            )
        returned_user_data = str(
            actual_caps.get("msedge", {}).get("userDataDir", "")
            if isinstance(actual_caps.get("msedge"), dict)
            else ""
        )
        if not returned_user_data or Path(returned_user_data).resolve() != user_data.resolve():
            raise AssertionError("Edge WebDriver did not use the requested temporary --user-data-dir")

        opened_pages = []
        for page, title in ((alpha, "Harbor QA Synthetic Alpha"), (beta, "Harbor QA Synthetic Beta")):
            _webdriver_request(base, "POST", session + "/url", {"url": page.as_uri()})
            actual_title = _webdriver_request(base, "GET", session + "/title").get("value")
            if actual_title != title:
                raise AssertionError(f"synthetic local document title mismatch: {actual_title!r}")
            opened_pages.append(title)

        requested = "edge://history/"
        history_navigation_error: str | None = None
        try:
            _webdriver_request(base, "POST", session + "/url", {"url": requested})
        except (RuntimeError, OSError, urllib.error.URLError) as error:
            # Edge can abort navigation after handing an internal URL to a new tab.
            history_navigation_error = type(error).__name__
        time.sleep(1.0)
        final_url = _webdriver_request(base, "GET", session + "/url").get("value")
        final_title = _webdriver_request(base, "GET", session + "/title").get("value")
        text = f"{final_url} {final_title}".casefold()
        reached_newtab = "newtab" in text or "新建标签页" in text or "new tab" in text
        handles = _webdriver_request(base, "GET", session + "/window/handles").get("value", [])
        open_pages: list[dict[str, str]] = []
        for handle in handles if isinstance(handles, list) else []:
            try:
                _webdriver_request(base, "POST", session + "/window", {"handle": handle})
                url = _webdriver_request(base, "GET", session + "/url").get("value")
                title = _webdriver_request(base, "GET", session + "/title").get("value")
                open_pages.append(
                    {"url": _safe_browser_url(url, browser_test), "title": str(title)}
                )
            except (RuntimeError, OSError, urllib.error.URLError):
                open_pages.append({"url": "unavailable", "title": "unavailable"})
        return {
            "status": "observed",
            "browser": "Microsoft Edge",
            "edge_version": edge_version,
            "webdriver_version": str(status.get("build", {}).get("version", ""))
            if isinstance(status.get("build"), dict)
            else "",
            "webdriver_source": "official msedgedriver.microsoft.com HTTPS release matching Edge version",
            "private_unactivated_desktop": True,
            "isolated_temporary_user_data_dir": True,
            "profile_directory_argument": PROFILE,
            "synthetic_local_documents_opened": opened_pages,
            "history_request": requested,
            "history_final_url": _safe_browser_url(final_url, browser_test),
            "history_final_title": final_title,
            "open_page_summary": open_pages,
            "history_request_landed_on_newtab": reached_newtab,
            "history_navigation_error": history_navigation_error,
            "manual_ctrl_h_used": False,
            "personal_browser_profile_used": False,
            "browser_history_or_cookies_read": False,
        }
    finally:
        if session_id:
            try:
                _webdriver_request(base, "DELETE", f"/session/{session_id}")
            except (OSError, RuntimeError, urllib.error.URLError):
                pass
        if process.hProcess:
            if wait(process.hProcess, 0) == 258:
                terminate(process.hProcess, 1)
                wait(process.hProcess, 5000)
            release(process.hThread)
            release(process.hProcess)
        close_desktop(desktop)


def run(target_dir: Path, report_path: Path) -> dict[str, object]:
    if os.name != "nt":
        raise RuntimeError("Edge history smoke requires Windows")
    target_dir = target_dir.resolve()
    report_path = report_path.resolve()
    if report_path.exists():
        raise FileExistsError(f"report already exists: {report_path}")
    if not report_path.parent.is_dir():
        raise FileNotFoundError(f"report directory does not exist: {report_path.parent}")

    with tempfile.TemporaryDirectory(prefix="HarborEdgeHistory-") as temporary:
        root = Path(temporary).resolve()
        local = root / "isolated-localappdata"
        local.mkdir()
        recorder_dir = root / "recorder"
        recorder_dir.mkdir()
        recorder_source = recorder_dir / "edge_history_recorder.rs"
        recorder_exe = recorder_dir / "msedge.exe"
        recorder_source.write_text(RECORDER_SOURCE, encoding="utf-8")
        subprocess.run(
            [
                "rustc",
                "--edition=2021",
                "--crate-name=edge_history_recorder",
                str(recorder_source),
                "-o",
                str(recorder_exe),
            ],
            check=True,
            timeout=120,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )

        harness = root / "edge-history-harness"
        (harness / "src").mkdir(parents=True)
        browser_pin_manifest = ROOT / "crates" / "browser-pin" / "Cargo.toml"
        harness_manifest = f'''[package]
name = "harbor-edge-history-smoke-harness"
version = "0.1.0"
edition = "2021"

[dependencies]
harbor-browser-pin = {{ path = {source_literal(browser_pin_manifest.parent)} }}
harbor-edge-destinations = {{ path = {source_literal(ROOT / "crates" / "edge-destinations")} }}
windows-sys = {{ version = "=0.52.0", features = ["Win32_System_Registry"] }}

[workspace]
'''
        (harness / "Cargo.toml").write_text(harness_manifest, encoding="utf-8")
        module_path = source_literal(ROOT / "crates" / "dock-preview" / "src" / "edge.rs")
        harness_source = f'''#![allow(dead_code)]
mod chrome {{
    pub fn wide(text: &str) -> Vec<u16> {{
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }}
}}

#[path = {module_path}]
mod edge;
'''
        (harness / "src" / "lib.rs").write_text(harness_source, encoding="utf-8")

        desktop_name = "HarborEdgeHistoryQA-" + uuid.uuid4().hex
        desktop = create_desktop(desktop_name, None, None, 0, 0x10000000, None)
        if not desktop:
            raise OSError("CreateDesktopW failed for the private QA desktop")
        processes = []
        outputs: dict[str, str] = {}
        try:
            env = {
                **os.environ,
                "LOCALAPPDATA": str(local),
                "HARBOR_EDGE_HISTORY_QA_ROOT": str(root),
                "HARBOR_EDGE_HISTORY_QA_LOCAL": str(local),
                "HARBOR_EDGE_HISTORY_QA_EXE": str(recorder_exe),
            }
            startup = subprocess.STARTUPINFO()
            startup.lpDesktop = desktop_name
            tests = (
                (
                    "destinations",
                    ROOT / "crates" / "edge-destinations" / "Cargo.toml",
                    ROOT,
                    True,
                    DESTINATION_TEST_NAME,
                ),
                (
                    "test_aumid",
                    ROOT / "crates" / "edge-destinations" / "Cargo.toml",
                    ROOT,
                    True,
                    AUMID_TEST_NAME,
                ),
                (
                    "edge_module",
                    harness / "Cargo.toml",
                    harness,
                    False,
                    "edge::tests::",
                ),
            )
            for label, manifest, cwd, exact, test_name in tests:
                command = [
                    "cargo",
                    "test",
                    *(["--locked"] if label != "edge_module" else []),
                    "--offline",
                    "--manifest-path",
                    str(manifest),
                    "--target-dir",
                    str(target_dir),
                    "--",
                    *(["--exact"] if exact else ["--include-ignored"]),
                    test_name,
                    "--nocapture",
                    "--test-threads=1",
                ]
                process = subprocess.Popen(
                    command,
                    cwd=cwd,
                    env=env,
                    startupinfo=startup,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    creationflags=subprocess.CREATE_NO_WINDOW,
                )
                processes.append(process)
                output, _ = process.communicate(timeout=900)
                outputs[label] = output
                if process.returncode != 0:
                    raise RuntimeError(
                        f"isolated Rust Edge-history {label} test failed "
                        f"(exit {process.returncode}):\n{output[-12000:]}"
                    )

            default_receipt = root / "default.argv"
            bound_receipt = root / "bound.argv"
            default_argv, default_image = _read_receipt(default_receipt)
            bound_argv, bound_image = _read_receipt(bound_receipt)
            expected_image = str(recorder_exe.resolve())
            if default_image.casefold() != expected_image.casefold():
                raise AssertionError(f"default launch image mismatch: {default_image}")
            if bound_image.casefold() != expected_image.casefold():
                raise AssertionError(f"bound launch image mismatch: {bound_image}")
            if default_argv != EXPECTED_DEFAULT:
                raise AssertionError(f"default argv mismatch: {default_argv!r}")
            if bound_argv != EXPECTED_BOUND:
                raise AssertionError(f"bound argv mismatch: {bound_argv!r}")

            real_edge = _probe_real_edge(root)

            report: dict[str, object] = {
                "status": "passed",
                "edge_source_sha256": hashlib.sha256(
                    (ROOT / "crates/dock-preview/src/edge.rs").read_bytes()
                ).hexdigest(),
                "tests": {
                    "shell_list_separation": DESTINATION_TEST_NAME,
                    "test_aumid_read_only_probe": AUMID_TEST_NAME,
                    "edge_module_regression": (
                        "edge::tests::* including "
                        f"{SPEC_TEST_NAME} and {LAUNCH_TEST_NAME}"
                    ),
                },
                "recorder_sha256": hashlib.sha256(recorder_exe.read_bytes()).hexdigest(),
                "launches": [
                    {"profile": "default", "image": Path(default_image).name, "argv": default_argv},
                    {"profile": PROFILE, "image": Path(bound_image).name, "argv": bound_argv},
                ],
                "destination_semantics": {
                    "windows_shell_lists": ["Recent", "Frequent"],
                    "edge_closed_tabs": "not exposed by IApplicationDocumentLists",
                    "fallback": "open bound profile, then user presses Ctrl+H in that Edge window",
                },
                "real_edge_browser_probe": real_edge,
                "personal_edge_started": False,
                "browser_history_or_cookies_read": False,
                "rust_test_results": {name: "passed" for name in outputs},
            }
        finally:
            for process in processes:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=10)
            close_desktop(desktop)

    report_path.write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return report


def _read_receipt(path: Path) -> tuple[list[str], str]:
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or not lines[0].startswith("image\t"):
        raise AssertionError(f"missing recorder image in receipt: {path}")
    image = lines[0].partition("\t")[2]
    argv = []
    for line in lines[1:]:
        key, separator, value = line.partition("\t")
        if not separator or key != "argv":
            raise AssertionError(f"malformed argv receipt {path}: {line!r}")
        argv.append(value)
    return argv, image


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="new JSON evidence file")
    parser.add_argument(
        "--target-dir",
        type=Path,
        default=ROOT / "target" / "edge-history-smoke",
        help="isolated Cargo target directory",
    )
    args = parser.parse_args()
    report = args.report or (
        Path(tempfile.gettempdir())
        / (
            f"HarborEdgeHistory-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}-"
            f"{uuid.uuid4().hex[:8]}.json"
        )
    )
    result = run(report_path=report, target_dir=args.target_dir)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
