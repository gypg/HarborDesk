"""Five actual .40 -> .41 -> .40 -> .41 performance lifecycle round trips."""
import argparse
import json
from pathlib import Path
import time
import traceback
from config import *
from owned_controls import Run, s, observe, lifecycle, close_system, session_ok


def snapshots(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in root.rglob("*") if p.is_file()}


def seed(profile, chosen, kind):
    files = {profile / "Lume/notes.json": b"owned upstream sentinel\0\xff",
             profile / "GlassBoard/notes.json": "独立用户哨兵保持\n".encode(),
             chosen / "相邻 [41] &.txt": b"owned neighbor; preserve\0\xff"}
    if kind != "empty":
        files.update({profile / "HarborDesk/Clock/clock-v1.json": b'{"version":1,"opaque":"existing clock bytes"}\n',
                      chosen / ".HarborDock39/collections.json": b'{"version":99,"opaque":"existing organizer state"}\n',
                      profile / "HarborDesk/future-performance.json": b'{"version":99,"keep":"future bytes"}\n'})
    for p, data in files.items():
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
    return {str(p): sha(p) for p in files}


def visit(run, exe, version, kind, number):
    process, dock = run.dock(exe)
    _, menu = run.menu(dock)
    need([r for r in menu if r["id"] == 164] == [dict(id=164, label="系统性能", disabled=False)], "performance_menu164_changed")
    need(any(r["id"] == 177 and not r["disabled"] for r in menu), "existing_organizer_menu_lost")
    route = run.choose(dock, 164)
    panel = run.window(CLASS, timeout=25)
    child = run.adopt(panel, exe, process.pid, "--performance")
    data = lifecycle(run, panel, version, hide=kind in ("empty", "hide-close", "reopen"), minimize=kind in ("persisted", "nested", "reopen"))
    if kind == "hide-close":
        from owned_controls import SHOW
        SHOW(panel, 0)
    if number % 2:
        close_system(run, panel)
    else:
        run.close(panel)
    need(s.wait(process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "performance_close_terminated_dock")
    run.close(dock)
    return dict(version=version, actual_menu=route, child=child, controls_and_lifecycle=data,
                parent_dock_survived_panel_close=True, panel_process_released=True)


def execute(product, old, out):
    proof = json.loads((product / "verified.json").read_bytes())
    new = product / "HarborDock.exe"
    need(proof["passed"] and proof["version"] == VERSION_TEXT and sha(new) == proof["exe_sha256"] == NEW_SHA and sha(old) == OLD_SHA, "pinned41_40_required")
    out.mkdir(parents=True, exist_ok=False)
    raw = dict(schema=1, passed=False, sequence=[40, 41, 40, 41], scenarios=[])
    started = time.monotonic()
    try:
        raw["identity"] = {}
        with Run(out / "id", out / "ip", raw["identity"]) as run:
            for exe, version in ((old, 40), (new, 41)):
                need([text.strip() for text in run.capture(exe, ["--version"])[1]] == [BASE_VERSION if version == 40 else VERSION_TEXT, ""], "pair_actual_version_mismatch")
                need(run.capture(exe, ["--performance-check"])[1][0].strip() == expected_check("Performance", version), "pair_performance_selfcheck_failed")
            run.finish()
        for index, kind in enumerate(("empty", "persisted", "nested", "hide-close", "reopen")):
            case = dict(name=kind, visits=[], native={})
            raw["scenarios"].append(case)
            profile, chosen = out / ("p" + str(index)), out / ("目录[]&" + str(index))
            profile.mkdir()
            chosen.mkdir()
            protected = seed(profile, chosen, kind)
            with Run(out / ("n" + str(index)), profile, case["native"]) as run:
                for number, (exe, version) in enumerate(((old, 40), (new, 41), (old, 40), (new, 41))):
                    case["visits"].append(visit(run, exe, version, kind, number))
                    need(all(sha(Path(p)) == h for p, h in protected.items()), "pair_changed_clock_organizer_or_sentinel")
                run.finish()
            need(session_ok(case["native"]), "pair_session_not_natural")
            case.update(passed=True, protected_files=len(protected), protected_sha256=protected)
        raw["passed"] = True
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [case["native"] for case in raw["scenarios"]]
    procs = [p for session in sessions for p in session.get("processes", [])]
    result = dict(schema=1, kind="preview41_40_actual_performance_pair", passed=False, sequence=raw["sequence"],
                  completed_roundtrips=sum(c.get("passed", False) for c in raw["scenarios"]),
                  protected_files=sum(c.get("protected_files", 0) for c in raw["scenarios"]),
                  total_processes=len(procs), natural_exit0=sum(p.get("natural_exit") and p.get("exit_code") == 0 for p in procs),
                  forced_cleanup_sessions=sum(s.get("forced_cleanup", False) for s in sessions),
                  input_desktop_unchanged=all(s.get("input_desktop_unchanged") for s in sessions),
                  all_jobs_empty=all(s.get("active_before_cleanup") == 0 for s in sessions),
                  all_handles_released=all(session_ok(s) for s in sessions), global_input_used=False,
                  binary_preserved=sha(new) == NEW_SHA and sha(old) == OLD_SHA,
                  shared_sampling_scope="process-local; fixture verifies shared source/resource counts",
                  elapsed_seconds=raw["elapsed_seconds"])
    result["passed"] = bool(raw["passed"] and result["completed_roundtrips"] == 5 and result["protected_files"] == 27
                            and result["natural_exit0"] == result["total_processes"] == 44
                            and not result["forced_cleanup_sessions"] and result["all_jobs_empty"]
                            and result["all_handles_released"] and result["binary_preserved"])
    write_json(out / "public-receipt.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result["passed"]


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old40", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    raise SystemExit(0 if execute(a.product.resolve(strict=True), a.old40.resolve(strict=True), a.out.resolve()) else 1)
