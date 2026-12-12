"""Run five controlled 44→45→44→45 desktop collection round trips."""
from __future__ import annotations

import argparse
import ctypes as c
import json
from pathlib import Path
import time
import traceback

from config import (
    BASE_FILES, BASE_MANIFEST_SHA, BASE_TREE, BASE_VERIFIED_SHA, BASE_VERSION,
    IDENTITY_PATH, LEGACY_MENU_ID, MANIFEST_SHA, NEW_CLASS, NEW_EXE_SHA,
    NEW_MENU_ID, NEW_VERIFIED_SHA, OLD_CLASS, OLD_EXE_SHA, PRODUCT, ROLLBACK,
    SOURCE_FILES, SOURCE_TREE, VERSION_TEXT, need, sha, write_json,
)
from fixtures import (
    SCENARIOS, prepare_scenario, profile_sentinels, state_path,
)
from owned_controls import Run, s

EXPECTED_MENU = {
    LEGACY_MENU_ID: "图标收纳 · 指定目录",
    NEW_MENU_ID: "桌面图标收纳 · 多窗口",
}
SEQUENCE = (("44", 44), ("45", 45), ("44", 44), ("45", 45))

GET_FILE_ATTRIBUTES = c.windll.kernel32.GetFileAttributesW
GET_FILE_ATTRIBUTES.argtypes = [c.c_wchar_p]
GET_FILE_ATTRIBUTES.restype = c.c_uint32


def file_attributes(path: Path) -> int:
    value = GET_FILE_ATTRIBUTES(str(path))
    if value == 0xFFFFFFFF:
        raise OSError(c.get_last_error(), "GetFileAttributesW", str(path))
    return int(value)


def source_snapshot(roots: dict[str, Path]) -> dict[str, dict[str, object]]:
    result = {}
    for label in ("user", "public"):
        root = roots[label]
        for path in sorted(root.rglob("*")):
            if path.is_file():
                result[label + "/" + path.relative_to(root).as_posix()] = {
                    "sha256": sha(path), "attributes": file_attributes(path),
                }
    return result


def tree_snapshot(root: Path) -> dict[str, str]:
    if not root.exists():
        return {}
    return {path.relative_to(root).as_posix(): sha(path)
            for path in sorted(root.rglob("*")) if path.is_file()}


def store_bytes(roots: dict[str, Path]) -> bytes | None:
    path = state_path(roots["state"])
    return path.read_bytes() if path.is_file() else None


def decode_store(data: bytes | None) -> dict | None:
    if data is None:
        return None
    return json.loads(data.decode("utf-8"))


def verify_menu(run: Run, dock: int, version: int) -> list[dict]:
    _, rows = run.menu(dock)
    by_id = {row["id"]: row for row in rows}
    legacy = by_id.get(LEGACY_MENU_ID)
    need(legacy == {"id": LEGACY_MENU_ID, "label": EXPECTED_MENU[LEGACY_MENU_ID],
                    "disabled": False}, "actual legacy menu 177 changed")
    desktop = by_id.get(NEW_MENU_ID)
    if version == 45:
        need(desktop == {"id": NEW_MENU_ID, "label": EXPECTED_MENU[NEW_MENU_ID],
                         "disabled": False}, "actual desktop menu 179 changed")
    else:
        need(desktop is None, "rollback 44 unexpectedly exposes menu 179")
    account = by_id.get(178)
    need(account == {"id": 178, "label": "账号与在线服务", "disabled": False},
         "cumulative account menu changed")
    return rows


def process_output(streams) -> tuple[str, str]:
    values = []
    for stream in streams[1:]:
        stream.flush()
        values.append(Path(stream.name).read_bytes().decode("utf-8-sig", "replace"))
    return tuple(values)


def wait_windows(run: Run, process, streams, expected_class: str,
                 expected_count: int, timeout: float) -> list[int]:
    handle = run.records[process.pid][0]
    deadline = time.monotonic() + timeout
    while True:
        found = run.desk.windows(expected_class, process.pid, visible_only=True)
        if len(found) == expected_count:
            return found
        if len(found) > expected_count:
            raise RuntimeError(f"too_many_windows:{expected_class}:{len(found)}>{expected_count}")
        status = s.wait(handle, 0)
        if status == 0:
            code = c.c_uint32()
            if not s.exitcode(handle, c.byref(code)):
                raise RuntimeError("process_exit_code_unavailable_before_window")
            stdout, stderr = process_output(streams)
            raise RuntimeError(
                f"process_exited_before_window:{expected_class}:exit={code.value};"
                f"stdout={stdout!r};stderr={stderr!r}")
        if time.monotonic() >= deadline:
            candidates = []
            for hwnd in run.desk.windows(process_id=process.pid, visible_only=False):
                candidates.append({"hwnd": int(hwnd), "class_name": s.class_name(hwnd),
                                   "title": run.text(hwnd), "visible": bool(s.VISIBLE(hwnd))})
            stdout, stderr = process_output(streams)
            raise RuntimeError(
                f"window_timeout:{expected_class}:expected={expected_count};"
                f"candidates={candidates!r};stdout={stdout!r};stderr={stderr!r}")
        time.sleep(0.05)


def run_specified_legacy(run: Run, exe: Path, directory: Path,
                         version: int, close_route: str) -> dict:
    before = (directory / "legacy-177-sentinel.txt").read_bytes()
    process, streams = run.spawn(exe, ["--icon-collections", str(directory)])
    expected_class = OLD_CLASS if version == 44 else NEW_CLASS
    hwnd = wait_windows(run, process, streams, expected_class, 1, 30)[0]
    window = run.register_window(hwnd, process.pid)
    details = run.inspect(process.pid)
    parent, argv = details["parent_pid"], details["argv"]
    need(argv[1:] == ["--icon-collections", str(directory)],
         "specified legacy directory arguments changed")
    run.close_one(hwnd, close_route)
    run.finish_process(process.pid, timeout=30)
    need((directory / "legacy-177-sentinel.txt").read_bytes() == before,
         "specified legacy directory sentinel changed")
    return {"version": version, "menu_id": LEGACY_MENU_ID,
            "route": "actual --icon-collections specified-directory entry",
            "pid": process.pid, "parent_pid": parent, "argv": argv,
            "window": window, "directory": str(directory),
            "sentinel_sha256": sha(directory / "legacy-177-sentinel.txt"),
            "external_close_route": close_route, "natural_exit": True}


def run_desktop_collections(run: Run, exe: Path, roots: dict[str, Path],
                            scenario: str, close_route: str) -> dict:
    args = ["--desktop-collections", *(str(roots[name]) for name in ("state", "user", "public"))]
    process, streams = run.spawn(exe, args)
    if scenario == "future":
        deadline = time.monotonic() + 35
        dialog = None
        while time.monotonic() < deadline:
            dialogs = run.desk.windows("#32770", process.pid, visible_only=True)
            if dialogs:
                need(len(dialogs) == 1, "future_state_multiple_error_dialogs")
                dialog = run.register_window(dialogs[0], process.pid)
                run.close_one(dialogs[0], "wm_close")
                break
            if s.wait(run.records[process.pid][0], 0) == 0:
                break
            time.sleep(0.025)
        run.finish_expected(process.pid, expected=1, timeout=30)
        stdout, stderr = process_output(streams)
        need("未来版本" in stderr, "future state rejection reason changed")
        need(not run.desk.windows(NEW_CLASS, process.pid), "future state unexpectedly opened a writable collection")
        run.records[process.pid][1]["expected_protected_rejection"] = True
        return {"pid": process.pid, "future_state_rejected": True,
                "natural_exit": True, "exit_code": 1, "dialog": dialog,
                "stdout": stdout, "stderr": stderr}
    expected = 2 if scenario == "multiwindow" else 1
    hwnds = wait_windows(run, process, streams, NEW_CLASS, expected, 35)
    windows = [run.register_window(hwnd, process.pid) for hwnd in hwnds]
    details = run.inspect(process.pid)
    parent, argv = details["parent_pid"], details["argv"]
    need(argv[1:] == args, "controlled desktop collection arguments changed")
    if expected > 1:
        close_result = run.close_all_windows(process.pid, NEW_CLASS, first_route=close_route)
    else:
        hwnd = int(windows[0]["hwnd"])
        run.close_one(hwnd, close_route)
        run.finish_process(process.pid, timeout=30)
        close_result = {"windows_before_close": windows,
                        "close_messages": [close_route], "remaining_windows": 0,
                        "natural_exit": run.records[process.pid][1].get("natural_exit"),
                        "exit_code": run.records[process.pid][1].get("exit_code")}
    return {"pid": process.pid, "parent_pid": parent, "argv": argv,
            "expected_windows": expected, "observed_windows": windows,
            "close": close_result, "natural_exit": run.records[process.pid][1].get("natural_exit"),
            "exit_code": run.records[process.pid][1].get("exit_code")}


def create_stage_profile(path: Path) -> dict:
    path.mkdir(parents=True, exist_ok=False)
    for name in ("home", "local", "roaming", "common"):
        (path / name).mkdir()
    return profile_sentinels(path)


def verify_hidden_exclusion(roots: dict[str, Path], store: bytes | None) -> dict:
    require_data = decode_store(store)
    need(require_data is not None, "hidden-source scenario did not persist desktop state")
    known = require_data["state"].get("new_entries", {}).get("known", [])
    normalized = [str(value).replace("/", "\\").casefold() for value in known]
    hidden = str(roots["user"] / "hidden45.txt").replace("/", "\\").casefold()
    system = str(roots["public"] / "system45.txt").replace("/", "\\").casefold()
    visible = str(roots["user"] / "visible45.txt").replace("/", "\\").casefold()
    need(not any(hidden in path for path in normalized), "hidden source entered the automatic-import snapshot")
    need(not any(system in path for path in normalized), "system source entered the automatic-import snapshot")
    need(any(visible in path for path in normalized), "visible controlled source was not observed")
    return {"checked": True, "known_paths": known, "hidden_excluded": True,
            "system_excluded": True, "visible_observed": True}


def visit(product: Path, rollback: Path, version: int, scenario: str,
          index: int, roots: dict[str, Path], out: Path,
          case: dict,
          expected_first45_state: bytes | None,
          expected_legacy_state: bytes | None) -> tuple[dict, bytes | None, bytes | None]:
    label = f"visit-{index + 1}-{version}"
    stage_dir = out / label
    profile = out.parent / ("p" + str(SCENARIOS.index(scenario)) + str(index))
    profile_proof = create_stage_profile(profile)
    exe = product / "HarborDock.exe" if version == 45 else rollback / "HarborDock.exe"
    expected_version = VERSION_TEXT if version == 45 else BASE_VERSION
    route = "wm_close" if index in (0, 2) else "sc_close"
    source_before = source_snapshot(roots)
    store_before = store_bytes(roots)
    legacy_roots = {"state": roots["legacy177"]}
    legacy_store_before = store_bytes(legacy_roots)
    legacy_before = (roots["legacy177"] / "legacy-177-sentinel.txt").read_bytes()
    native = {"version": version, "scenario": scenario, "stage": label,
              "source_before": source_before, "processes": [], "windows": []}
    result = {"version": version, "scenario": scenario, "stage": label,
              "close_route": route, "menu": [], "native": native,
              "profile_sentinels": profile_proof}
    case["visits"].append(result)
    try:
        with Run(stage_dir, profile, native) as run:
            actual_version = run.cli(exe, ["--version"])
            need(actual_version == [expected_version, ""], "pair visit executable version mismatch")
            result["version_output"] = actual_version[0]
            process, dock = run.dock(exe)
            run.wait_idle(process.pid, timeout=30)
            result["menu"] = verify_menu(run, dock, version)
            result["specified_legacy"] = run_specified_legacy(
                run, exe, roots["legacy177"], version, route)

            if version == 45:
                result["desktop_collections"] = run_desktop_collections(
                    run, exe, roots, scenario, route)

            run.close_one(dock, route)
            run.finish_process(process.pid, timeout=30)
            run.finish()
            native["job_empty"] = True

        native["input_desktop_unchanged"] = run.receipt.get("input_desktop_unchanged")
        native["foreground_unchanged_observed"] = run.receipt.get("foreground_unchanged_observed")
        native["forced_cleanup"] = bool(run.receipt.get("forced_cleanup"))
        after_sources = source_snapshot(roots)
        need(after_sources == source_before, "controlled User/Public desktop source bytes or attributes changed")
        need((roots["legacy177"] / "legacy-177-sentinel.txt").read_bytes() == legacy_before,
             "old specified directory sentinel changed during the pair")
        native["source_after"] = after_sources
        native["source_preserved"] = after_sources == source_before
        native["legacy_sentinel_preserved"] = True
        profile_after = {str(path): {"bytes": path.stat().st_size, "sha256": sha(path)}
                         for path in (Path(name) for name in profile_proof)}
        need(profile_after == profile_proof, "owned profile sentinel bytes changed")
        native["profile_sentinels_after"] = profile_after

        store_after = store_bytes(roots)
        legacy_store_after = store_bytes(legacy_roots)
        if version == 44:
            need(store_after == store_before, "rollback 44 modified preview45 collection state")
            result["rollback_state_preserved"] = True
            if expected_legacy_state is not None:
                need(legacy_store_after == legacy_store_before,
                     "rollback 44 modified the specified legacy 177 state")
        else:
            if scenario == "future":
                need(store_after == store_before, "future/corrupt collection bytes were rewritten")
                result["protected_state_bytes_preserved"] = True
            if scenario == "corrupt":
                original = b'{"version":\xff,"damaged":true}\n'
                preserved = [path for path in state_path(roots["state"]).parent.glob("collections.json.corrupt-*")
                             if path.read_bytes() == original]
                need(store_after == original or preserved,
                     "corrupt original bytes were not retained as source or sidecar")
                result["corrupt_original_preserved"] = True
                result["corrupt_sidecars"] = [{"path": str(path), "sha256": sha(path)} for path in preserved]
            if scenario == "hidden":
                result["hidden_source_check"] = verify_hidden_exclusion(roots, store_after)
            if expected_first45_state is not None:
                need(store_before == expected_first45_state,
                     "second preview45 launch did not start from the first launch's persisted state")
            result["persisted_state_sha256"] = sha_bytes(store_after) if store_after is not None else None
            expected_first45_state = store_after
            if expected_legacy_state is not None and index == 3:
                need(legacy_store_after == legacy_store_before,
                     "second preview45 legacy 177 launch changed persisted bytes")
        result["legacy_state_before_sha256"] = sha_bytes(legacy_store_before) if legacy_store_before is not None else None
        result["legacy_state_after_sha256"] = sha_bytes(legacy_store_after) if legacy_store_after is not None else None
        expected_legacy_state = legacy_store_after
        native["store_before_sha256"] = sha_bytes(store_before) if store_before is not None else None
        native["store_after_sha256"] = sha_bytes(store_after) if store_after is not None else None
        native["natural_exit_processes"] = sum(bool(row.get("natural_exit")) and row.get("exit_code") == 0
                                                 for row in native["processes"])
        native["all_processes_expected_natural_exit"] = all(
            row.get("natural_exit") and row.get("exit_matched") for row in native["processes"])
        need(native["job_empty"] and not native["forced_cleanup"]
             and native["input_desktop_unchanged"] is True
             and native["all_processes_expected_natural_exit"], "visit process/desktop cleanup incomplete")
        result["passed"] = True
        return result, expected_first45_state, expected_legacy_state
    except Exception as error:
        result.update(passed=False, error_type=type(error).__name__, error=str(error))
        native.setdefault("forced_cleanup", bool(native.get("active_before_cleanup", 0)))
        native.setdefault("job_empty", native.get("active_before_cleanup", 0) == 0)
        native.setdefault("input_desktop_unchanged", None)
        native["partial_process_count"] = len(native.get("processes", []))
        failure_path = stage_dir / "failure.json"
        if stage_dir.is_dir() and not failure_path.exists():
            result["failure_receipt"] = str(failure_path)
            write_json(failure_path, result)
        raise


def sha_bytes(value: bytes) -> str:
    import hashlib
    return hashlib.sha256(value).hexdigest()


def verify_executable_identity(product: Path, rollback: Path) -> dict:
    product, rollback = product.resolve(strict=True), rollback.resolve(strict=True)
    need(product == PRODUCT.resolve(strict=True) and product.name == "product45-2",
         "pair input is not the pinned product45-2")
    need(rollback == ROLLBACK.resolve(strict=True) and rollback.name == "product44-3",
         "pair rollback is not the pinned product44-3")
    identity = json.loads(IDENTITY_PATH.read_bytes())
    need(identity.get("product_tree") == SOURCE_TREE
         and identity.get("product_files") == SOURCE_FILES
         and identity.get("product_manifest_sha256") == MANIFEST_SHA
         and identity.get("product_verified_sha256") == NEW_VERIFIED_SHA,
         "pinned product45-2 identity receipt does not match config")
    need(identity.get("rollback_tree") == BASE_TREE
         and identity.get("rollback_files") == BASE_FILES
         and identity.get("rollback_manifest_sha256") == BASE_MANIFEST_SHA
         and identity.get("rollback_verified_sha256") == BASE_VERIFIED_SHA,
         "pinned product44-3 identity receipt does not match config")
    need(sha(product / "verified.json") == NEW_VERIFIED_SHA
         and sha(rollback / "verified.json") == BASE_VERIFIED_SHA,
         "frozen input verification receipts changed")
    current = product / "HarborDock.exe"
    previous = rollback / "HarborDock.exe"
    need(sha(current) == NEW_EXE_SHA, "frozen product45-2 executable identity changed")
    need(sha(previous) == OLD_EXE_SHA, "frozen product44-3 executable identity changed")
    return {"product45_exe_sha256": NEW_EXE_SHA,
            "rollback44_exe_sha256": OLD_EXE_SHA,
            "source_identity_receipt": str(Path(__file__).with_name("identity.json"))}


def execute(product: Path, rollback: Path, out: Path) -> dict:
    product, rollback, out = product.resolve(strict=True), rollback.resolve(strict=True), out.resolve()
    need(not out.exists() and out.parent.is_dir(), "pair output must be a fresh external QA directory")
    raw = {"schema": 1, "kind": "preview45_actual_desktop_pair",
           "passed": False, "sequence": [44, 45, 44, 45],
           "scenarios": [], "identity": {}, "global_input_used": False,
           "browser_or_login_requested": False, "real_platform_actions": "pending"}
    started = time.monotonic()
    out.mkdir()
    try:
        raw["identity"] = verify_executable_identity(product, rollback)
        need(product.name == "product45-2" and rollback.name == "product44-3",
             "pair inputs are not the pinned passing identities")
        for scenario in SCENARIOS:
            case_dir = out / scenario
            case_dir.mkdir()
            roots = prepare_scenario(scenario, case_dir / "controlled-input")
            if scenario == "hidden":
                roots["hidden_files"] = {
                    "visible": roots["user"] / "visible45.txt",
                    "hidden": roots["user"] / "hidden45.txt",
                    "system": roots["public"] / "system45.txt",
                }
            if scenario == "legacy177":
                roots["legacy177"].joinpath("legacy-177-sentinel.txt").write_bytes(
                    b"preview45 owned directory fixture\n")
            case = {"name": scenario, "passed": False, "visits": [],
                    "initial_store_sha256": sha(state_path(roots["state"]))
                    if state_path(roots["state"]).is_file() else None}
            raw["scenarios"].append(case)
            first45_state = None
            legacy_state = None
            for index, (_, version) in enumerate(SEQUENCE):
                visit_result, first45_state, legacy_state = visit(
                    product, rollback, version, scenario, index, roots, case_dir,
                    case, first45_state, legacy_state)
                print(f"完成配对阶段：{scenario} {visit_result['stage']}", flush=True)
            case["protected_source_files"] = len(source_snapshot(roots))
            case["desktop_state_sha256"] = sha_bytes(store_bytes(roots)) if store_bytes(roots) is not None else None
            case["passed"] = all(row["passed"] for row in case["visits"])
            need(case["passed"], "scenario pair did not complete: " + scenario)
        raw["passed"] = len(raw["scenarios"]) == len(SCENARIOS) == 5
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    raw["source_identity"] = {"version": VERSION_TEXT,
                              "tree": "4048818a71e44ac3f4414b5df693d621981c474bdbd0ea7711dcaaf1fdc97564",
                              "files": 1024,
                              "rollback_version": BASE_VERSION,
                              "rollback_tree": "9c986459bef09cedd40f5706ec8fb8a41cbc4650aedb9f253cfc74239d753cdd",
                              "rollback_files": 1011}
    write_json(out / "receipt.json", raw)
    all_native = [visit["native"] for case in raw["scenarios"] for visit in case["visits"]]
    processes = [process for native in all_native for process in native.get("processes", [])]
    summary = {
        "schema": 1,
        "kind": "preview45_44_actual_desktop_pair_summary",
        "passed": bool(raw["passed"] and len(raw["scenarios"]) == 5
                       and all(case["passed"] for case in raw["scenarios"])
                       and all(item.get("job_empty") and item.get("input_desktop_unchanged") is True
                               and not item.get("forced_cleanup") for item in all_native)
                       and all(row.get("natural_exit") and row.get("exit_matched")
                               for row in processes)
                       and sha(product / "HarborDock.exe") == NEW_EXE_SHA
                       and sha(rollback / "HarborDock.exe") == OLD_EXE_SHA),
        "sequence": [44, 45, 44, 45],
        "scenarios": [case["name"] for case in raw["scenarios"]],
        "completed_roundtrips": sum(bool(case["passed"]) for case in raw["scenarios"]),
        "total_processes": len(processes),
        "natural_exit0": sum(bool(row.get("natural_exit")) and row.get("exit_code") == 0
                              for row in processes),
        "expected_protected_rejections": sum(bool(row.get("expected_protected_rejection")) for row in processes),
        "owned_desktop_stages": len(all_native),
        "empty_jobs": sum(bool(item.get("job_empty")) for item in all_native),
        "forced_cleanup_stages": sum(bool(item.get("forced_cleanup")) for item in all_native),
        "external_close_routes": sorted({visit["close_route"] for case in raw["scenarios"]
                                          for visit in case["visits"]}),
        "controlled_sources_only": True,
        "source_identity": raw["source_identity"],
        "raw_receipt_sha256": sha(out / "receipt.json"),
        "elapsed_seconds": raw["elapsed_seconds"],
        "real_platform": "pending",
    }
    write_json(out / "verified.json", summary)
    print(json.dumps(summary, ensure_ascii=False), flush=True)
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("product", type=Path)
    parser.add_argument("rollback", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    result = execute(args.product, args.rollback, args.out)
    raise SystemExit(0 if result["passed"] else 1)
