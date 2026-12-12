"""Exercise the actual preview36/37 Dock-to-capture route and rollback."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import time
import traceback

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "taskbar34-qa"))
from driver import fingerprint
from native import Run, s, need
from config import BASE_VERSION, VERSION_TEXT, OLD_SHA, OLD_IDS, NEW_IDS, CLASS, CAPTURE_CHECK, sha, write_json


def seed(profile, kind):
    files = {"HarborDesk/Pair37/untouched.bin": b"owned capture batch profile\x00\xff\n",
        "Lume/notes.json": '保留上游笔记测试字节\n'.encode("utf8"),
        "Lume/radial.json": b'{"version":99,"enabled":true,"owned":"radial"}\n',
        "Lume/minimize-animation.json": b'{"version":99,"enabled":true,"owned":"minimize"}\n',
        "GlassBoard/notes.json": '保留GlassBoard笔记测试字节\n'.encode("utf8")}
    if kind == "legacy":
        files["HarborDesk/CountdownDays/countdown-days-v1.json"] = (
            '{"version":1,"next_id":2,"events":[{"id":1,"title":"保留旧事件","date":"2028-02-29"}],'
            '"position":[80,80]}\n').encode("utf8")
        files["HarborDesk/CountdownDays/countdown-days-v2.json"] = (
            '{"version":2,"next_id":1,"events":[],"position":[80,80]}\n').encode("utf8")
    elif kind == "future":
        files["HarborDesk/CountdownDays/countdown-days-v2.json"] = b'{"version":99,"future":"owned opaque"}\n'
    elif kind != "empty":
        raise ValueError("Unknown pair profile")
    for name, data in files.items():
        path = profile / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    return {name: fingerprint(profile / name) for name in files}


def close_panel(run, hwnd, route):
    if route != "system_close":
        run.close(hwnd, via=route, close_id=6514)
        return
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = route
    run.message(hwnd, 0x112, 0xF060)
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "capture_system_close_retained_window")
    run.open_windows.pop(hwnd, None)


def visit(run, exe, version, route):
    process, dock = run.dock(exe)
    _, menu = run.menu(dock)
    need([row for row in menu if row["id"] == 168] ==
         [dict(id=168, label="截图与标注", disabled=False)], "capture_menu_168_changed")
    chosen = run.choose(dock, 168)
    hwnd = run.window(CLASS)
    child = run.adopt(hwnd, exe, process.pid, "--capture")
    controls = run.controls(hwnd, NEW_IDS if version == 37 else OLD_IDS)
    need(controls["controls"]["6500"]["enabled"] and controls["controls"]["6514"]["enabled"],
         "capture_or_close_disabled")
    need(not controls["controls"]["6510"]["enabled"], "empty_capture_can_save")
    if version == 37:
        for ident in (6515, 6516, 6517, 6518, 6519, 6520):
            need(not controls["controls"][str(ident)]["enabled"], "empty_editor_tool_enabled")
    close_panel(run, hwnd, route)
    need(s.wait(process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "capture_close_terminated_dock")
    run.close(dock)
    return dict(version=version, menu=chosen, child=child, controls=controls, close_route=route,
                screen_acquisition_command_sent=False, clipboard_command_sent=False)


def execute(product, old, out):
    proof = json.loads((product / "verified.json").read_bytes())
    new = product / "HarborDock.exe"
    need(proof["passed"] and proof["version"] == VERSION_TEXT and sha(new) == proof["exe_sha256"],
         "unverified_preview37_product")
    need(sha(old) == OLD_SHA, "wrong_public_preview36_rollback")
    need(not out.exists() and out.parent.is_dir(), "new_pair_output_required")
    out.mkdir()
    started = time.monotonic()
    raw = dict(schema=1, passed=False, scenarios=[])
    try:
        identity = {}
        raw["identity"] = identity
        with Run(out / "identity", out / "identity-profile", identity) as run:
            for exe, expected in ((old, BASE_VERSION), (new, VERSION_TEXT)):
                need(run.cli(exe, ["--version"]) == [expected, ""], "pair_version_mismatch")
                need(run.cli(exe, ["--capture-check"]) == [CAPTURE_CHECK, ""], "pair_capture_check_mismatch")
            run.finish()
        for kind in ("empty", "legacy", "future"):
            case = dict(name=kind, sequence=[36, 37, 36, 37], visits=[])
            raw["scenarios"].append(case)
            profile = out / (kind + "-profile")
            protected = seed(profile, kind)
            session = {}
            case["native"] = session
            with Run(out / kind, profile, session) as run:
                for (exe, version), route in zip(((old, 36), (new, 37), (old, 36), (new, 37)),
                                                 ("wm_close", "button", "escape", "system_close")):
                    case["visits"].append(visit(run, exe, version, route))
                    need(all(fingerprint(profile / name) == value for name, value in protected.items()),
                         "capture_rollback_changed_protected_profile")
                run.finish()
            case.update(passed=True, protected_files=len(protected), protected_files_preserved=True,
                        hidden_candidate_files=sum(name.startswith(("Lume/", "GlassBoard/")) for name in protected))
        raw["passed"] = True
    except Exception as error:
        raw["error_type"] = type(error).__name__
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    raw["binary_preserved"] = sha(new) == proof["exe_sha256"] and sha(old) == OLD_SHA
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [case.get("native", {}) for case in raw["scenarios"]]
    processes = [process for session in sessions for process in session.get("processes", [])]
    public = dict(schema=1, kind="preview37_36_capture_native_pair", passed=False,
        new_version=VERSION_TEXT, old_version=BASE_VERSION, new_sha256=sha(new), old_sha256=OLD_SHA,
        sequence=[36, 37, 36, 37], completed_roundtrips=sum(case.get("passed", False) for case in raw["scenarios"]),
        profiles=[case["name"] for case in raw["scenarios"] if case.get("passed")],
        lifecycle=dict(total_processes=len(processes), natural_exit0=sum(process.get("natural_exit")
            and process.get("exit_code") == 0 for process in processes),
            forced_cleanup_sessions=sum(session.get("forced_cleanup", False) for session in sessions)),
        configuration=dict(protected_files=sum(case.get("protected_files", 0) for case in raw["scenarios"]),
            compared_fields=["sha256", "size", "mtime_ns", "file_id"],
            hidden_candidate_data_files=sum(case.get("hidden_candidate_files", 0) for case in raw["scenarios"])),
        input_desktop_unchanged=bool(sessions) and all(session.get("input_desktop_unchanged") for session in sessions),
        binary_preserved=raw["binary_preserved"], close_routes=["wm_close", "button", "escape", "system_close"],
        global_input_used=False, screen_acquisition_commands_sent=0, clipboard_commands_sent=0,
        elapsed_seconds=raw["elapsed_seconds"])
    public["passed"] = bool(raw["passed"] and public["binary_preserved"] and public["completed_roundtrips"] == 3
        and public["lifecycle"]["natural_exit0"] == public["lifecycle"]["total_processes"] == 28
        and public["lifecycle"]["forced_cleanup_sessions"] == 0 and public["input_desktop_unchanged"]
        and public["configuration"]["protected_files"] == 18 and public["configuration"]["hidden_candidate_data_files"] == 12)
    write_json(out / "public-receipt.json", public)
    print(json.dumps(public, ensure_ascii=False), flush=True)
    return public["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old36", "out"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    raise SystemExit(0 if execute(options.product.resolve(strict=True), options.old36.resolve(strict=True),
                                 options.out.resolve()) else 1)
