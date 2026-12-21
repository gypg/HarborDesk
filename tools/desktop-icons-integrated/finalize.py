"""Write the development-only integration receipt from complete real reports.

python -B -X utf8 tools/desktop-icons-integrated/finalize.py --out DIRECTORY
    --native-report DIRECTORY/native-final/result.json --tests-log DIRECTORY/rust-tests-final.log
    --python-log DIRECTORY/python-tests-final.log --probe DIRECTORY/readonly-probe-final.json
The exact .32/.31 native regression is recorded as development evidence, separate from release qualification.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import zipfile

spec = importlib.util.spec_from_file_location("integrated_prepare", Path(__file__).with_name("prepare.py"))
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)


def read(path):
    return json.loads(Path(path).read_text(encoding="utf8"))


def item(path, root):
    path = Path(path).resolve(strict=True)
    return dict(path=path.relative_to(root).as_posix() if path.is_relative_to(root) else str(path),
                sha256=prepare.sha(path), bytes=path.stat().st_size)


def finalize(out, native_report, tests_log, python_log, probe):
    out = Path(out).resolve(strict=True)
    result_path = out / "development.json"
    prepare.require(not result_path.exists(), "receipt_must_be_new")
    report, exported, prepared = read(native_report), read(out / "patch-readback.json"), read(out / "prepared.json")
    baseline = prepared.get("baseline_revision", 30)
    spec = prepare.BASELINES[baseline]
    patch_name = f"desktop-icons-on{baseline}.patch"
    prepare.require(report.get("passed") is True and report.get("run_scope") == f"development_integration_on_{baseline}",
                    "complete_native_development_run_required")
    scenarios = report["scenarios"]
    prepare.require(len(scenarios) == report["required_scenarios"] == 21 and all(v["passed"] for v in scenarios.values()),
                    "required_native_cases_missing")
    prepare.require(report["baseline_sha256"] == spec["exe_sha"] and exported["baseline_source_zip_sha256"] == spec["zip_sha"],
                    "baseline_pairing_changed")
    prepare.require(report.get("script_sha256") == prepare.sha(Path(__file__).with_name("smoke.py")),
                    "native_driver_changed_after_run")
    prepare.require(prepared.get("prepare_script_sha256") == prepare.sha(Path(__file__).with_name("prepare.py")),
                    "preparation_driver_changed_after_run")
    prepare.require(report.get("version") == spec["current_version"] and report.get("baseline_version") == spec["version"],
                    "native_version_pairing_changed")
    for path, key in (("final-bin/HarborDock.exe", "exe_sha256"),
                      ("final-qa-bin/HarborDock.exe", "fixture_exe_sha256"),
                      ("final-qa-bin/desktop-icons-fixture.exe", "module_fixture_exe_sha256")):
        prepare.require(prepare.sha(out / path) == report[key], "native_report_binary_changed:" + path)
    rust_text = Path(tests_log).read_text(encoding="utf-8-sig")
    test_results = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", rust_text)
    prepare.require(test_results and all(int(failed) == 0 for _, failed, _ in test_results), "rust_tests_incomplete")
    rust_passed = sum(int(passed) for passed, _, _ in test_results)
    prepare.require(rust_passed >= 80 and "registration_tests::only_exact_owned" in rust_text,
                    "final_registration_and_adjacent_tests_required")
    py_text = Path(python_log).read_text(encoding="utf-8-sig")
    py_count = re.search(r"Ran (\d+) tests", py_text)
    prepare.require(py_count and int(py_count[1]) >= 10 and "\nOK" in py_text and "FAILED" not in py_text, "python_tests_incomplete")
    probe_report = read(probe)
    prepare.require(probe_report.get("completed") is True and probe_report.get("real_shell_writes") == 0,
                    "read_only_probe_incomplete")
    prepare.require(probe_report.get("binary_unchanged") is True and probe_report.get("foreground_unchanged") is True
                    and probe_report.get("input_desktop_unchanged") is True, "read_only_probe_changed_environment")
    prepare.require(probe_report["exe_sha256"] == prepare.sha(out / "final-bin/desktop-icons-manager.exe"),
                    "probe_binary_mismatch")
    prepare.require(prepare.sha(prepared["baseline_exe"]) == spec["exe_sha"]
                    and prepare.sha(prepared["baseline_source_zip"]) == spec["zip_sha"], "protected_baseline_changed")
    prepare.require(exported["patch_all_bytes_match"] is True and exported["unrelated_baseline_files_unchanged"] is True,
                    "minimal_patch_not_verified")
    # Bind every original baseline byte and every product overlay byte again.
    selected = {value["path"]: value["after_sha256"] for value in exported["files"]}
    count = 0
    with zipfile.ZipFile(prepared["baseline_source_zip"]) as archive:
        for entry in archive.infolist():
            if entry.is_dir() or not entry.filename.startswith("HarborDesk/"):
                continue
            name = entry.filename[len("HarborDesk/"):]
            expected = selected.get(name, hashlib.sha256(archive.read(entry)).hexdigest())
            prepare.require(prepare.sha(out / "source" / name) == expected, "staged_source_changed:" + name)
            count += 1
    for name, expected in selected.items():
        prepare.require(prepare.sha(out / "source" / name) == expected, "overlay_source_changed:" + name)
    prepare.require(prepare.sha(out / patch_name) == exported["patch_sha256"]
                    and prepare.sha(out / "desktop-icons-integrated-source.zip") == exported["source_zip_sha256"],
                    "export_changed")
    helpers = [item(p, out) for p in sorted((out / "qa-support").rglob("*.py"))]
    tools = [dict(path="tools/desktop-icons-integrated/" + p.name, sha256=prepare.sha(p))
             for p in sorted(Path(__file__).parent.iterdir()) if p.is_file()]
    old_runs = []
    for previous in sorted(out.glob("native-*/result.json")):
        if previous.resolve() == Path(native_report).resolve():
            continue
        value = read(previous)
        old_runs.append(dict(**item(previous, out), passed=value.get("passed"),
                             cases_passed=sum(v.get("passed") is True for v in value.get("scenarios", {}).values()),
                             cases_total=len(value.get("scenarios", {}))))
    receipt = dict(schema_version=1, frozen_local=dt.datetime.now().astimezone().isoformat(),
                   kind=f"development_integration_on_{baseline}", released=False, publication_qualification=False,
                   status="REQUIRED_NATIVE_PASS_OPTIONAL_ACCESSIBILITY_PARTIAL"
                          if report["optional_accessibility"].get("status") == "partial" else "REQUIRED_NATIVE_PASS",
                   version=report.get("version", spec["current_version"]), baseline_version=spec["version"],
                   baseline_exe_sha256=spec["exe_sha"], baseline_source_zip_sha256=spec["zip_sha"],
                   module_source_zip_sha256=prepared["module_source_zip_sha256"], prepared=item(out / "prepared.json", out),
                   binary=item(out / "final-bin/HarborDock.exe", out),
                   fixture_binary=item(out / "final-qa-bin/HarborDock.exe", out),
                   module_fixture_binary=item(out / "final-qa-bin/desktop-icons-fixture.exe", out),
                   entry=dict(native_panel_command=175, reserved_island_command=174,
                              cli=["--desktop-icons", "--desktop-icons-check"], window_class="HarborDesk.DesktopIcons.v1",
                              profile="%LOCALAPPDATA%/HarborDesk/DesktopIcons", controls=list(range(0x5701, 0x5708))),
                   native=dict(**item(native_report, out), passed=len(scenarios), total=len(scenarios),
                               optional_accessibility=report["optional_accessibility"],
                               menu_activation=report["menu_activation_evidence"], physical_mouse_input=report["physical_mouse_input"]),
                   rust_tests=dict(**item(tests_log, out), passed=rust_passed,
                                   ignored=sum(int(ignored) for _, _, ignored in test_results)),
                   python_tests=dict(**item(python_log, out), passed=int(py_count[1])),
                   real_shell_probe=dict(**item(probe, out), available=probe_report.get("capability_available"), writes=0),
                   shell_mutation_evidence="explicit_injected_memory_and_file_shell_only",
                   real_mutation_recovery="pending_dedicated_test_account",
                   adjacent_32_31="passed_same_frozen31_exe" if baseline == 31 else "historical30_only",
                   patch=item(out / patch_name, out), source_zip=item(out / "desktop-icons-integrated-source.zip", out),
                   patch_readback=item(out / "patch-readback.json", out), baseline_files_rechecked=count,
                   references=item(out / "references-integration.json", out),
                   changed_existing=exported["modified_existing"], music_spectrum_source_unchanged=True,
                   activity_island_source_unchanged=exported["activity_island_crate_bytes_unchanged"],
                   all_required_jobs_empty=all(v.get("owned_job_empty") is True for v in scenarios.values()),
                   all_required_windows_closed=all(v.get("windows_closed") is True for v in scenarios.values()),
                   foreground_unchanged=report["foreground_unchanged"], protected_binaries_unchanged=report["binaries_unchanged"],
                   initial_failed_reports_preserved=old_runs, support=helpers, worktree_writes=tools)
    result_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf8")
    sums = []
    for name in ("development.json", patch_name, "desktop-icons-integrated-source.zip",
                 "patch-readback.json", "final-bin/HarborDock.exe", "final-bin/desktop-icons-manager.exe",
                 "final-qa-bin/HarborDock.exe", "final-qa-bin/desktop-icons-fixture.exe"):
        sums.append(f"{prepare.sha(out / name)}  {name}\n")
    (out / "SHA256SUMS.txt").write_text("".join(sums), encoding="ascii")
    return receipt


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("out", "native-report", "tests-log", "python-log", "probe"):
        parser.add_argument("--" + key, required=True, type=Path)
    args = parser.parse_args()
    print(json.dumps(finalize(args.out, args.native_report, args.tests_log, args.python_log, args.probe), ensure_ascii=False, indent=2))
