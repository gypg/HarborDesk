"""Prepare the supplied .33 without a .34 build: baseline_check.py old new_output."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import time
import traceback

from driver import (EXPECTED_OLD, OLD_SHA256, fingerprint, files, compare_files,
                    seed, visit, now, write_new)
from native import Run, s, need


def check(old, output):
    old = old.resolve(strict=True)
    output = output.resolve()
    output.mkdir(exist_ok=False)
    report = dict(schema=1, kind="baseline_preparation_not_pair_acceptance", started_at=now(),
                  old_sha256=s.sha256(old), old_expected_sha256=OLD_SHA256,
                  pair_status="waiting_for_supplied34", scenarios=[], passed=False)
    start = time.monotonic()
    for mode in ("clean", "legacy", "future"):
        case = dict(name=mode, native={}, passed=False)
        report["scenarios"].append(case)
        try:
            need(report["old_sha256"] == OLD_SHA256, "specified_baseline33_hash_mismatch")
            profile = output / (mode + "-profile")
            seed(profile, mode)
            before = files(profile)
            with Run(output / mode, profile, case["native"]) as run:
                if mode == "clean":
                    version, _ = run.cli(old, ["--version"])
                    need(version == EXPECTED_OLD, "baseline33_version_mismatch")
                    case["actual_version"] = version
                elif mode == "legacy":
                    run.cli(old, ["--theme", "light-blue"])
                    before = files(profile)
                case["visit"] = visit(run, old, old=True, index=1)
                run.finish()
            after = files(profile)
            diff = compare_files(before, after)
            case.update(before=before, after=after, configuration_diff=diff)
            need(not diff["changed"] and not diff["removed"], "baseline33_changed_protected_data")
            need(set(diff["added"]) <= {"HarborDesk/DesktopIcons/desktop-icons.instance.lock"},
                 "baseline33_unexpected_profile_file")
            case["passed"] = True
        except Exception as error:
            case["reason"] = str(error) if isinstance(error, s.Failure) else type(error).__name__
            with (output / (mode + ".failure.txt")).open("x", encoding="utf8") as stream:
                traceback.print_exc(file=stream)
        print(("PASS " if case["passed"] else "FAIL ") + mode, flush=True)
    report.update(finished_at=now(), elapsed_seconds=round(time.monotonic() - start, 3),
                  binary_unchanged=s.sha256(old) == report["old_sha256"],
                  passed_count=sum(x["passed"] for x in report["scenarios"]), total=3)
    report["passed"] = report["passed_count"] == 3 and report["binary_unchanged"]
    write_new(output / "receipt.json", report)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    result = check(args.old, args.new_output)
    print(json.dumps({key: result[key] for key in ("passed", "passed_count", "total", "elapsed_seconds")}, indent=2))
    raise SystemExit(0 if result["passed"] else 1)
