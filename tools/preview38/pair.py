"""Verify real preview37/38 Dock/calendar routing and versioned preference rollback."""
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
from config import BASE_VERSION, VERSION_TEXT, OLD_SHA, CLASS, BASE_IDS, NEW_IDS, CALENDAR_CHECK, sha, write_json


def seed(profile, kind):
    files = {"HarborDesk/Pair38/untouched.bin": b"owned calendar pair\x00\xff\n",
             "Lume/notes.json": "保留上游笔记原字节\n".encode("utf8"),
             "GlassBoard/notes.json": "保留独立笔记仓库\n".encode("utf8")}
    if kind == "legacy":
        files["HarborDesk/Calendar/calendar-v1.json"] = (
            '{"version":1,"year":2028,"month":2,"day":29,"position":[80,80]}\n').encode("utf8")
    elif kind in ("future", "corrupt"):
        files["HarborDesk/Calendar/calendar-preferences-v2.json"] = (
            b'{"version":99,"opaque":"owned future bytes"}\n' if kind == "future" else b"{owned malformed preferences\n")
    elif kind not in ("empty", "persisted"):
        raise ValueError("Unknown calendar pair scenario")
    for name, data in files.items():
        path = profile / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    return {name: fingerprint(profile / name) for name in files}


def visit(run, executable, version, route, kind, profile):
    process, dock = run.dock(executable)
    _, menu = run.menu(dock)
    need([row for row in menu if row["id"] == 154] == [dict(id=154, label="日历", disabled=False)],
         "calendar_menu154_changed")
    chosen = run.choose(dock, 154)
    hwnd = run.window(CLASS)
    child = run.adopt(hwnd, executable, process.pid, "--calendar")
    controls = run.controls(hwnd, NEW_IDS if version == 38 else BASE_IDS)
    need(controls["controls"][str(0x1101)]["enabled"], "calendar_previous_disabled")
    preferences = profile / "HarborDesk/Calendar/calendar-preferences-v2.json"
    persisted = None
    if version == 38 and kind == "persisted":
        run.message(s.GET_CHILD(hwnd, 0x110c), 0xF5)
        run.message(s.GET_CHILD(hwnd, 0x1112), 0xF5)
        need(preferences.is_file(), "calendar_preferences_not_published")
        persisted = fingerprint(preferences)
    if route == "system_close":
        pid = run.owned(hwnd)
        run.records[pid][1]["close_route"] = route
        run.message(hwnd, 0x112, 0xF060)
        run.finish_process(pid)
        need(not s.IS_WINDOW(hwnd), "Calendar system close retained window")
        run.open_windows.pop(hwnd, None)
    else:
        run.close(hwnd, via=route)
    need(s.wait(process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "calendar_close_terminated_dock")
    run.close(dock)
    return dict(version=version, child=child, menu=chosen, controls=controls, close_route=route,
                preferences_published=persisted is not None), persisted


def execute(product, old, out):
    proof = json.loads((product / "verified.json").read_bytes())
    new = product / "HarborDock.exe"
    need(proof["passed"] and proof["version"] == VERSION_TEXT and sha(new) == proof["exe_sha256"], "Unverified .38 product")
    need(sha(old) == OLD_SHA and not out.exists() and out.parent.is_dir(), "Fresh pair output and pinned .37 required")
    out.mkdir()
    raw = dict(schema=1, passed=False, scenarios=[])
    started = time.monotonic()
    try:
        identity = {}
        raw["identity"] = identity
        with Run(out / "identity", out / "identity-profile", identity) as run:
            for executable, expected in ((old, BASE_VERSION), (new, VERSION_TEXT)):
                need(run.cli(executable, ["--version"]) == [expected, ""], "Calendar pair version mismatch")
                need(run.cli(executable, ["--calendar-check"]) == [CALENDAR_CHECK, ""], "Calendar self-check mismatch")
            run.finish()
        for kind in ("empty", "legacy", "future", "corrupt", "persisted"):
            case = dict(name=kind, visits=[])
            raw["scenarios"].append(case)
            profile = out / (kind + "-profile")
            protected = seed(profile, kind)
            native = {}
            case["native"] = native
            preference_before_old = None
            with Run(out / kind, profile, native) as run:
                for (executable, version), route in zip(((old, 37), (new, 38), (old, 37), (new, 38)),
                                                       ("wm_close", "wm_close", "system_close", "wm_close")):
                    visited, saved = visit(run, executable, version, route, kind, profile)
                    case["visits"].append(visited)
                    need(all(fingerprint(profile / name) == value for name, value in protected.items()),
                         "Calendar pair changed protected configuration")
                    if version == 37 and preference_before_old is not None:
                        need(fingerprint(profile / "HarborDesk/Calendar/calendar-preferences-v2.json") == preference_before_old,
                             "Old calendar modified new version preferences")
                    if saved is not None:
                        preference_before_old = saved
                run.finish()
            case.update(passed=True, protected_files=len(protected), preferences_preserved_by_old=True)
        raw["passed"] = True
    except Exception as error:
        raw["error_type"] = type(error).__name__
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [case.get("native", {}) for case in raw["scenarios"]]
    processes = [process for session in sessions for process in session.get("processes", [])]
    result = dict(schema=1, kind="preview38_37_calendar_native_pair", passed=False, new_version=VERSION_TEXT,
        old_version=BASE_VERSION, sequence=[37, 38, 37, 38], completed_roundtrips=sum(case.get("passed", False) for case in raw["scenarios"]),
        profiles=[case["name"] for case in raw["scenarios"] if case.get("passed")],
        lifecycle=dict(total_processes=len(processes), natural_exit0=sum(process.get("natural_exit") and process.get("exit_code") == 0
             for process in processes), forced_cleanup_sessions=sum(session.get("forced_cleanup", False) for session in sessions)),
        protected_files=sum(case.get("protected_files", 0) for case in raw["scenarios"]),
        input_desktop_unchanged=all(session.get("input_desktop_unchanged") for session in sessions),
        binary_preserved=sha(new) == proof["exe_sha256"] and sha(old) == OLD_SHA,
        global_input_used=False, preferences_preserved_by_old=True, elapsed_seconds=raw["elapsed_seconds"])
    result["passed"] = bool(raw["passed"] and result["completed_roundtrips"] == 5 and result["protected_files"] == 18
        and result["lifecycle"]["natural_exit0"] == result["lifecycle"]["total_processes"] == 44
        and result["lifecycle"]["forced_cleanup_sessions"] == 0 and result["input_desktop_unchanged"] and result["binary_preserved"])
    write_json(out / "public-receipt.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old37", "out"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    raise SystemExit(0 if execute(options.product.resolve(strict=True), options.old37.resolve(strict=True), options.out.resolve()) else 1)
