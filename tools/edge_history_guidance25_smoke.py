"""Frozen .25 real-Edge Ctrl+H and Ctrl+Shift+T acceptance on a private desktop.

python -B -X utf8 tools/edge_history_guidance25_smoke.py Q/frozen-33d0c693/HarborDock.exe \
    --driver PATH/msedgedriver.exe --output Q/edge25-guidance-NEW

Only the two generated local documents are used. Dock 214 launches a fixed-profile
test bridge to real, Microsoft-signed Edge. Native shortcuts go to this run's
owned window/input queue. A history flyout is inspected through UI Automation;
WebDriver navigation is never a history-success criterion. Stdout/public.json
contain allowlisted fields; private.json, UI trees and temporary profile stay in Q.
Exit 0: all measured layers passed; 2: measured partial; 1: setup/experiment error.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import ctypes as c
import html
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from datetime import datetime, timezone
from pathlib import Path

import edge_real_profile_smoke as original
from edge_history_ui_smoke import (
    DockSession, EDGE_PROFILE, _activate_menu_id, _create_shortcut, _digest,
    _drop_shortcut, _inspect_edge_menu, _process_image, _read_bound_config, _wait_for,
)
from p1_window_smoke import K, U, bind, getpid, release, wait


CANDIDATE_HASH = "f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773"
CANDIDATE_VERSION = "HarborDesk Dock 0.6.0-preview.25"
OPEN_PROCESS = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
SET_ACTIVE = bind(U, "SetActiveWindow", w.HWND, w.HWND)
SET_FOCUS = bind(U, "SetFocus", w.HWND, w.HWND)


BRIDGE = r'''#![windows_subsystem = "windows"]
use std::{env,fs,io::Write,path::Path,process::Command};
const EDGE: &str = __EDGE__;
const USER_DATA: &str = __USER_DATA__;
const RECEIPT: &str = __RECEIPT__;
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    assert_eq!(args,["--profile-directory=QA Edge Profile","--new-window","about:blank"]);
    let mut forwarded=vec![format!("--user-data-dir={USER_DATA}"),"--no-first-run".into(),
        "--no-default-browser-check".into(),"--disable-background-networking".into(),
        "--disable-sync".into()];
    forwarded.extend(args.iter().cloned());
    let mut child=Command::new(EDGE).args(&forwarded).spawn().expect("owned Edge launch");
    let child_pid=child.id();
    let exit=child.wait().expect("owned Edge launcher exit");
    let target=Path::new(RECEIPT); let staged=target.with_extension("tmp");
    let mut file=fs::OpenOptions::new().write(true).create_new(true).open(&staged).unwrap();
    writeln!(file,"bridge_pid\t{}\nchild_pid\t{child_pid}\nedge\t{EDGE}",std::process::id()).unwrap();
    for arg in args { writeln!(file,"received\t{arg}").unwrap(); }
    for arg in forwarded { writeln!(file,"forwarded\t{arg}").unwrap(); }
    writeln!(file,"exit\t{}\ncomplete\tyes",exit.code().unwrap_or(-1)).unwrap();
    file.flush().unwrap(); file.sync_all().unwrap(); drop(file); fs::rename(staged,target).unwrap();
}
'''


UIA_SCRIPT = r'''
param([long]$Target,[int]$OwnerPid,[string]$Destination)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$Target)
if($null -eq $root -or $root.Current.ProcessId -ne $OwnerPid){throw 'UIA root owner mismatch'}
$rows=[Collections.Generic.List[object]]::new()
$walker=[System.Windows.Automation.TreeWalker]::RawViewWalker
$deadline=[DateTime]::UtcNow.AddSeconds(12)
$stack=[Collections.Generic.Stack[object]]::new()
$stack.Push(@{element=$root;parent=-1;depth=0})
$truncated=$false
while($stack.Count -gt 0){
  if($rows.Count -ge 3500 -or [DateTime]::UtcNow -gt $deadline){$truncated=$true;break}
  $item=$stack.Pop(); $element=$item.element
  try {
    $p=$element.Current
    $index=$rows.Count
    $rows.Add(@{index=$index;parent=$item.parent;depth=$item.depth;name=$p.Name;
      type=$p.ControlType.Id;automation_id=$p.AutomationId;class=$p.ClassName;
      process_id=$p.ProcessId;offscreen=$p.IsOffscreen;enabled=$p.IsEnabled;
      bounds=@($p.BoundingRectangle.X,$p.BoundingRectangle.Y,$p.BoundingRectangle.Width,$p.BoundingRectangle.Height)})
    if($item.depth -ge 45){$truncated=$true;continue}
    $children=[Collections.Generic.List[object]]::new()
    $child=$walker.GetFirstChild($element)
    while($null -ne $child -and $children.Count -lt 600){
      $children.Add($child);$child=$walker.GetNextSibling($child)
    }
    for($i=$children.Count-1;$i -ge 0;$i--){
      $stack.Push(@{element=$children[$i];parent=$index;depth=$item.depth+1})
    }
  } catch { $rows.Add(@{index=$rows.Count;parent=$item.parent;depth=$item.depth;error=$_.Exception.GetType().Name}) }
}
@{rows=@($rows.ToArray());truncated=$truncated;root_hwnd=$Target;owner_pid=$OwnerPid} |
  ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Destination -Encoding UTF8
'''


def _require(condition: bool, detail: str):
    if not condition:
        raise RuntimeError(detail)


def _version(exe: Path) -> str:
    return subprocess.run([str(exe), "--version"], check=True, capture_output=True,
                          text=True, encoding="utf-8", timeout=15,
                          creationflags=original.CREATE_NO_WINDOW).stdout.strip()


def _bridge(root: Path, edge: Path, user_data: Path) -> tuple[Path, Path]:
    fixtures = root / "fixtures"
    fixtures.mkdir()
    source, exe, receipt = fixtures / "edge25_bridge.rs", fixtures / "msedge.exe", fixtures / "bridge.tsv"
    text = BRIDGE
    for key, value in {"EDGE": edge, "USER_DATA": user_data, "RECEIPT": receipt}.items():
        text = text.replace(f"__{key}__", json.dumps(str(value), ensure_ascii=False))
    source.write_text(text, encoding="utf-8")
    subprocess.run(["rustc", "--edition=2021", "--crate-name=edge25_bridge", str(source), "-o", str(exe)],
                   capture_output=True, check=True, timeout=60, creationflags=original.CREATE_NO_WINDOW)
    return exe, receipt


def _receipt(path: Path, edge: Path, user_data: Path) -> dict:
    fields, received, forwarded = {}, [], []
    for line in path.read_text(encoding="utf-8").splitlines():
        key, sep, value = line.partition("\t")
        _require(bool(sep), "malformed bridge receipt")
        if key == "received":
            received.append(value)
        elif key == "forwarded":
            forwarded.append(value)
        else:
            _require(key not in fields, "duplicate bridge field")
            fields[key] = value
    expected = [f"--profile-directory={EDGE_PROFILE}", "--new-window", "about:blank"]
    prefix = [f"--user-data-dir={user_data}", "--no-first-run", "--no-default-browser-check",
              "--disable-background-networking", "--disable-sync"]
    _require(fields.get("complete") == "yes" and fields.get("exit") == "0"
             and fields.get("edge") == str(edge) and received == expected and forwarded == prefix + expected,
             "Dock bridge arguments/real launcher result differ from the fixed profile contract")
    return {**fields, "received_argv": received, "forwarded_argv": forwarded}


def _verify_target(desktop, hwnd: int, pid: int, edge: Path):
    owner = w.DWORD()
    thread = getpid(hwnd, c.byref(owner))
    _require(bool(thread) and owner.value == pid, "shortcut target is not the owned browser PID")
    _require(original._desktop_name(original.THREAD_DESKTOP(thread)) == original._desktop_name(desktop),
             "shortcut target is outside the private desktop")
    _require(original._desktop_name(desktop) != original._input_desktop(), "refusing an input-desktop shortcut")
    process = OPEN_PROCESS(0x1000, False, pid)
    _require(bool(process), "cannot inspect owned browser image")
    try:
        _require(_process_image(process) == edge, "shortcut target image differs from the verified Microsoft Edge")
    finally:
        release(process)


def _shortcut(desktop, hwnd: int, pid: int, edge: Path, key: int, *, shift=False, observe):
    """Set modifiers on this owned private input queue, post one key, then restore."""
    _verify_target(desktop, hwnd, pid, edge)

    def worker():
        _require(bool(original.SET_THREAD_DESKTOP(desktop)), "cannot join the private desktop")
        current, target = original.CURRENT_THREAD(), getpid(hwnd, None)
        _require(bool(original.ATTACH_INPUT(current, target, True)), "cannot attach the owned private input queue")
        snapshot = original.STATE()
        saved = False
        try:
            _require(bool(original.GET_KEY_STATE(snapshot)), "cannot snapshot private keyboard state")
            saved = True
            changed = original.STATE(*snapshot)
            changed[0x11] |= 0x80
            if shift:
                changed[0x10] |= 0x80
            SET_ACTIVE(hwnd)
            SET_FOCUS(hwnd)
            _require(bool(original.SET_KEY_STATE(changed)), "cannot set private modifier state")
            _require(bool(original.POST(hwnd, original.WM_KEYDOWN, key, 1)), "cannot post owned browser shortcut")
            return observe()
        finally:
            original.POST(hwnd, original.WM_KEYUP, key, 0xC0000001)
            if saved:
                original.SET_KEY_STATE(snapshot)
            original.ATTACH_INPUT(current, target, False)

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        return pool.submit(worker).result(timeout=55)


def _uia(job, root: Path, desktop: str, local: Path, hwnd: int, pid: int, name: str) -> dict:
    source = root / "owned-uia.ps1"
    if not source.exists():
        source.write_text(UIA_SCRIPT, encoding="utf-8")
    destination = root / f"uia-{name}.json"
    exe = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    process = job.spawn(exe, ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(source),
                              "-Target", str(hwnd), "-OwnerPid", str(pid), "-Destination", str(destination)],
                        desktop, local, root)
    _require(wait(process.hProcess, 20_000) == 0, "owned UI Automation snapshot timed out")
    _require(destination.is_file(), "owned UI Automation snapshot failed")
    return json.loads(destination.read_text(encoding="utf-8-sig"))


def history_evidence(snapshot: dict, documents: list[dict]) -> dict:
    """Require a visible history container and synthetic entries in its subtree."""
    rows = snapshot.get("rows", [])
    indexed = {row.get("index"): row for row in rows}
    containers = [row for row in rows if row.get("name", "").strip().casefold() in
                  {"历史记录", "歷程記錄", "歷史記錄", "history"}
                  and row.get("type") in {50009, 50025, 50026, 50032, 50033}
                  and not row.get("offscreen", True)]

    def inside(row, ancestor):
        seen = set()
        while row and row.get("index") not in seen:
            if row.get("index") == ancestor:
                return True
            seen.add(row.get("index"))
            row = indexed.get(row.get("parent"))
        return False

    matches = []
    for surface in containers:
        children = [row for row in rows if inside(row, surface["index"]) and not row.get("offscreen", True)]
        found = []
        for item in documents:
            title = [row for row in children if item["title"] in row.get("name", "")]
            url = [row for row in children if item["url"] in row.get("name", "")
                   or item["filename"] in row.get("name", "")]
            entries = [row for row in title if row in url and row.get("type") in {50005, 50024}]
            found.append({"title_matched": bool(title), "url_or_filename_matched": bool(url),
                          "same_history_entry_matched": bool(entries),
                          "entry_node_indices": [row["index"] for row in entries],
                          "title_node_indices": [row["index"] for row in title]})
        matches.append({"container_index": surface["index"], "container_name": surface["name"],
                        "surface_kind": "flyout" if any(row.get("class") == "BubbleFrameView" for row in children)
                        else "native_history_surface",
                        "entries": found, "descendants": len(children)})
    best = max(matches, key=lambda item: sum(row["title_matched"] for row in item["entries"]), default=None)
    return {"surface_observed": best is not None,
            "owned_entries_observed": bool(documents) and bool(best)
            and all(item["same_history_entry_matched"] for item in best["entries"]),
            "best_surface": best, "tree_truncated": snapshot.get("truncated", False)}


def publication_report(proof: dict) -> dict:
    """No paths, URL values, PIDs, usernames, UI labels or raw exceptions escape."""
    def digest(value):
        return value if isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) else None

    def version(value):
        return value if isinstance(value, str) and re.fullmatch(r"\d+(?:\.\d+){2,3}(?:-[A-Za-z0-9.-]+)?", value) else None

    layers = proof.get("layers", {})
    dock, history, restore = (layers.get(name, {}) for name in ("dock_actual_command", "native_ctrl_h", "native_restore"))
    return {
        "format": "HarborDesk.EdgeGuidance25.Public.v1",
        "status": proof.get("status") if proof.get("status") in {"passed", "partial", "failed"} else "failed",
        "versions": {"dock": "0.6.0-preview.25", "edge": version(proof.get("edge", {}).get("file_version")),
                     "webdriver": version(proof.get("driver", {}).get("file_version"))},
        "sha256": {"candidate": digest(proof.get("candidate", {}).get("sha256")),
                   "edge": digest(proof.get("edge", {}).get("sha256")),
                   "webdriver": digest(proof.get("driver", {}).get("sha256")),
                   "tested_script": digest(proof.get("script_sha256"))},
        "dock_actual_command": {"passed": dock.get("status") == "passed", "command_id": 214,
                                "profile_arguments_matched": dock.get("arguments_matched") is True,
                                "bound_config_unchanged": dock.get("binding_unchanged") is True},
        "native_ctrl_h": {"passed": history.get("status") == "passed",
                          "surface_kind": history.get("best_surface", {}).get("surface_kind")
                          if isinstance(history.get("best_surface"), dict)
                          and history["best_surface"].get("surface_kind") in {"flyout", "native_history_surface"} else None,
                          "absent_before_shortcut": history.get("baseline", {}).get("surface_observed") is False,
                          "native_surface_observed": history.get("surface_observed") is True,
                          "synthetic_entries_observed": history.get("owned_entries_observed") is True,
                          "uia_evidence_used": history.get("uia_evidence_used") is True,
                          "webdriver_navigation_counted": False,
                          "failure_reason": history.get("reason_code") if history.get("reason_code") in
                          {"history_surface_not_observed", "synthetic_history_entries_not_observed", "uia_snapshot_failed",
                           "shortcut_failed", "history_already_present"} else None},
        "native_restore": {"passed": restore.get("status") == "passed",
                           "closed_tab_absent": restore.get("closed_tab_absent") is True,
                           "new_handle_observed": restore.get("new_handle_observed") is True,
                           "url_matched": restore.get("url_matched") is True,
                           "title_matched": restore.get("title_matched") is True,
                           "content_matched": restore.get("content_matched") is True,
                           "same_profile_verified": restore.get("same_profile_verified") is True,
                           "navigated_after_close": False,
                           "failure_reason": "browser_restore_not_observed" if restore.get("status") == "partial" else None},
        "isolation": {key: proof.get("isolation", {}).get(key) is True for key in
                      ("fresh_user_data_dir", "private_desktop", "input_desktop_unchanged", "no_global_input", "owned_profile_verified")},
        "microsoft_signatures_valid": {name: proof.get(name, {}).get("status") == "Valid"
                                       for name in ("edge", "driver")},
        "evidence_levels": {"dock": "real_native_command_and_real_browser" if dock.get("status") == "passed" else "not_established",
                            "history": "real_native_accessibility_surface" if history.get("status") == "passed" else "partial_or_not_observed",
                            "restore": "real_browser_shortcut_and_document_match" if restore.get("status") == "passed" else "partial_or_not_observed"},
        "setup_failure": proof.get("status") == "failed",
        "failure_stage": proof.get("stage") if proof.get("status") == "failed"
        and proof.get("stage") in {"frozen_exe", "signed_binaries", "fixtures", "owned_browser", "dock_command", "native_shortcuts", "cleanup"}
        else None,
    }


def experiment(args, proof: dict):
    exe, output = args.exe.resolve(strict=True), args.output.resolve()
    proof["stage"] = "frozen_exe"
    proof["candidate"] = {"path": str(exe), "sha256": _digest(exe), "version": _version(exe)}
    _require(proof["candidate"]["sha256"] == CANDIDATE_HASH
             and proof["candidate"]["version"] == CANDIDATE_VERSION, "EXE is not frozen .25 33d0c693")
    edge = (args.edge or original._find_edge()).resolve(strict=True)
    proof["stage"] = "signed_binaries"
    proof["edge"] = original.signed_binary(edge)
    root = Path(tempfile.mkdtemp(prefix="HarborEdgeHistoryUI-", dir=output)).resolve()
    proof["temporary_root"] = str(root)
    driver = original._driver(args, root, proof["edge"]["file_version"], proof)
    proof["driver"] = original.signed_binary(driver)
    _require(proof["driver"]["file_version"] == proof["edge"]["file_version"], "Edge/driver versions differ")
    proof["stage"] = "fixtures"
    local, user_data = root / "localappdata", root / "edge-user-data"
    local.mkdir(); user_data.mkdir()
    documents = []
    for name in ("A", "B"):
        path = root / f"owned-{name}.html"
        title, marker = f"Harbor25 Synthetic {name} {uuid.uuid4().hex[:10]}", f"owned25-{uuid.uuid4().hex}"
        path.write_text(f'<!doctype html><meta charset="utf-8"><title>{html.escape(title)}</title>'
                        f'<h1>{html.escape(title)}</h1><p id="proof">{marker}</p>', encoding="utf-8")
        documents.append({"path": str(path), "filename": path.name, "url": path.as_uri(),
                          "title": title, "marker": marker, "sha256": _digest(path)})
    proof["documents"] = documents
    bridge, receipt = _bridge(root, edge, user_data)
    link = bridge.parent / "QA real Edge25 profile.lnk"
    _create_shortcut(link, bridge, bridge.parent)
    proof["test_bridge"] = {"path": str(bridge), "sha256": _digest(bridge), "fixed_user_data_dir": str(user_data)}
    input_before = original._input_desktop()
    job, wd = original.OwnedJob(), None
    proof["isolation"] = {"fresh_user_data_dir": True, "no_global_input": True,
                          "user_data_dir": str(user_data), "profile": EDGE_PROFILE}
    try:
        proof["stage"] = "owned_browser"
        with DockSession(exe, local, root) as dock:
            job.assign(dock.process.hProcess)
            proof["isolation"].update(private_desktop=dock.name != input_before, desktop=dock.name)
            browser_args = [f"--user-data-dir={user_data}", f"--profile-directory={EDGE_PROFILE}",
                            "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check",
                            "--disable-sync", "--disable-extensions", "--disable-background-networking",
                            "--disable-background-mode", "--force-renderer-accessibility", "about:blank"]
            browser = job.spawn(edge, browser_args, dock.name, local, root)
            _wait_for(lambda: original._windows(dock.desktop, browser.pid), "owned Edge window", 30)
            _require(_process_image(browser.hProcess) == edge, "spawned browser image differs")
            proof["browser"] = {"pid": browser.pid, "image": str(edge), "argv": browser_args}
            endpoint = user_data / "DevToolsActivePort"
            _wait_for(endpoint.is_file, "owned Edge automation endpoint", 15)
            debug_port = int(endpoint.read_text(encoding="utf-8").splitlines()[0])
            port = original._free_port()
            job.spawn(driver, [f"--port={port}", "--host=127.0.0.1", f"--log-path={root / 'webdriver.log'}"],
                      dock.name, local, root)
            wd = original.WebDriver(port)
            original._retry("official EdgeDriver ready", lambda: wd.request("GET", "/status"))
            caps = wd.attach_owned(debug_port)
            proof["webdriver_caps"] = caps
            # This browser-owned identity page verifies isolation before any synthetic browsing.
            wd.navigate("edge://version/")
            identity = wd.script("return {profile:document.getElementById('profile_path')?.textContent};")
            _require(Path(identity["profile"]).resolve() == (user_data / EDGE_PROFILE).resolve(), "browser profile differs")
            proof["isolation"].update(owned_profile_verified=True, browser_reported_profile=identity["profile"])
            seeded = []
            for index, item in enumerate(documents):
                if index:
                    wd.new_tab()
                wd.navigate(item["url"])
                seeded.append(original._document(wd, item))
            proof["synthetic_setup"] = {"documents": seeded, "history_navigation_used": False}
            proof["stage"] = "dock_command"
            _drop_shortcut(dock.hwnd, dock.desktop, exe, link, local)
            original._retry("explicit test profile bound", lambda: _read_bound_config(local, bridge))
            config = local / "HarborDesk/InteractiveDock/dock-layout-v2.json"
            unchanged = config.read_bytes(), config.stat().st_mtime_ns
            rows, (_, menu) = _inspect_edge_menu(dock.hwnd, dock.desktop, local,
                                                expected_title=EDGE_PROFILE, require_history=True)
            windows_before = {row["hwnd"] for row in original._windows(dock.desktop, browser.pid)}
            handles_before = wd.handles()
            _activate_menu_id(dock.hwnd, dock.desktop, menu, rows, 214)
            _wait_for(receipt.is_file, "real Edge bridge receipt", 20)
            bridge_proof = _receipt(receipt, edge, user_data)
            targets = _wait_for(lambda: [row for row in original._windows(dock.desktop, browser.pid)
                                         if row["hwnd"] not in windows_before], "Dock-created real Edge window", 20)
            _require(len(targets) == 1, "Dock did not create exactly one owned Edge window")
            hwnd = targets[0]["hwnd"]
            new_handles = _wait_for(lambda: [handle for handle in wd.handles() if handle not in handles_before],
                                    "Dock-created blank tab", 15)
            _require(len(new_handles) == 1, "Dock did not create exactly one blank tab")
            wd.switch(new_handles[0])
            _require(wd.url() == "about:blank", "Dock-created tab did not land on about:blank")
            _require((config.read_bytes(), config.stat().st_mtime_ns) == unchanged, "Dock launch changed its binding")
            proof["layers"]["dock_actual_command"] = {"status": "passed", "command_id": 214,
                "menu": rows, "bridge": bridge_proof, "window": targets[0], "handle": new_handles[0],
                "arguments_matched": True, "binding_unchanged": True}
            proof["stage"] = "native_shortcuts"
            history = proof["layers"]["native_ctrl_h"]
            history["shortcut_method"] = "Ctrl+H to verified private owned input queue; no global input"
            try:
                baseline = _uia(job, root, dock.name, local, hwnd, browser.pid, "before-ctrl-h")
                history["baseline"] = history_evidence(baseline, documents)
                if history["baseline"]["surface_observed"]:
                    history["reason_code"] = "history_already_present"
                    raise RuntimeError("history surface was present before the native shortcut")
                def observe_history():
                    time.sleep(1)
                    snapshot = _uia(job, root, dock.name, local, hwnd, browser.pid, "after-ctrl-h")
                    return history_evidence(snapshot, documents)
                found = _shortcut(dock.desktop, hwnd, browser.pid, edge, ord("H"), observe=observe_history)
                history.update(found, uia_evidence_used=True)
                history["status"] = "passed" if found["owned_entries_observed"] else "partial"
                if history["status"] == "partial":
                    history["reason_code"] = ("synthetic_history_entries_not_observed" if found["surface_observed"]
                                              else "history_surface_not_observed")
            except (OSError, RuntimeError) as error:
                history.update(status="partial", error=str(error))
                history.setdefault("reason_code", "shortcut_failed")
            # Restore is independent: create/close B in the Dock-created window,
            # then use only the native shortcut. No navigation follows the close.
            restore = proof["layers"]["native_restore"]
            try:
                original.POST(hwnd, original.WM_KEYDOWN, 0x1B, 1)
                original.POST(hwnd, original.WM_KEYUP, 0x1B, 0xC0000001)
                wd.switch(new_handles[0])
                closed = wd.new_tab()
                wd.navigate(documents[1]["url"])
                original._document(wd, documents[1])
                wd.call("DELETE", "/window")
                wd.switch(new_handles[0])
                remaining = wd.handles()
                restore.update(original_handle=closed, handles_after_close=remaining,
                               closed_tab_absent=closed not in remaining, same_profile_verified=True)
                _require(closed not in remaining, "synthetic B did not close")
                added = _shortcut(dock.desktop, hwnd, browser.pid, edge, ord("T"), shift=True,
                                  observe=lambda: _wait_for(lambda: [h for h in wd.handles() if h not in remaining],
                                                           "native restore creates tab", 12))
                _require(len(added) == 1, "native restore did not create exactly one tab")
                wd.switch(added[0])
                restored = original._retry("native restored original B", lambda: original._document(wd, documents[1]))
                restore.update(status="passed", restored_handle=added[0], restored_document=restored,
                               new_handle_observed=added[0] != closed, url_matched=True, title_matched=True,
                               content_matched=True, navigated_after_close=False)
            except (OSError, RuntimeError) as error:
                restore.update(status="partial", error=str(error))
            proof["stage"] = "cleanup"
            wd.close(); wd = None
            for row in original._windows(dock.desktop, browser.pid):
                original.POST(row["hwnd"], original.WM_CLOSE, 0, 0)
            proof["cleanup"] = {"browser_normal_exit": wait(browser.hProcess, 8000) == 0}
        proof["status"] = "passed" if all(row["status"] == "passed" for row in proof["layers"].values()) else "partial"
    finally:
        if wd:
            try:
                wd.close()
            except (OSError, RuntimeError):
                pass
        job.close()
        proof.setdefault("cleanup", {})["owned_job_closed"] = True
        proof["isolation"]["input_desktop_unchanged"] = original._input_desktop() == input_before


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--edge", type=Path)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--driver", type=Path)
    choice.add_argument("--download-driver", action="store_true")
    parser.add_argument("--output", type=Path, required=True, help="new evidence directory inside Q, outside checkout")
    args = parser.parse_args()
    if os.name != "nt" or not __debug__:
        parser.error("requires Windows without Python -O")
    output = args.output.resolve()
    qa_root = args.exe.resolve(strict=True).parent.parent
    checkout = Path(__file__).resolve().parent.parent
    if output.exists() or not output.parent.is_dir() or not output.is_relative_to(qa_root) or output.is_relative_to(checkout):
        parser.error("--output must be a new directory inside Q and outside checkout")
    output.mkdir()
    dependencies = [Path(__file__), Path(original.__file__),
                    Path(sys.modules["edge_history_ui_smoke"].__file__),
                    Path(sys.modules["p1_window_smoke"].__file__),
                    Path(__file__).with_name("test_edge_history_guidance25.py")]
    evidence_sources = output / "tested-sources"
    evidence_sources.mkdir()
    source_hashes = {}
    for source in dependencies:
        data = source.read_bytes()
        (evidence_sources / source.name).write_bytes(data)
        source_hashes[source.name] = _digest(source)
    proof = {"format": "HarborDesk.EdgeGuidance25.v1", "status": "running",
             "script_sha256": _digest(Path(__file__)), "started_at": datetime.now(timezone.utc).isoformat(),
             "dependency_sha256": source_hashes,
             "reference_review": {
                 "lume": {"scope": "native-rebuild/apps/shell, platform/windows/dock, platform/windows and tests/unit",
                          "edge_history_or_closed_tabs_api_found": False},
                 "glassboard": {"scope": "src/GlassBoard DockWindow.cs, RunningWindows.cs and browser-related source search",
                                "edge_history_or_closed_tabs_api_found": False}},
             "layers": {name: {"status": "not_run"} for name in ("dock_actual_command", "native_ctrl_h", "native_restore")},
             "reproduction_argv": [sys.executable, "-B", "-X", "utf8", str(Path(__file__).resolve()), *sys.argv[1:]]}
    try:
        experiment(args, proof)
    except Exception as error:
        proof.update(status="failed", error=f"{type(error).__name__}: {error}")
    proof["finished_at"] = datetime.now(timezone.utc).isoformat()
    (output / "private.json").write_text(json.dumps(proof, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    public = publication_report(proof)
    (output / "public.json").write_text(json.dumps(public, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(public, ensure_ascii=True, indent=2))
    return {"passed": 0, "partial": 2, "failed": 1}[proof["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
