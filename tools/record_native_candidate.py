"""Join immutable build, native UI, fullscreen and visible-series evidence into a portable verification record."""

import argparse
import hashlib
import json
import math
import os
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def load(path):
    return json.loads(path.read_bytes())


def replace(path, data):
    tmp = path.with_suffix(path.suffix + ".new")
    with tmp.open("xb") as f:
        f.write(data)
    os.replace(tmp, path)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def public_native_suite(report, sha):
    """Publish pass/fail evidence; keep local stderr, paths and process diagnostics in QA."""
    if (report.get("passed") is not True or report.get("exe_sha256") != sha
            or not re.fullmatch("[0-9a-f]{64}", report.get("previous_sha256", ""))
            or not report.get("cases")):
        raise ValueError("Incomplete native suite or wrong executable")
    rows = {}
    for name, case in report["cases"].items():
        seconds = case.get("wall_seconds")
        if (not re.fullmatch("[a-z0-9_]+", name) or case.get("passed") is not True
                or type(case.get("exit_code")) is not int or case["exit_code"] != 0
                or case.get("timed_out", False) is not False or case.get("normal_exit", True) is not True
                or type(seconds) not in (int, float) or not math.isfinite(seconds) or seconds < 0):
            raise ValueError(f"Incomplete native case: {name}")
        rows[name] = {k: case[k] for k in ("passed", "exit_code", "wall_seconds")}
    return {"exe_sha256": sha, "previous_sha256": report["previous_sha256"], "passed": True, "cases": rows}


def edge_fullscreen_record(report, sha, source, *, require_shutdown=False):
    """Keep both startup paths distinguishable without publishing HWNDs or local paths."""
    states = [
        ("ready", True),
        ("fullscreen_hidden", False),
        ("ordinary_restored", True),
        ("ordinary_maximized_visible", True),
        ("edge_mode_left", True),
        ("fullscreen_after_unhook", True),
        ("ordinary_after_unhook", True),
    ]
    checks = ("shell_visibility_unchanged", "taskbar_state_unchanged",
              "original_foreground_hwnd_restored", "input_desktop_name_restored")
    if (report["result"] != "PASS" or report["build"]["sha256"] != sha
            or report["startup_mode_source"] != source
            or not all(report[k] is True for k in checks)
            or [r['stage'] for r in report['stages']] != [name for name, _ in states]
            or any(r.get('dock_visible') is not visible for r, (_, visible) in zip(report['stages'], states))):
        raise ValueError(f"Incomplete fullscreen evidence from {source}")
    out = dict(startup_mode_source=source, stages=dict(states), **{k: True for k in checks})
    if require_shutdown:
        worker = report.get('worker_report', {})
        shutdown = report.get('dock_shutdown', {})
        progress = worker.get('progress') or [{}]
        if (report.get('test_desktop_activated') is not True or report.get('isolated_localappdata_removed') is not True
                or report.get('captured_input_desktop_name_stable') is not True or report.get('cleanup_errors')
                or type(report.get('worker_exit_code')) is not int or report['worker_exit_code'] != 0
                or report.get('worker_forced_termination') is not False or worker.get('result') != 'PASS'
                or worker.get('stages') != report['stages'] or progress[-1].get('phase') != 'fixture_unregister_complete'
                or shutdown.get('wm_close_posted') is not True or shutdown.get('normal_exit') is not True
                or shutdown.get('forced') is not False or type(shutdown.get('exit_code')) is not int
                or shutdown['exit_code'] != 0):
            raise ValueError(f'Incomplete fullscreen shutdown or restoration from {source}')
        out.update(worker_exited_normally=True, dock_closed_normally=True, fixture_unregistered=True,
                   isolated_profile_removed=True)
    if source != "--edge-dock":
        if report.get("saved_mode_file_preserved") is not True:
            raise ValueError("Saved startup preference was not preserved")
        out["saved_mode_file_preserved"] = True
    return out


def appearance_record(report, sha, previous):
    materials = {'transparent', 'frosted', 'liquid'}
    previous_cases = {'actual_23_rollback', 'corrupt_rollback_23', 'future_rollback_23'}
    expected = previous_cases | {
        'initial_and_transient_materials', 'edge_context_save', 'restart_edge_saved_material',
        'profile_b_initial_default', 'profile_b_save_independent_material', 'profile_b_restart',
        'return_to_candidate', 'edge_clear_saved_preference', 'edge_clear_restart_default',
        'normal_clear_saved_preference', 'normal_clear_restart_default',
        'corrupt_read_only_current_materials_work', 'corrupt_return_and_restart',
        'future_read_only_current_materials_work', 'future_return_and_restart',
        *(prefix + preset for prefix in ('normal_save_', 'restart_') for preset in materials),
    }
    if (report['status'] != 'PASS' or report['execution_kind'] != 'candidate_black_box'
            or report['exe_sha256'] != sha or report['previous_sha256'] != previous
            or report['exe_version'] != 'HarborDesk Dock 0.6.0-preview.24'
            or report['previous_version'] != 'HarborDesk Dock 0.6.0-preview.23'
            or set(report['checks']) != expected):
        raise ValueError('incomplete native appearance / adjacent rollback evidence')
    states = {}
    for name, row in report['checks'].items():
        role = 'previous' if name in previous_cases else 'candidate'
        obs = row['observations']
        if (row['status'] != 'PASS' or row['executable'] != role or not obs
                or not all(v['material'] in materials and type(v['edge']) is bool for v in obs)):
            raise ValueError('invalid native appearance observations: ' + name)
        states[name] = {'executable': role, 'observations': len(obs), 'passed': True}
    return {'exe_sha256': sha, 'previous_sha256': previous, 'native_cases': states}


def record(build, frozen, cases, shots, measurements, *, oracle=False, native_dir=None,
           fullscreen_saved_report=None, fullscreen_explicit_report=None):
    base = load(build / "qualification.json")
    sha = digest((frozen / "HarborDock.exe").read_bytes())
    version = re.fullmatch(r"HarborDesk Dock 0\.6\.0-preview\.(\d+)", base["version"])
    assert (
        version
        and sha == base["binary_sha256"]
        and base["clean_source_binary_identical"]
    )
    ui = native_dir if native_dir is not None else frozen / 'ui'
    check = public_native_suite(load(ui / "summary.json"), sha)
    suite = {}
    if version[1] == '25':
        from preview25_evidence import summarize
        from qualify_performance import REQUIRED, PREVIOUS_PROOF

        if (cases or set(check['cases']) != REQUIRED
                or check['previous_sha256'] != load(PREVIOUS_PROOF)['binary_sha256']):
            raise ValueError('.25 uses the full native checklist and the released .24 binary')
        delta = summarize(sha, check['previous_sha256'], ui)
        suite = delta['cases']
    elif version[1] == '26':
        from qualify_updates import REQUIRED, PREVIOUS_PROOF
        from qualify_update_channel import evidence as channel_evidence, validate

        old = check['previous_sha256']
        if cases or set(check['cases']) != REQUIRED or old != load(PREVIOUS_PROOF)['binary_sha256']:
            raise ValueError('.26 requires the full 29 cases and the released .25 rollback')
        suite['update_panel'] = validate(load(ui/'update_panel.json'), sha, old)
        suite['update_channel_live'] = channel_evidence(frozen/'live-channel',sha,old)
    elif not cases:
        raise ValueError('specify the native cases to publish for this version')
    for name in cases:
        assert name in check["cases"]
        report = load(ui / f"{name}.json")
        assert report["exe_sha256"] == sha
        suite[name] = appearance_record(report, sha, check['previous_sha256']) if name == 'appearance' else report
    full = load(fullscreen_saved_report or frozen / 'fullscreen.json')
    assert full["result"] == "PASS" and full["build"]["sha256"] == sha
    full_result = {
        k: full[k]
        for k in (
            "shell_visibility_unchanged",
            "taskbar_state_unchanged",
            "original_foreground_hwnd_restored",
            "input_desktop_name_restored",
        )
    }
    assert all(full_result.values())
    full_result["stages"] = {r["stage"]: r["dock_visible"] for r in full["stages"]}
    perf = []
    for measurement in measurements:
        observed = load(frozen / measurement / "summary.json")
        assert observed["exe_sha256"] == sha and observed["complete"]
        assert len(observed["runs"]) == 2 * observed["planned_pairs"]
        perf.append(dict(label=measurement, **observed))
    assert perf and perf[-1]["passed"]
    quiet = None
    if version[1] == '26':
        from preview26_cadence import qualify

        quiet = qualify(frozen, measurements, sha, load(ROOT/'docs/validation/preview-26-desktop-attempts.json'),
                        load(ROOT/'docs/validation/preview-26-quiet.json'))
    elif int(version[1]) >= 23:
        from verify_visible_release import audit_attempt, verify

        if int(version[1]) >= 26:
            for previous_measurement in measurements[:-1]:
                audit_attempt(frozen / previous_measurement, sha)
        verify(frozen / measurements[-1], sha)
    source = perf[-1]["device"]
    evidence = dict(
        distribution="candidate",
        version=base["version"],
        product_source_commit=base["source_commit"],
        binary_sha256=sha,
        rustc=base["rustc"],
        clean_source_binary_identical=True,
        source_archive_sha256=base["source_archive_sha256"],
        workspace_tests=base["workspace_tests"],
        os_tested=dict(
            family="Windows 10",
            build=base["windows_build"],
            architecture="x64",
            resolution=[source["width"], source["height"]],
            attached_displays=source["displays"],
            refresh_hz=source["refresh_hz"],
            system_dpi=source["system_dpi"],
        ),
        native_suite=check,
        cases=suite,
        fullscreen=full_result,
        visible_dock=perf,
        cli_checks=base["cli_checks"],
        field_checks_pending=load(ROOT / "docs/validation/preview-15.json")[
            "field_checks_pending"
        ],
    )
    evidence["screenshot_sha256"] = {}
    if quiet is not None:
        evidence['ordinary_desktop_retest'] = quiet
    if version[1] == '25':
        evidence['native_suite_browser_scope'] = delta['browser_verification']
    if int(version[1]) >= 19:
        explicit = load(fullscreen_explicit_report or frozen / 'fullscreen-explicit.json')
        strict_exit = int(version[1]) >= 26
        evidence["fullscreen_startup_paths"] = {
            "saved_preference": edge_fullscreen_record(full, sha, "saved edge preference, no arguments", require_shutdown=strict_exit),
            "explicit_flag": edge_fullscreen_record(explicit, sha, "--edge-dock", require_shutdown=strict_exit),
        }
    if int(version[1]) >= 20:
        evidence["field_checks_pending"] = ["clean Windows 11 x64 install, launch and removal",
            "physical mixed-DPI / high-refresh displays", "physical sleep and wake",
            "real third-party notification area menu", "Wi-Fi adapter success path",
            "classic Bluetooth adapter success path"]
    if oracle:
        s = load(frozen / "oracle/summary.json")
        assert s["passed"] and s["date_windows"] == s["matched_windows"] >= 1000
        assert (
            s["fields_compared"] == 4 * s["occurrences"]
            and len(s["case_frequencies"]) == 4
        )
        assert (
            digest((frozen / "oracle/export.jsonl").read_bytes()) == s["export_sha256"]
        )
        for key, path in (
            ("oracle_sha256", "tools/series_recurrence_oracle.py"),
            (
                "exporter_sha256",
                "crates/task-series/examples/series_projection_dump.rs",
            ),
        ):
            assert digest((frozen / "source" / path).read_bytes()) == s[key]
        assert load(frozen / "freeze.json")["source_commit"] == base["source_commit"]
        evidence["recurrence_projection_comparison"] = s
    for pair in shots:
        src, dest = pair.split("=", 1)
        assert Path(dest).name == dest and dest.endswith(".png")
        raw = (ui / src).read_bytes()
        assert raw.startswith(b"\x89PNG\r\n\x1a\n")
        evidence["screenshot_sha256"][dest] = digest(raw)
        replace(ROOT / "docs/images" / dest, raw)
    data = (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8")
    assert len(data) < 256 * 1024
    replace(ROOT / "docs/validation" / f"preview-{version[1]}.json", data)
    replace(ROOT / "docs/verification.json", data)
    print(f"{base['version']}: {sha}, {len(data)} verification bytes")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("build", type=Path)
    p.add_argument("frozen", type=Path)
    p.add_argument("--case", action="append", default=[], help='native evidence to publish; .25 selects four fixed contracts')
    p.add_argument("--image", action="append", default=[])
    p.add_argument("--ui-dir", type=Path, help="passing suite for the same EXE pair; leave earlier failed attempts intact")
    p.add_argument('--fullscreen-saved-report', type=Path, help='saved-preference retest with the same EXE; preserves the initial report')
    p.add_argument('--fullscreen-explicit-report', type=Path, help='explicit --edge-dock retest with the same EXE')
    p.add_argument("--measurement", action="append", required=True)
    p.add_argument(
        "--series-oracle",
        action="store_true",
        help="verify the recurrence oracle and exporter against the frozen source",
    )
    a = p.parse_args()
    record(a.build, a.frozen, a.case, a.image, a.measurement, oracle=a.series_oracle, native_dir=a.ui_dir,
           fullscreen_saved_report=a.fullscreen_saved_report, fullscreen_explicit_report=a.fullscreen_explicit_report)
