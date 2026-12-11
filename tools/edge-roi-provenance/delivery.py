"""Validate one completed attempt and create NEW delivery files; no test rerun."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import zipfile

from audit import COMMIT, FROZEN_SHA, R2_SHA


REQUIRED_CASES = {
    "static_owned_pattern", "fixed_pattern_readback", "local_animation_and_static_control",
    "stale_screen_roi_after_move", "inflight_one_pixel_move", "move_during_owned_render_discards_hash",
    "one_pixel_region_hole_with_four_good_corners", "one_pixel_owned_overlay_stops_at_non_target",
    "overlay_removed_recovers", "nonclient_offset_client_to_screen", "hidden_window_rejected",
    "native_resources_released_after_warmup", "second_lifetime_has_no_resource_growth",
}


def need(ok, code):
    if not ok:
        raise ValueError(code)


def validate(summary, native, custody, audit):
    need(summary.get("result") == "private_fixture_and_offline_tests_pass" and summary.get("offline_exit_code") == 0,
         "attempt_did_not_pass")
    need(native.get("result") == "fixture_pass_cleanup_pending" and custody.get("result") == "fixture_pass",
         "native_or_custody_failure")
    names = [row["case"] for row in native.get("cases", [])]
    need(len(names) == len(set(names)) and set(names) == REQUIRED_CASES
         and all(row.get("qa_pass") is True for row in native["cases"]), "incomplete_or_duplicate_native_cases")
    need(custody.get("exit_code") == custody.get("final_exit_code") == 0 and custody.get("timed_out") is False
         and custody.get("physical_context_unchanged") is True and custody.get("cleanup", {}).get("passed") is True
         and custody["cleanup"].get("remaining_owned_desktop_windows") == 0
         and custody["cleanup"].get("desktop_closed") is True, "cleanup_or_physical_context_failed")
    need(summary.get("composition_provenance") == native.get("composition_provenance") == "not_tested"
         and summary.get("r2_attribution") == native.get("r2_attribution") == audit.get("r2_attribution") == "unresolved"
         and summary.get("physical_screen_capture") is native.get("physical_screen_capture") is False
         and native.get("desktop_pixels_read") == 0, "unearned_composition_or_attribution_claim")
    need(audit.get("source_commit") == COMMIT and audit.get("frozen_exe_sha256") == FROZEN_SHA
         and audit.get("r2_exe_sha256") == R2_SHA and audit.get("inputs_unchanged") is True
         and audit.get("original_round4_measured") is False, "wrong_audit_identity_or_missing_status")
    rounds = audit.get("rounds", [])
    need([row.get("round") for row in rounds] == ["1-control-100", "2-slot-100", "3-slot-150", "4-control-150"],
         "wrong_round_order")
    fourth = rounds[-1]
    need(tuple(fourth.get(k) for k in ("moving_dwm_frames", "moving_changes", "clean_intervals", "application_phase1_s_ok"))
         == (227, 4, 3, 281) and fourth.get("adequate_clean_sample") is False, "anomaly_or_missing_sample_changed")
    return {"offline_exit_code": 0, "native_cases": len(names), "physical_context_unchanged": True,
            "original_round4_measured": False, "composition_provenance": "not_tested", "r2_attribution": "unresolved"}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write(path, obj):
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(obj, stream, indent=2, ensure_ascii=False, allow_nan=False)
        stream.write("\n")


def deliver(root, attempt):
    need(re.fullmatch(r"attempt-[1-9][0-9]*", attempt) is not None, "invalid_attempt_name")
    folder = root / attempt
    records = [json.loads((folder / name).read_bytes()) for name in
               ("summary.json", "native.json", "custody.json", "source-audit.json")]
    checks = validate(*records)
    summary, _native, _custody, audit = records
    source = folder / "tool-source"
    tool = Path(__file__).resolve().parent
    need({p.name for p in source.iterdir() if p.is_file()} == set(summary["tool_sha256"]), "source_inventory_mismatch")
    for name, expected in summary["tool_sha256"].items():
        need(digest(source / name) == digest(tool / name) == expected, "delivered_tool_differs_from_tested_tool")
    log = (folder / "unit-tests.log").read_text(encoding="utf-8")
    counts = re.findall(r"^Ran ([0-9]+) tests? in", log, re.MULTILINE)
    need(len(counts) == 1 and "\nOK\n" in log, "missing_unit_test_count")
    zip_path = root / "edge-roi-provenance-tool.zip"
    need(not (root / "summary.json").exists() and not zip_path.exists(), "delivery_output_exists")
    with zipfile.ZipFile(zip_path, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(source.iterdir()):
            if path.is_file():
                archive.write(path, "edge-roi-provenance/" + path.name)
    with zipfile.ZipFile(zip_path) as archive:
        need(archive.testzip() is None, "delivery_zip_crc_failed")
    artifacts = {p.relative_to(root).as_posix(): digest(p) for p in sorted(folder.rglob("*")) if p.is_file()}
    artifacts[zip_path.name] = digest(zip_path)
    report = {"schema": 1, "result": "private_fixture_and_offline_tests_pass", "accepted_attempt": attempt,
              "checks": checks, "offline_tests": int(counts[0]), "source_commit": COMMIT,
              "frozen_exe_sha256": FROZEN_SHA, "r2_exe_sha256": R2_SHA,
              "rounds": audit["rounds"], "artifacts_sha256": artifacts,
              "prior_attempts_retained": [p.name for p in sorted(root.glob("attempt-*")) if p.is_dir() and p.name != attempt],
              "physical_screen_capture": False, "dock_launched": False,
              "ordinary_screen_handoff": "tool-source/README.md in accepted_attempt",
              "composition_provenance": "not_tested", "r2_attribution": "unresolved"}
    write(root / "summary.json", report)
    with (root / "SHA256SUMS.txt").open("x", encoding="ascii", newline="\n") as hashes:
        for name, value in sorted({"summary.json": digest(root / "summary.json"), **artifacts}.items()):
            hashes.write(f"{value}  {name}\n")
    print(json.dumps({"result": report["result"], "offline_tests": report["offline_tests"],
                      "native_cases": checks["native_cases"], "zip_sha256": digest(zip_path)}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence-root", required=True, type=Path)
    parser.add_argument("--attempt", required=True)
    args = parser.parse_args()
    deliver(args.evidence_root, args.attempt)
