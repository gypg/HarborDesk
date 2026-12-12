"""Derive a path/PID-free paired receipt: summarize.py receipt.json new_public_json."""
from __future__ import annotations

import argparse
import json
from pathlib import Path


def public_receipt(value):
    sessions, visits = [], []
    for case in value["scenarios"]:
        for key in ("native", "legacy_setup"):
            if key in case:
                sessions.append(case[key])
        visits += case.get("visits", [])
        sessions += [step["native"] for step in case.get("visits", [])]
    processes = [p for session in sessions for p in session.get("processes", [])]
    taskbar = [p for step in visits for p in step.get("taskbar_panels", [])]
    icons = [step["icons"] for step in visits if "icons" in step]
    complete = [case for case in value["scenarios"] if case.get("sequence") == [33, 34, 33, 34]]
    preserved = [case for case in complete if case.get("legacy_and_unknown_data_preserved")]
    failures = []
    for case in value["scenarios"]:
        for failure in case.get("contract_failures", []):
            failures.append(dict(scenario=case["name"], **failure))
    result = dict(schema=1, kind="taskbar34_entry_pair_minimal_receipt", passed=value["passed"],
                  expected_new=value["expected_new"], expected_old=value["expected_old"],
                  expected_new_sha256=value.get("expected_new_sha256"),
                  expected_old_sha256=value.get("expected_old_sha256"),
                  new_sha256=value["new_sha256"], old_sha256=value["old_sha256"],
                  elapsed_seconds=value["elapsed_seconds"],
                  top_level=dict(total=value["total"], passed=value["passed_count"], failed=value["failed_count"]),
                  completed_roundtrips=len(complete), sequence=[33, 34, 33, 34],
                  profiles=[case["name"] for case in complete],
                  menus=dict(dock_visits=len(visits), menu175_real_panels=len(icons),
                             taskbar176_real_panels=len(taskbar),
                             same_exe_parent_and_commandline_verified=sum(
                                 p["child"].get("same_executable_path")
                                 and p["child"].get("command_line_verified") for p in taskbar),
                             menu175_matches_original33=bool(complete) and all(
                                 case.get("menu175_matches_original33") for case in complete)),
                  lifecycle=dict(total_processes=len(processes),
                                 natural_exit0=sum(p.get("natural_exit") and p.get("exit_code") == 0 for p in processes),
                                 dock_windows=sum(p.get("args") == ["--windowed"] for p in processes),
                                 icon_windows=sum(p.get("args") == ["--desktop-icons"] for p in processes),
                                 taskbar_windows=sum(p.get("args") == ["--taskbar"] for p in processes),
                                 forced_cleanup_sessions=sum(session.get("forced_cleanup", False) for session in sessions),
                                 all_jobs_empty_before_cleanup=bool(sessions) and all(
                                     session.get("active_before_cleanup") == 0 for session in sessions)),
                  configuration=dict(preserved_roundtrips=len(preserved),
                                     protected_seed_files=sum(len(case.get("seed_files", {})) for case in complete),
                                     compared_fields=["sha256", "size", "mtime_ns", "file_id"],
                                     allowed_new_file="HarborDesk/DesktopIcons/desktop-icons.instance.lock"),
                  desktop=dict(kind="owned_never_activated", global_input_used=False,
                               input_desktop_unchanged=bool(sessions) and all(
                                   session.get("input_desktop_unchanged") for session in sessions)),
                  system_mutation_buttons_invoked=value["system_mutation_buttons_invoked"],
                  setter_evidence="private panel mutation buttons disabled; driver uses Refresh and Close only; entry source review recorded separately",
                  contract_failures=failures,
                  binary_unchanged=value["binary_unchanged"])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path)
    parser.add_argument("new_public_json", type=Path)
    args = parser.parse_args()
    result = public_receipt(json.loads(args.receipt.read_text(encoding="utf8")))
    with args.new_public_json.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
