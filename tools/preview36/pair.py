"""Exercise actual .35/.36 Dock menus, countdown panels and sidecar rollback."""
from __future__ import annotations

import argparse
import ctypes as c
import json
from pathlib import Path
import sys
import time
import traceback

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "taskbar34-qa"))
from driver import fingerprint
from native import Run, s, need
from build import BASE_VERSION, VERSION_TEXT, sha, write_json

OLD_SHA = "c0d6db3b0ee01e284ab2ddc384c7b725cfdeabbab2a30ec268004138abb07e50"
CLASS = "HarborDesk.CountdownDays.v1"
V1 = "HarborDesk/CountdownDays/countdown-days-v1.json"
V2 = "HarborDesk/CountdownDays/countdown-days-v2.json"
OLD_IDS = tuple(range(4800, 4811))
NEW_IDS = tuple(range(4800, 4817))


def set_text(run, hwnd, ident, text):
    buf = c.create_unicode_buffer(text)
    run.message(s.GET_CHILD(hwnd, ident), 0xC, 0, c.addressof(buf))


def selection(run, hwnd, ident, index):
    child = s.GET_CHILD(hwnd, ident)
    run.message(child, 0x14E, index)  # CB_SETCURSEL
    run.message(hwnd, 0x111, ident | (1 << 16), child)  # CBN_SELCHANGE


def rows(run, hwnd):
    control = s.GET_CHILD(hwnd, 4800)
    count = run.message(control, 0x18B)  # LB_GETCOUNT
    need(0 <= count <= 128, "invalid_countdown_list_size")
    result = []
    for index in range(count):
        length = run.message(control, 0x18A, index)
        need(0 <= length <= 8192, "invalid_countdown_row_length")
        buf = c.create_unicode_buffer(length + 1)
        run.message(control, 0x189, index, c.addressof(buf))
        result.append(buf.value)
    return result


def close_panel(run, hwnd, system_close):
    if not system_close:
        run.close(hwnd)
        return
    # Countdown declares WM_CLOSE, not an Escape accelerator. Exercise the
    # title-bar/system Close route as well as the direct close message.
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = "system_close"
    run.message(hwnd, 0x112, 0xF060)  # WM_SYSCOMMAND / SC_CLOSE
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "countdown_system_close_retained_window")
    run.open_windows.pop(hwnd, None)


def seed(profile, kind):
    path = profile / V1
    path.parent.mkdir(parents=True)
    record = {"version": 1, "next_id": 2, "events": [
        {"id": 1, "title": "原版保留事件", "date": "2024-02-29"}], "position": [80, 80]}
    path.write_bytes((json.dumps(record, ensure_ascii=False, indent=2) + "\n").encode("utf8"))
    unknown = profile / "HarborDesk/CountdownDays/future-owned-record.bin"
    unknown.write_bytes(b"owned QA opaque bytes\x00\xff\n")
    if kind == "empty_v2":
        modern = {"version": 2, "next_id": 1, "events": [], "position": [80, 80]}
        (profile / V2).write_bytes((json.dumps(modern, indent=2) + "\n").encode("utf8"))
    elif kind == "future_v2":
        (profile / V2).write_bytes(b'{"version":99,"next_id":1,"events":[],"position":[80,80]}\n')
    elif kind == "damaged_v2":
        (profile / V2).write_bytes(b'{"version":2,"events":[broken]\xff\n')
    protected = {unknown.relative_to(profile).as_posix(): fingerprint(unknown)}
    if kind != "plain_edit":
        protected[V1] = fingerprint(path)
    if kind in ("empty_v2", "future_v2", "damaged_v2"):
        protected[V2] = fingerprint(profile / V2)
    return protected


def visit(run, exe, version, profile, kind, nth, mutate=False):
    proc, dock = run.dock(exe)
    menu, items = run.menu(dock)
    need([item for item in items if item["id"] == 155] ==
         [dict(id=155, label="倒数日", disabled=False)], "countdown_menu_155_changed")
    chosen = run.choose(dock, 155)
    hwnd = run.window(CLASS)
    child = run.adopt(hwnd, exe, proc.pid, "--countdown-days")
    snapshot = run.controls(hwnd, NEW_IDS if version == 36 else OLD_IDS)
    observed = rows(run, hwnd)
    expected = 0 if version == 36 and kind in ("empty_v2", "future_v2", "damaged_v2") else 1
    if kind == "plain_edit" and nth >= 2:
        expected = 2
    if kind == "rich_migration" and nth == 3:
        expected = 3
    need(len(observed) == expected, "countdown_roundtrip_event_count_mismatch")
    if expected:
        need("原版保留事件" in observed[0], "legacy_countdown_title_missing")
    readonly = version == 36 and kind in ("future_v2", "damaged_v2")
    need(snapshot["controls"]["4803"]["enabled"] == (not readonly), "countdown_readonly_add_mismatch")
    if readonly:
        need("只读" in snapshot["controls"]["4806"]["text"], "countdown_readonly_reason_missing")
    if mutate:
        if kind == "plain_edit":
            set_text(run, hwnd, 4801, "纯公历新事件")
            set_text(run, hwnd, 4802, "2028-02-29")
            run.message(s.GET_CHILD(hwnd, 4803), 0xF5)
            actual = json.loads((profile / V1).read_bytes())
            need(actual["version"] == 1 and len(actual["events"]) == 2 and not (profile / V2).exists(),
                 "plain_edit_did_not_keep_35_schema")
            need(all(set(event) == {"id", "title", "date"} for event in actual["events"]), "new_fields_written_to_v1")
        else:
            legacy_before = fingerprint(profile / V1)
            selection(run, hwnd, 4811, 0)  # Spring Festival
            run.message(s.GET_CHILD(hwnd, 4803), 0xF5)
            selection(run, hwnd, 4813, 1)  # From holiday to personal count-up
            run.message(s.GET_CHILD(hwnd, 4803), 0xF5)
            actual = json.loads((profile / V2).read_bytes())
            need(actual["version"] == 2 and len(actual["events"]) == 3, "rich_migration_missing")
            need(actual["events"][1]["preset"] == "springFestival"
                 and actual["events"][1]["mode"] == "down"
                 and actual["events"][2]["preset"] == "custom"
                 and actual["events"][2]["mode"] == "up", "native_presets_or_countup_missing")
            need(fingerprint(profile / V1) == legacy_before, "rich_migration_changed_legacy_35_file")
        need(len(rows(run, hwnd)) == (2 if kind == "plain_edit" else 3), "native_save_did_not_refresh_rows")
    close_panel(run, hwnd, bool(nth % 2))
    need(s.wait(proc.hProcess, 0) == 258 and s.IS_WINDOW(dock), "countdown_close_terminated_dock")
    run.close(dock)
    return {"version": version, "menu": chosen, "child": child, "events": len(observed),
            "read_only": readonly, "mutated": mutate, "close_route": "system_close" if nth % 2 else "wm_close"}


def execute(product, old, out):
    proof = json.loads((product / "verified.json").read_bytes())
    new = product / "HarborDock.exe"
    need(proof["passed"] and proof["version"] == VERSION_TEXT and sha(new) == proof["exe_sha256"], "unverified_36_product")
    need(sha(old) == OLD_SHA, "wrong_public_35_rollback")
    need(not out.exists() and out.parent.is_dir(), "pair_output_must_be_new")
    out.mkdir()
    started = time.monotonic()
    raw = {"schema": 1, "passed": False, "scenarios": []}
    try:
        cli = {}
        raw["identity"] = cli
        with Run(out / "identity", out / "identity-profile", cli) as run:
            for exe, expected in ((old, BASE_VERSION), (new, VERSION_TEXT)):
                output = run.cli(exe, ["--version"])
                need(output == [expected, ""], "pair_version_identity_mismatch")
            run.finish()
        for kind in ("plain_edit", "rich_migration", "empty_v2", "future_v2", "damaged_v2"):
            case = {"name": kind, "sequence": [35, 36, 35, 36], "visits": []}
            raw["scenarios"].append(case)
            profile = out / (kind + "-profile")
            protected = seed(profile, kind)
            modern_after_migration = None
            native = {}
            case["native"] = native
            with Run(out / kind, profile, native) as run:
                for nth, (exe, version) in enumerate(((old, 35), (new, 36), (old, 35), (new, 36))):
                    case["visits"].append(visit(run, exe, version, profile, kind, nth,
                        mutate=nth == 1 and kind in ("plain_edit", "rich_migration")))
                    need(all(fingerprint(profile / name) == value for name, value in protected.items()),
                         "protected_countdown_file_changed")
                    if kind == "rich_migration" and nth == 1:
                        modern_after_migration = fingerprint(profile / V2)
                    if kind == "rich_migration" and nth >= 2:
                        need(fingerprint(profile / V2) == modern_after_migration, "rollback_changed_rich_36_records")
                run.finish()
            case.update(native=native, protected_files=len(protected), protected_files_preserved=True,
                        modern_preserved_on_rollback=kind != "rich_migration" or modern_after_migration == fingerprint(profile / V2), passed=True)
        raw["passed"] = True
    except Exception as error:
        raw.update(error_type=type(error).__name__)
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    raw["binary_preserved"] = sha(new) == proof["exe_sha256"] and sha(old) == OLD_SHA
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [case.get("native", {}) for case in raw["scenarios"]]
    processes = [proc for session in sessions for proc in session.get("processes", [])]
    public = {"schema": 1, "kind": "preview36_35_countdown_native_pair", "passed": raw["passed"] and raw["binary_preserved"],
        "new_version": VERSION_TEXT, "old_version": BASE_VERSION,
        "new_sha256": sha(new), "old_sha256": OLD_SHA, "sequence": [35, 36, 35, 36],
        "completed_roundtrips": sum(case.get("passed", False) for case in raw["scenarios"]),
        "profiles": [case["name"] for case in raw["scenarios"] if case.get("passed")],
        "lifecycle": {"total_processes": len(processes), "natural_exit0": sum(
            proc.get("natural_exit") and proc.get("exit_code") == 0 for proc in processes),
            "forced_cleanup_sessions": sum(session.get("forced_cleanup", False) for session in sessions)},
        "configuration": {"protected_files": sum(case.get("protected_files", 0) for case in raw["scenarios"]),
            "compared_fields": ["sha256", "size", "mtime_ns", "file_id"],
            "v1_legacy_schema_kept": any(case.get("passed") and case["name"] == "plain_edit" for case in raw["scenarios"]),
            "v2_rich_records_preserved_on_rollback": any(case.get("passed") and case["name"] == "rich_migration" for case in raw["scenarios"])},
        "input_desktop_unchanged": bool(sessions) and all(session.get("input_desktop_unchanged") for session in sessions),
        "global_input_used": False, "elapsed_seconds": raw["elapsed_seconds"], "binary_preserved": raw["binary_preserved"]}
    public["passed"] = bool(public["passed"] and public["completed_roundtrips"] == 5
        and public["lifecycle"]["natural_exit0"] == public["lifecycle"]["total_processes"] == 42
        and public["lifecycle"]["forced_cleanup_sessions"] == 0 and public["input_desktop_unchanged"])
    write_json(out / "public-receipt.json", public)
    print(json.dumps(public, ensure_ascii=False), flush=True)
    return public["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old35", "out"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if execute(args.product.resolve(strict=True), args.old35.resolve(strict=True), args.out.resolve()) else 1)
