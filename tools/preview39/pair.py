"""Verify actual .38/.39 routing, owned-directory state and upgrade/rollback preservation."""
import argparse
import ctypes as c
import json
from pathlib import Path
import time
import traceback

from config import BASE_VERSION, VERSION_TEXT, OLD_SHA, CLASS, CONTROL_IDS, CALENDAR_CHECK, sha, write_json
from owned_controls import Run, s, need, observe, close_system


def fingerprint(path):
    return dict(bytes=path.stat().st_size, sha256=sha(path))


def seed(profile, root, kind):
    files = {profile / "Lume/notes.json": "上游隐藏笔记保持\n".encode("utf8"),
             profile / "GlassBoard/notes.json": "独立笔记保持\n".encode("utf8"),
             root / "alpha.txt": b"owned organizer alpha\x00\xff\n",
             root / "保留 beta.txt": "原目录文件字节保持\n".encode("utf8")}
    if kind in ("future", "corrupt"):
        files[root / ".HarborDock39/collections.json"] = (
            b'{"version":99,"opaque":"owned future bytes"}\n'
            if kind == "future" else b'{owned malformed organizer state\n')
    need(kind in ("empty", "future", "corrupt", "persisted", "nested"), "unknown_organizer_pair_scenario")
    for path, data in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    return {str(path): fingerprint(path) for path in files}


def state_files(root):
    folder = root / ".HarborDock39"
    return {path.relative_to(root).as_posix(): fingerprint(path) for path in folder.rglob("*") if path.is_file()}


def protected_preserved(path, expected, kind):
    if fingerprint(path) == expected:
        return True
    # A corrupt store is recovered with its original bytes archived by the
    # production Store; new geometry may be saved when the window closes.
    if kind == "corrupt" and path.name == "collections.json":
        return any(fingerprint(copy) == expected for copy in path.parent.glob(path.name + ".corrupt-*"))
    return False


def visit(run, executable, version, root, kind, route):
    process, dock = run.dock(executable)
    _, menu = run.menu(dock)
    selected = [row for row in menu if row["id"] == 177]
    need(selected == ([dict(id=177, label="图标收纳 · 指定目录", disabled=False)] if version == 39 else []),
         "organizer177_menu_contract_changed")
    need([row for row in menu if row["id"] == 154] == [dict(id=154, label="日历", disabled=False)],
         "existing_calendar_menu_changed")
    result = dict(version=version, organizer_menu_available=version == 39)
    if version == 39:
        chosen = run.choose(dock, 177)
        picker = run.window("#32770", timeout=30)
        child = run.adopt(picker, executable, process.pid, "--icon-collections")
        # Cancelling the real directory chooser is the production cancel route.
        run.close(picker)
        need(s.wait(process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "picker_cancel_terminated_dock")
        direct, _ = run.spawn(executable, ["--icon-collections", str(root)])
        hwnd = run.window(CLASS, direct.pid, 30)
        run.open_windows[hwnd] = direct.pid
        controls = observe(run, hwnd, CONTROL_IDS)
        saved = False
        if kind in ("empty", "persisted", "nested"):
            run.message(hwnd, 0x111, 221)
            if kind == "persisted":
                label = c.create_unicode_buffer("回退保持集合")
                run.message(s.GET_CHILD(hwnd, 103), 0xC, 0, c.addressof(label))
                run.message(hwnd, 0x111, 210)
                saved = (root / ".HarborDock39/collections.json").is_file()
                need(saved, "organizer_state_not_published")
        if route == "system_close":
            close_system(run, hwnd)
        else:
            run.close(hwnd)
        result.update(actual_menu=chosen, actual_picker_child=child, native_controls=controls,
                      close_route=route, explicit_state_save=saved)
        need(s.wait(process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "organizer_close_terminated_dock")
    run.close(dock)
    return result


def execute(product, old, out):
    proof = json.loads((product / "verified.json").read_bytes())
    new = product / "HarborDock.exe"
    need(proof["passed"] and proof["version"] == VERSION_TEXT and sha(new) == proof["exe_sha256"], "unverified_organizer_product")
    need(sha(old) == OLD_SHA and not out.exists() and out.parent.is_dir(), "new_pair_output_and_pinned38_required")
    out.mkdir()
    started = time.monotonic()
    raw = dict(schema=1, passed=False, scenarios=[])
    try:
        identity = {}
        raw["identity"] = identity
        with Run(out / "identity", out / "identity-profile", identity) as run:
            for executable, expected in ((old, BASE_VERSION), (new, VERSION_TEXT)):
                need(run.cli(executable, ["--version"]) == [expected, ""], "organizer_pair_version_mismatch")
                need(run.cli(executable, ["--calendar-check"]) == [CALENDAR_CHECK, ""], "existing_calendar_selfcheck_changed")
            run.finish()
        for kind in ("empty", "future", "corrupt", "persisted", "nested"):
            case = dict(name=kind, visits=[])
            raw["scenarios"].append(case)
            profile = out / (kind + "-profile")
            root = out / ("所选目录 [39] & " + kind) / ("子目录" if kind == "nested" else "root")
            protected = seed(profile, root, kind)
            native = {}
            case["native"] = native
            state_before_old = None
            with Run(out / kind, profile, native) as run:
                for (executable, version), route in zip(((old, 38), (new, 39), (old, 38), (new, 39)),
                                                       ("wm_close", "wm_close", "system_close", "system_close")):
                    case["visits"].append(visit(run, executable, version, root, kind, route))
                    need(all(protected_preserved(Path(path), value, kind) for path, value in protected.items()),
                         "organizer_pair_changed_protected_file")
                    if version == 38 and state_before_old is not None:
                        need(state_files(root) == state_before_old, "preview38_changed_new_organizer_state")
                    if version == 39:
                        state_before_old = state_files(root)
                run.finish()
            case.update(passed=True, protected_files=len(protected), new_state_preserved_by_old=True,
                        new_state_files=len(state_before_old or {}))
        raw["passed"] = True
    except Exception as error:
        raw["error_type"] = type(error).__name__
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [case.get("native", {}) for case in raw["scenarios"]]
    processes = [process for session in sessions for process in session.get("processes", [])]
    result = dict(schema=1, kind="preview39_38_organizer_native_pair", passed=False, new_version=VERSION_TEXT,
                  old_version=BASE_VERSION, sequence=[38, 39, 38, 39],
                  completed_roundtrips=sum(case.get("passed", False) for case in raw["scenarios"]),
                  profiles=[case["name"] for case in raw["scenarios"] if case.get("passed")],
                  lifecycle=dict(total_processes=len(processes), natural_exit0=sum(process.get("natural_exit") and process.get("exit_code") == 0
                      for process in processes), forced_cleanup_sessions=sum(session.get("forced_cleanup", False) for session in sessions)),
                  protected_files=sum(case.get("protected_files", 0) for case in raw["scenarios"]),
                  input_desktop_unchanged=all(session.get("input_desktop_unchanged") for session in sessions),
                  binary_preserved=sha(new) == proof["exe_sha256"] and sha(old) == OLD_SHA,
                  global_input_used=False, new_state_preserved_by_old=True, elapsed_seconds=raw["elapsed_seconds"])
    result["passed"] = bool(raw["passed"] and result["completed_roundtrips"] == 5 and result["protected_files"] == 22
        and result["lifecycle"]["natural_exit0"] == result["lifecycle"]["total_processes"] == 44
        and result["lifecycle"]["forced_cleanup_sessions"] == 0 and result["input_desktop_unchanged"] and result["binary_preserved"])
    write_json(out / "public-receipt.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old38", "out"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    raise SystemExit(0 if execute(options.product.resolve(strict=True), options.old38.resolve(strict=True), options.out.resolve()) else 1)
