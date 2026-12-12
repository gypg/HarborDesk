"""Seal the exact HarborDock .43 unified-settings delivery and raw QA evidence."""
import argparse
import json
from pathlib import Path
import re
import zipfile
from config import *
import package
from rebuild_source import top_level_counts
from owned_controls import session_ok


def load(path):
    return json.loads(Path(path).read_bytes())


def add_evidence(path, evidence):
    path = Path(path)
    if path.is_file():
        evidence[str(path.resolve())] = dict(sha256=sha(path), bytes=path.stat().st_size)


def collect_external_qa(qa_root):
    evidence = {}
    for path in qa_root.rglob("*"):
        if not path.is_file():
            continue
        relative = path.relative_to(qa_root)
        # s1 contains the source-only extraction; its 979 product files are pinned
        # by input-baseline.json and source.json, not process receipts.
        if "HarborDesk" in relative.parts:
            continue
        add_evidence(path, evidence)
    return evidence


def validate_public42_readback(readback_root):
    readback_root = Path(readback_root).resolve(strict=True)
    receipt_path = readback_root / "public-receipt.json"
    registration_path = readback_root / "registration.json"
    downloads_path = readback_root / "downloads.json"
    receipt = load(receipt_path)
    registration = load(registration_path)
    downloads = load(downloads_path)
    expected_commit = "6cfdb936566ddb0e1e8fc355762c598a27b50e4b"
    rows = receipt.get("downloads")
    need(receipt.get("passed") and receipt.get("anonymous")
         and receipt.get("commit") == expected_commit
         and receipt.get("version") == "HarborDesk Dock 0.6.0-preview.42"
         and receipt.get("downloaded_blobs") == 66
         and isinstance(rows, list) and len(rows) == 66,
         "public42_readback_identity_or_count")
    need(registration.get("commit") == expected_commit and registration.get("anonymous")
         and set(registration.get("files", [])) == {row["path"] for row in rows}
         and isinstance(downloads, list) and len(downloads) == len(rows),
         "public42_registration_or_download_manifest_mismatch")
    manifest_rows = {row["path"]: row for row in downloads}
    need(len(manifest_rows) == len(downloads), "public42_duplicate_download_manifest_path")
    for row in rows:
        relative = Path(row["path"])
        need(not relative.is_absolute() and ".." not in relative.parts,
             "public42_download_path_escape:" + row["path"])
        need(row.get("fixed_git_blob_equal") is True
             and all(attempt.get("passed") is True for attempt in row.get("attempts", [])),
             "public42_fixed_commit_download_failed:" + row["path"])
        downloaded = readback_root / "downloaded" / relative
        need(downloaded.is_file() and downloaded.stat().st_size == row["bytes"]
             and sha(downloaded) == row["sha256"],
             "public42_downloaded_bytes_mismatch:" + row["path"])
        manifest_row = manifest_rows.get(row["path"])
        need(manifest_row is not None and manifest_row.get("sha256") == row["sha256"]
             and manifest_row.get("bytes") == row["bytes"],
             "public42_download_manifest_row_mismatch:" + row["path"])
    return dict(passed=True, version=receipt["version"], commit=expected_commit,
                anonymous=True, downloaded_blobs=len(rows), fixed_git_blob_equal=len(rows),
                registration=str(registration_path),
                registration_sha256=sha(registration_path),
                downloads=str(downloads_path), downloads_sha256=sha(downloads_path),
                public_receipt=str(receipt_path), public_receipt_sha256=sha(receipt_path),
                source_only_log=str(readback_root / "source-only.log"))


def stage(path):
    value = load(path)
    need(value["passed"] and value["natural_exit"] and value["exit_code"] == 0
         and value["job_active_before_close"] == 0 and not value["forced_cleanup"]
         and value["frozen_product_bytes_preserved"] and session_ok(value["native"]),
         "stage_not_naturally_passed:" + str(path))
    return value


def add_product_receipts(product_dir, product, expected_tree, expected_files, evidence):
    need(product["passed"] and product["source_preserved"]
         and product["tree"] == expected_tree and product["files"] == expected_files,
         "cumulative_product_identity_mismatch:" + str(product_dir))
    need(all(row.get("passed") for row in product["stages"].values()),
         "cumulative_product_stage_failed:" + str(product_dir))
    for name, summary in product["stages"].items():
        receipt_path = product_dir / summary["receipt"]
        need(sha(receipt_path) == summary["receipt_sha256"], "cumulative_stage_receipt_hash:" + name)
        receipt = load(receipt_path)
        execution = receipt.get("execution", {})
        need(receipt.get("passed") and summary.get("natural_exit")
             and summary.get("input_desktop_unchanged")
             and execution.get("natural_exit") and execution.get("input_desktop_unchanged")
             and execution.get("exit_code") == 0 and execution.get("job_empty_after_cleanup")
             and not execution.get("cleanup_errors"), "cumulative_stage_lifecycle:" + name)
        need(receipt.get("tested_tree") == expected_tree and receipt.get("tested_tree_preserved"),
             "cumulative_stage_tree:" + name)
        for log_name, expected_hash in receipt.get("logs", {}).items():
            log_path = receipt_path.parent / log_name
            need(sha(log_path) == expected_hash, "cumulative_raw_log_hash:" + name + ":" + log_name)
            add_evidence(log_path, evidence)
        add_evidence(receipt_path, evidence)
        if name in ("workspace", "doctests", "performance", "settings", "widget-style"):
            counts = summary["counts"]
            raw = (receipt_path.parent / "stdout.log").read_text("utf-8")
            targets, actual = top_level_counts(raw)
            need(targets == summary["targets"] and actual == (
                counts["passed"], counts["failed"], counts["ignored"],
                counts["measured"], counts["filtered_out"]), "cumulative_raw_test_count:" + name)
        if name == "settings-native":
            raw = (receipt_path.parent / "stdout.log").read_text("utf-8-sig")
            need("PASS settings43: 13 native cases" in raw, "settings_native_receipt_summary_missing")
        if name in ("clock-check", "performance-check", "calendar-check", "capture-check",
                    "countdown-check", "taskbar-check", "organizer-model"):
            need("PASS" in (receipt_path.parent / "stdout.log").read_text("utf-8-sig")
                 or name == "organizer-model", "product_check_raw_output_missing:" + name)
    return product


def record(a):
    qa = Q / "d43"
    out = a.new_output.resolve()
    need(out.is_relative_to(qa) and not out.exists(), "fresh_owned_delivery_output_required")
    public42_readback_root = Q / "public42-readback-2"
    public42_readback = validate_public42_readback(public42_readback_root)
    for name in ("pair", "package", "package_stage", "ps51_stage", "ps7_stage", "gui", "gui_stage",
                 "tests", "source_only_stage", "source_only"):
        path = getattr(a, name).resolve(strict=True)
        need(path.is_relative_to(qa), "stage_outside_owned_QA:" + name)
        setattr(a, name, path)

    baseline_path = HERE / "input-baseline.json"
    baseline = load(baseline_path)
    base = baseline["source_hashes"]
    need(len(base) == 979 and tree_digest(base) == TREE, "frozen_base_manifest_mismatch")
    base_root = Q / "product43-1/source"
    product_source = inventory(base_root)
    need(product_source == base, "frozen_source_changed")
    current = inventory(ROOT)
    need(all(current.get(path) == value for path, value in base.items()), "private_copy_changed_frozen_base")
    retained = {"tools/preview43/" + name: value for name, value in baseline["preserved_preview43"].items()}
    need(all(current.get(path) == value for path, value in retained.items()), "preserved_input_tool_changed")
    changed = {path: value for path, value in current.items()
               if path not in retained and base.get(path) != value}
    need(changed and all(path.startswith("tools/preview43/") or path == "docs/preview-43.md"
                         for path in changed), "delivery_whitelist_violation")
    need(not any(path.endswith((".pyc", ".tmp")) or "/__pycache__/" in path for path in changed),
         "unexpected_generated_source")
    required = {"config.py", "pair.py", "package.py", "owned_controls.py", "verify_gui.py",
                "test_package.py", "rebuild_source.py", "record_delivery.py", "README.md",
                "reference-audit.json", "Start-Trial.template.ps1", "run_stage.py"}
    need(all("tools/preview43/" + name in changed for name in required), "required_delivery_source_missing")
    for row in load(HERE / "support/provenance.json"):
        need(current.get(row["path"]) == row["new_sha256"], "vendored_support_provenance_changed")

    evidence = {}
    product_dir = Q / "product43-1"
    product = add_product_receipts(product_dir, load(product_dir / "verified.json"), TREE, 979, evidence)
    need(sha(product_dir / "HarborDock.exe") == product["exe_sha256"] == NEW_SHA,
         "frozen_preview43_executable_changed")
    add_evidence(product_dir / "HarborDock.exe", evidence)
    add_evidence(product_dir / "verified.json", evidence)
    old_dir = Q / "product42-1"
    old_product = add_product_receipts(old_dir, load(old_dir / "verified.json"),
                                       "9f838b086313ea895d6873c4908a801f24642c83850f7bbc72adee3e4f28d8ff",
                                       964, evidence)
    need(sha(old_dir / "HarborDock.exe") == old_product["exe_sha256"] == OLD_SHA,
         "frozen_preview42_rollback_executable_changed")
    need(old_product["stages"]["workspace"]["counts"]["passed"] == 1187
         and old_product["stages"]["workspace"]["targets"] == 101,
         "preview42_rollback_baseline_mismatch")
    add_evidence(old_dir / "HarborDock.exe", evidence)
    add_evidence(old_dir / "verified.json", evidence)

    upstream = {}
    expected_cumulative = {
        "workspace": (1219, 102, 5),
        "doctests": (3, 57, 0),
        "settings": (56, 3, 1),
        "widget-style": (128, 8, 0),
        "performance": (21, 2, 0),
    }
    for name, (passed, targets, ignored) in expected_cumulative.items():
        summary = product["stages"][name]
        counts = summary["counts"]
        need((counts["passed"], summary["targets"], counts["ignored"]) == (passed, targets, ignored)
             and counts["failed"] == 0, "frozen_cumulative_count_mismatch:" + name)
        upstream[name] = dict(passed=passed, failed=0, targets=targets, ignored=ignored,
                              receipt=str(product_dir / summary["receipt"]),
                              sha256=summary["receipt_sha256"], reused_verified_frozen_input=True)
    settings_native = load(product_dir / product["stages"]["settings-native"]["receipt"])
    settings_stdout = (product_dir / product["stages"]["settings-native"]["receipt"]
                       ).parent / "stdout.log"
    settings_stage_dir = settings_stdout.parent
    settings_proof_path = settings_stage_dir / "settings-product-verified.json"
    settings_detail_stdout = settings_stage_dir / "settings-product.stdout.log"
    settings_detail_stderr = settings_stage_dir / "settings-product.stderr.log"
    settings_proof = load(settings_proof_path)
    settings_cases = settings_proof.get("native_cases", [])
    settings_lifecycle = settings_proof.get("native_lifecycle", {})
    settings_native_summary = product["stages"]["settings-native"]
    need(settings_native["passed"] and settings_native_summary["natural_exit"]
         and settings_native_summary["input_desktop_unchanged"]
         and settings_native["execution"]["exit_code"] == 0
         and settings_native["execution"]["natural_exit"]
         and settings_native["execution"]["input_desktop_unchanged"]
         and settings_native["execution"]["job_empty_after_cleanup"],
         "settings_native_stage_failed")
    need(settings_stdout.read_text("utf-8-sig").strip()
         == "PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit"
         and settings_proof.get("passed")
         and settings_proof.get("kind") == "actual_cumulative_settings43_product_native_cases"
         and settings_proof.get("product_sha256") == NEW_SHA
         and settings_proof.get("exit_code") == 0
         and len(settings_cases) == 13
         and {row.get("native_case") for row in settings_cases} == SETTINGS_CASES
         and all(row.get("status") == "PASS" for row in settings_cases)
         and all(settings_lifecycle.get(key) is True for key in (
             "private_desktop_closed", "original_thread_desktop_restored",
             "foreground_unchanged", "temporary_profile_removed"))
         and settings_lifecycle.get("real_run_written") is False,
         "settings_native_detailed_proof_failed")
    settings_cleanup = next(row for row in settings_cases if row["native_case"] == "qa_key_cleanup")
    need(settings_cleanup.get("temporary_hkcu") is True
         and settings_cleanup.get("neighbor_preserved") is True
         and settings_cleanup.get("real_run_written") is False
         and settings_cleanup.get("key", "").startswith("Software\\HarborDesk.Settings43QA-"),
         "settings_native_HKCU_guard_failed")
    need(sha(settings_detail_stdout) == settings_proof.get("stdout_sha256")
         and sha(settings_detail_stderr) == settings_proof.get("stderr_sha256"),
         "settings_native_detailed_log_hash_failed")
    for path in (settings_proof_path, settings_detail_stdout, settings_detail_stderr):
        add_evidence(path, evidence)
    native_settings_summary = dict(passed=True, native_cases=13,
                                   receipt=str(settings_stage_dir / "receipt.json"),
                                   sha256=product["stages"]["settings-native"]["receipt_sha256"],
                                   detail_proof=str(settings_proof_path),
                                   detail_proof_sha256=sha(settings_proof_path),
                                   detailed_stdout_sha256=sha(settings_detail_stdout),
                                   detailed_stderr_sha256=sha(settings_detail_stderr))

    pair = load(a.pair / "public-receipt.json")
    pair_raw = load(a.pair / "receipt.json")
    expected_scenarios = {"empty": 7, "persisted": 8, "legacy": 8, "future": 8, "corrupt": 8}
    need(pair["passed"] and pair_raw["passed"] and pair["sequence"] == [42, 43, 42, 43]
         and pair["completed_roundtrips"] == len(expected_scenarios)
         and {case["name"]: case["protected_files"] for case in pair_raw["scenarios"]} == expected_scenarios
         and pair["protected_files"] == sum(expected_scenarios.values()) == 39
         and pair["total_processes"] == pair["natural_exit0"] == 44
         and pair["forced_cleanup_sessions"] == 0 and pair["all_jobs_empty"]
         and pair["all_handles_released"] and pair["binary_preserved"]
         and pair["settings43_native_contract_cases"] == 13, "five_real_settings_roundtrips_required")
    pair_sessions = [pair_raw["identity"], *(visit["native"]
                     for case in pair_raw["scenarios"] for visit in case["visits"])]
    need(all(session_ok(session) for session in pair_sessions), "pair_native_cleanup_failed")
    need(all(case["passed"] and len(case["visits"]) == 4 for case in pair_raw["scenarios"]),
         "pair_scenario_or_visit_missing")

    package_stage = stage(a.package_stage / "receipt.json")
    packaged = load(a.package / "package.json")
    trial = a.package / "HarborDock-preview43-42-trial.zip"
    source = a.package / "HarborDock-preview43-development-source.zip"
    need(packaged["passed"] and packaged["source"]["kind"] == package.SOURCE_ARCHIVE_KIND
         and packaged["source"]["files"] == 979 and packaged["source"]["tree"] == TREE
         and sha(trial) == packaged["trial"]["sha256"]
         and trial.stat().st_size == packaged["trial"]["bytes"], "trial_archive_changed")
    need(sha(source) == packaged["source"]["zip_sha256"]
         and source.stat().st_size == packaged["source"]["zip_bytes"], "source_archive_changed")
    expected_trial = package.members(product_dir, old_dir / "HarborDock.exe")
    with zipfile.ZipFile(trial) as archive:
        need(len(archive.namelist()) == len(set(archive.namelist())) == len(expected_trial) == 49
             and set(archive.namelist()) == set(expected_trial)
             and all(archive.read(path) == data for path, data in expected_trial.items())
             and archive.testzip() is None, "trial_archive_membership_or_bytes")
    with zipfile.ZipFile(source) as archive:
        source_files = {path.removeprefix("HarborDesk/"): digest(archive.read(path))
                        for path in archive.namelist()}
        need(len(archive.namelist()) == len(source_files) == 979 and source_files == base
             and all(path.startswith("HarborDesk/") for path in archive.namelist()),
             "complete_source_archive_changed")
        need(archive.testzip() is None, "source_archive_crc_failed")

    build_receipt = stage(a.package_stage / "receipt.json")
    host_rows = []
    coverage = package.coverage_counts()
    for label, stage_path, proof_path, major in (
        ("PS51", a.ps51_stage, a.package / "v5/verified.json", 5),
        ("PS7", a.ps7_stage, a.package / "v7/verified.json", 7),
    ):
        stage(stage_path / "receipt.json")
        proof = load(proof_path)
        need(proof["passed"] and proof["zip_sha256"] == sha(trial)
             and proof["direct_checks"] == coverage["direct"]
             and proof["cmd_checks"] == coverage["cmd"]
             and proof["tamper_rejections"] == coverage["tamper_rejections"]
             and proof["process_count"] == coverage["processes"], "two_host_package_coverage:" + label)
        need(len(proof["hosts"]) == 1, "host_stage_must_be_independent:" + label)
        row = proof["hosts"][0]
        processes = row["native"]["processes"]
        positive_count = 1 + coverage["direct"] + coverage["cmd"]
        need(row["host"] == label and row["actual_host_identity"]["major"] == major
             and len(row["direct_checks"]) == coverage["direct"]
             and len(row["cmd_checks"]) == coverage["cmd"]
             and len(row["tamper_rejections"]) == coverage["tamper_rejections"]
             and len(processes) == coverage["processes"]
             and all(p["natural_exit"] and p["exit_code"] == 0 for p in processes[:positive_count])
             and all(p["natural_exit"] and p["exit_code"] == 1 for p in processes[positive_count:])
              and row["all_package_bytes_preserved"]
             and session_ok(row["native"]), "host_receipt_lifecycle_or_counts:" + label)
        host_rows.append(dict(host=label, actual_host_identity=row["actual_host_identity"],
                              direct_checks=len(row["direct_checks"]), cmd_checks=len(row["cmd_checks"]),
                              tamper_rejections=len(row["tamper_rejections"]), process_count=len(processes),
                              natural_exit0=positive_count, natural_expected_exit1=coverage["tamper_rejections"],
                              job_active_before_close=0, forced_cleanup=False,
                              verification_receipt=str(proof_path)))

    gui_stage = stage(a.gui_stage / "receipt.json")
    gui = load(a.gui / "verified.json")
    need(gui["passed"] and gui["zip_sha256"] == sha(trial)
         and gui["launches_passed"] == gui["actual_extractions"] == gui["actual_parent_chains"] == 4
         and gui["natural_exit0"] == 16 and gui["all_jobs_empty"]
         and gui["all_package_bytes_preserved"] and gui["unique_extraction_roots"]
         and gui["unique_qa_profiles"], "four_independent_extracted_CMD_GUIs_required")
    need(len({row["extraction_root"] for row in gui["launches"]}) == 4
         and len({row["qa_profile"] for row in gui["launches"]}) == 4,
         "GUI_extraction_or_profile_reused")
    for row in gui["launches"]:
        processes = row["native"]["processes"]
        need(row["extracted_members"] == 49 and row["extraction_zip_sha256"] == sha(trial)
             and row["system_cmd_and_selected_host_lineage"] and row["all_four_processes_natural_exit0"]
             and len(processes) == 4
             and all(p["natural_exit"] and p["exit_code"] == 0 for p in processes)
             and row["all_package_bytes_preserved"] and session_ok(row["native"]),
             "GUI_lineage_or_cleanup_failed:" + row["cmd"])
        package.preserved_members(Path(row["extraction_root"]), expected_trial)

    test_stage = stage(a.tests / "receipt.json")
    test_log = (a.tests / "n/process-01.stderr.log").read_text("utf-8-sig")
    match = re.search(r"Ran (\d+) tests? in [\d.]+s\s+OK\s*$", test_log)
    test_rows = re.findall(r"^test_.* \.\.\. ok$", test_log, re.M)
    need(match and int(match.group(1)) == len(test_rows) == 20, "actual_Python_20_tests_required")

    source_stage = stage(a.source_only_stage / "receipt.json")
    extracted = load(a.source_only / "source.json")
    extracted_root = a.source_only / "HarborDesk"
    need(extracted["passed"] and extracted["mode"] == "source-only"
         and extracted["files"] == 979 and extracted["tree_sha256"] == TREE
         and extracted["zip_sha256"] == sha(source) and not extracted["cargo_executed"]
         and inventory(extracted_root) == base, "actual_source_only_identity_failed")
    rebuild = a.package / "rebuild-preview43.py"
    need(sha(rebuild) == sha(HERE / "rebuild_source.py")
          and sha(Path(source_stage["command"][2])) == sha(rebuild),
         "executed_standalone_rebuild_identity_failed")

    out.mkdir()
    whitelist_files = [dict(path=path, base_sha256=base.get(path), new_sha256=value,
                            bytes=(ROOT / path).stat().st_size,
                            base_absolute_path=str(base_root / path) if path in base else None,
                            new_absolute_path=str(ROOT / path))
                       for path, value in sorted(changed.items())]
    whitelist = dict(schema=1, passed=True, base_root=str(base_root), base_files=len(base),
                     base_tree=TREE, new_root=str(ROOT), changed_files=len(changed),
                     deleted_files=[], files=whitelist_files,
                     preserved_mainline_tools=retained, integration_excludes=list(retained))
    write_json(out / "whitelist.json", whitelist)
    hashes = dict(schema=1, base_root=str(base_root), new_root=str(ROOT), base_tree=TREE,
                  files=dict(sorted(changed.items())), preserved_mainline_tools=retained,
                  digest=tree_digest(changed))
    write_json(out / "source_hashes.json", hashes)
    integration = out / "HarborDock-preview43-delivery-tools.zip"
    package.write_zip({path: (ROOT / path).read_bytes() for path in changed}, integration)
    with zipfile.ZipFile(integration) as archive:
        need(len(archive.namelist()) == len(changed)
             and {path: digest(archive.read(path)) for path in archive.namelist()} == changed
             and archive.testzip() is None, "integration_ZIP_verification_failed")

    evidence.update(collect_external_qa(qa))
    evidence.update(collect_external_qa(public42_readback_root))
    add_evidence(product_dir / "verified.json", evidence)
    add_evidence(old_dir / "verified.json", evidence)
    add_evidence(product_dir / "source.json", evidence)
    add_evidence(baseline_path, evidence)
    for path in (out / "whitelist.json", out / "source_hashes.json", a.package / "package.json",
                 a.package / "source-archive.json", a.source_only / "source.json", rebuild,
                 trial, source, integration):
        add_evidence(path, evidence)
    failed_attempts = []
    for attempt in sorted(qa.iterdir()):
        if attempt.is_dir() and any(attempt.rglob("failure.local.txt")):
            failed_attempts.append(attempt.name)
    write_json(out / "raw-evidence-hashes.json",
               dict(schema=1, files=dict(sorted(evidence.items())), files_count=len(evidence),
                    external_qa_root=str(qa), included_failed_attempts=failed_attempts,
                    excluded_product_source_copy=True))

    artifacts = {}
    for label, path in (("trial_zip", trial), ("source_zip", source),
                        ("integration_zip", integration), ("standalone_rebuild", rebuild)):
        artifacts[label] = dict(path=str(path), bytes=path.stat().st_size, sha256=sha(path))
    result = dict(schema=1, kind="unified_settings_preview43_cumulative_delivery", passed=True,
                  base_root=str(base_root), new_root=str(ROOT), changed_files=len(changed),
                  whitelist=str(out / "whitelist.json"), whitelist_sha256=sha(out / "whitelist.json"),
                  source_hashes=str(out / "source_hashes.json"), source_hashes_sha256=sha(out / "source_hashes.json"),
                  raw_evidence_hashes=str(out / "raw-evidence-hashes.json"),
                  raw_evidence_sha256=sha(out / "raw-evidence-hashes.json"),
                  frozen_source=dict(path=str(base_root), files=979, tree=TREE,
                                     product_exe=str(product_dir / "HarborDock.exe"), sha256=NEW_SHA,
                                     verified_json=str(product_dir / "verified.json"),
                                     verified_sha256=sha(product_dir / "verified.json")),
                  rollback42=dict(path=str(old_dir / "HarborDock.exe"), sha256=OLD_SHA,
                                  verified_json=str(old_dir / "verified.json"),
                                  verified_sha256=sha(old_dir / "verified.json")),
                  mainline_cumulative=upstream, settings_native=native_settings_summary,
                  actual_pair=dict(sequence=pair["sequence"], scenarios=len(pair_raw["scenarios"]),
                                   roundtrips=pair["completed_roundtrips"], protected_files=pair["protected_files"],
                                   processes=pair["total_processes"], natural_exit0=pair["natural_exit0"],
                                   independent_desktop_sessions=pair["desktop_sessions"],
                                   forced_cleanup=pair["forced_cleanup_sessions"], all_jobs_empty=pair["all_jobs_empty"],
                                   all_handles_released=pair["all_handles_released"], settings_native_cases=13,
                                   reused_verified_attempt=str(a.pair)),
                  package=dict(hosts=host_rows, direct_checks=sum(r["direct_checks"] for r in host_rows),
                               cmd_checks=sum(r["cmd_checks"] for r in host_rows),
                               tamper_rejections=sum(r["tamper_rejections"] for r in host_rows),
                               natural_exit0=sum(r["natural_exit0"] for r in host_rows),
                               natural_expected_exit1=sum(r["natural_expected_exit1"] for r in host_rows),
                               processes=sum(r["process_count"] for r in host_rows),
                               all_jobs_empty=True, expected_negative_exit_code=1),
                  actual_extracted_CMD_GUI=dict(extractions=gui["actual_extractions"],
                               verified_parent_chains=gui["actual_parent_chains"], natural_exit0=gui["natural_exit0"],
                               unique_roots=gui["unique_extraction_roots"], unique_profiles=gui["unique_qa_profiles"],
                               all_jobs_empty=gui["all_jobs_empty"], global_input_used=False),
                  Python_unittest=dict(passed=int(match.group(1)), failed=0, natural_exit=test_stage["natural_exit"],
                                       exit_code=test_stage["exit_code"]),
                  source_only=dict(passed=True, files=979, tree=TREE, standalone_script_executed=True,
                                   cargo_executed=False, stage_receipt=str(a.source_only_stage / "receipt.json")),
                  artifacts=artifacts, all_success_jobs_empty=True, forced_cleanup_on_pass=0,
                  release_qualification=False,
                  pending_qualifications=product["pending_qualifications"],
                  functional_parity_remaining=product["functional_parity_remaining"],
                  overall_goal="active; not complete", public_draft=str(ROOT / "docs/preview-43.md"),
                  preserved_failed_attempts=failed_attempts,
                  retained_attempt_directories=[path.name for path in sorted(qa.iterdir()) if path.is_dir()],
                  product_package_stage=dict(passed=build_receipt["passed"], receipt=str(a.package_stage / "receipt.json"),
                                             package_manifest=str(a.package / "package.json"),
                                             source_archive_kind=packaged["source"]["kind"]),
                  public42_readback=public42_readback)
    write_json(out / "worker-verified.json", result)
    need(all(sha(ROOT / path) == value for path, value in changed.items()), "source_changed_during_seal")
    print(json.dumps(dict(passed=True, output=str(out), changed_files=len(changed),
                          source_digest=hashes["digest"], artifacts=artifacts,
                          evidence_files=len(evidence), failed_attempts=failed_attempts),
                     ensure_ascii=False), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("pair", "package", "package_stage", "ps51_stage", "ps7_stage", "gui",
                 "gui_stage", "tests", "source_only_stage", "source_only", "new_output"):
        parser.add_argument(name, type=Path)
    record(parser.parse_args())
