"""Read-only source audit and hash-pinned .46 delivery using final .39-2 inputs."""
from __future__ import annotations
import hashlib
import json
import os
from pathlib import Path
import tomllib
import zipfile
import run_qa

QA = Path(__file__).resolve().parent
ROOT = QA.parent.parent
PROJECT = Path(r"F:\project\codex\rust桌面美化")
FROZEN = PROJECT / "GitHub/qa-next/resume-ci34-24cdbac3"
BASE = FROZEN / "product39-1/source"  # Actual original private-copy input.
FINAL39 = FROZEN / "product39-2"
FINAL39_TREE = "d56f4076e35d3723de556ceb07e9626055ca48524a044312c802245cb0d115cb"
PREFIXES = ("crates/update-catalog/", "crates/update-panel/", "crates/update-installer/", "tools/update46-qa/")
PAYLOAD_STAGES = ("actual-install", "transfer", "helper")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(name, value):
    path = QA / name
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    temp.replace(path)


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def inventory(root):
    result = {}
    for folder, dirs, files in os.walk(root):
        dirs[:] = [d for d in dirs if d not in ("target", ".git", "__pycache__") and Path(folder, d) != root / "tools/update46-qa"]
        for name in files:
            path = Path(folder, name)
            result[path.relative_to(root).as_posix()] = sha(path)
    return result


def tree_digest(files):
    # Same serialization as mainline tools/ci34-replay/replay.py:40.
    return hashlib.sha256(json.dumps(sorted(files.items()), ensure_ascii=False, separators=(",", ":")).encode("utf-8")).hexdigest()


def last_json(path):
    return next(json.loads(line) for line in reversed(path.read_text(encoding="utf-8").splitlines()) if line.startswith("{"))


def plain(path):
    text = str(path)
    return Path(text[4:] if text.startswith("\\\\?\\") else text).resolve()


def file_evidence(path):
    return {"path": str(path), "sha256": sha(path), "bytes": path.stat().st_size}


def main():
    base, current = inventory(BASE), inventory(ROOT)
    final_base = inventory(FINAL39 / "source")
    require(len(base) == len(final_base) == 920, "frozen source file count differs from 920")
    require(tree_digest(final_base) == load(FINAL39 / "verified.json")["tree"] == FINAL39_TREE, "final .39-2 source tree identity mismatch")
    require(sha(FINAL39 / "HarborDock.exe") == load(FINAL39 / "verified.json")["exe_sha256"] == run_qa.FINAL39_SHA256, "final .39-2 EXE identity mismatch")
    extra = load(QA / "extra-baseline43.json")
    extra_map = {r["path"]: r["new_sha256"] for r in extra["files"]}
    require(len(extra_map) == 8, "expected eight additional frozen preferences files")
    for path, digest in extra_map.items():
        require(current.get(path) == digest, "extra baseline changed: " + path)
        require(sha(Path(extra["source"]) / path) == digest, "frozen .43 source changed: " + path)

    changes, outside = [], []
    for path in sorted(set(base) | set(current)):
        if base.get(path) == current.get(path) or path in extra_map:
            continue
        changes.append({"path": path, "absolute_path": str(ROOT / path), "base_path": str(BASE / path) if path in base else None, "base_sha256": base.get(path), "final39_base_sha256": final_base.get(path), "new_sha256": current.get(path), "bytes": (ROOT / path).stat().st_size if path in current else None, "integration_action": "merge_only" if path in ("Cargo.toml", "Cargo.lock") else "apply_increment"})
        if path not in ("Cargo.toml", "Cargo.lock") and not path.startswith(PREFIXES):
            outside.append(path)
    require(not outside, "outside whitelist: " + str(outside))
    original = tomllib.loads((BASE / "Cargo.toml").read_text(encoding="utf-8"))
    updated = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    members = list(updated["workspace"]["members"])
    updated["workspace"]["members"] = [m for m in members if m not in ("crates/update-installer", "crates/app-preferences")]
    require(updated == original, "root Cargo changed beyond minimum crate registration")

    def packages(path):
        return {(p["name"], p["version"]): p for p in tomllib.loads(path.read_text(encoding="utf-8"))["package"]}

    old_lock, new_lock = packages(BASE / "Cargo.lock"), packages(ROOT / "Cargo.lock")
    require(not (set(old_lock) - set(new_lock)), "existing lock package removed/upgraded")
    modified_lock = sorted(k for k in set(old_lock) & set(new_lock) if old_lock[k] != new_lock[k])
    require(modified_lock == [("harbor-update-panel", "0.1.0")], "unexpected existing lock entry changed")
    unchanged = sum(current.get(p) == h for p, h in base.items())
    require(unchanged + sum(current.get(p) != h for p, h in base.items()) == len(base), "inconsistent unchanged source count")

    sources = run_qa.source_hashes()
    for path in [*QA.glob("*.py"), QA / "README.md", QA / "extra-baseline43.json"]:
        sources[path.relative_to(ROOT).as_posix()] = sha(path)
    sources = dict(sorted(sources.items()))
    qa_rows = [{"path": p, "absolute_path": str(ROOT / p), "base_sha256": None, "new_sha256": h, "bytes": (ROOT / p).stat().st_size, "integration_action": "qa_source"} for p, h in sources.items() if p.startswith("tools/update46-qa/")]
    baseline_differences = [{"path": p, "private_copy_sha256": current.get(p), "first39_sha256": base.get(p), "final39_sha256": final_base.get(p), "integration_action": "preserve_mainline; outside update increment"} for p in sorted(set(base) | set(final_base)) if base.get(p) != final_base.get(p)]
    require(all(not r["path"].startswith(PREFIXES) for r in baseline_differences), "public revision overlaps update increment")
    integration = {"target": "mainline .41 cumulative source", "copy_product_paths": [r["path"] for r in changes if r["integration_action"] == "apply_increment"], "copy_qa_source_paths": [r["path"] for r in qa_rows], "readonly_preferences_paths": sorted(extra_map), "readonly_preferences_policy": "reuse hash-identical .43 app-preferences; preserve integrated settings", "root_merge_only": {"workspace_members": ["crates/app-preferences", "crates/update-installer"], "lock_added_packages": sorted(set(new_lock) - set(old_lock)), "lock_changed_entry": modified_lock}, "preserve_mainline_paths": ["crates/dock-preview/**", "crates/icon-collections/**", "other crates", "root version/default-members/profile"], "private_copy_public39_differences": baseline_differences}

    stage_names = ("catalog", "installer", "panel", "build", "native", *PAYLOAD_STAGES, "python")
    stages, raw_evidence = {}, {}

    def add_evidence(path):
        key = path.relative_to(QA).as_posix() if path.is_relative_to(QA) else str(path)
        raw_evidence[key] = file_evidence(path)

    for name in stage_names:
        directory = run_qa.FINAL_ATTEMPT if name in PAYLOAD_STAGES else QA
        receipt, log = directory / (name + ".json"), directory / (name + ".log")
        record = load(receipt)
        require(record["status"] == "PASS" and record["exit_code"] == 0 and record["natural_exit"] and not record["forced_cleanup"] and record["job_active_before_close"] == 0 and record["job_closed"] and record["source_unchanged"], name + " not naturally passed")
        require(record["log_sha256"] == sha(log), name + " log changed")
        require(record["source_hashes"] == run_qa.source_hashes(), name + " source does not match final source")
        require(record["tests"] == run_qa.test_totals(log.read_text(encoding="utf-8")), name + " test count differs from raw log")
        stages[name] = {"receipt": str(receipt), "receipt_sha256": sha(receipt), "log": str(log), "log_sha256": sha(log), "tests": record["tests"], "python_tests": record.get("python_tests"), "exit_code": 0, "natural_exit": True, "forced_cleanup": False, "job_active_before_close": 0, "job_closed": True, "source_unchanged": True, "source_hashes_match_final": True, "elapsed_seconds": record["elapsed_seconds"]}
        add_evidence(receipt)
        add_evidence(log)
    require([stages[n]["tests"]["passed"] for n in ("catalog", "installer", "panel")] == [28, 9, 34], "Rust test totals differ")
    require(stages["python"]["python_tests"] == {"run": 7, "successful": True}, "Python test count differs")

    attempt = run_qa.FINAL_ATTEMPT
    actual, transfer, helper = (last_json(attempt / (n + ".log")) for n in PAYLOAD_STAGES)
    for detail in (actual, transfer, helper):
        require(detail["status"] == "PASS", "final .39-2 native detail not passed")
    require(helper["desktop_closed"] and helper["native_parent_natural_exit"] and helper["helper_natural_exit"] and not helper["forced_cleanup"] and not helper["cleanup_errors"], "helper lifecycle failed")
    require(helper["profile_preserved"] and helper["profile_before_install"] == helper["profile_after_install"], "helper profile protection failed")
    require(actual["profile_preserved"] and actual["neighbor_preserved"] and actual["old_binary_retained"], "actual installation protection failed")
    for version, product, key in (("38", "product38-1", "old_sha256"), ("39", "product39-2", "new_sha256")):
        frozen = FROZEN / product
        require(sha(frozen / "HarborDock.exe") == load(frozen / "verified.json")["exe_sha256"] == actual["inputs"][key], "actual ." + version + " product input identity mismatch")
        add_evidence(frozen / "verified.json")
    require(plain(actual["inputs"]["new"]) == (FINAL39 / "HarborDock.exe").resolve(), "actual installation did not use product39-2")
    installation = plain(actual["root"])
    require(installation.is_relative_to(attempt), "actual installation outside final attempt")
    require(actual == load(installation / "actual-install.json"), "actual installation log/receipt differs")
    for key in ("install", "health_failure", "sharing_violation"):
        result = actual[key]
        require(result["new_sha256"] == run_qa.FINAL39_SHA256 and result["old_sha256"] == actual["inputs"]["old_sha256"] and result["profile_paths_touched"] == 0 and result["rollback_error"] is None, key + " identity/protection mismatch")
        require(result["status"] == ("installed" if key == "install" else "rolled_back"), key + " actual result mismatch")
    require(actual["interrupted_recovery"] == "rolled_back", "interruption recovery failed")
    for probe in (actual["old_probe"], actual["new_probe"], actual["install"]["probe"], actual["health_failure"]["probe"], actual["restored_probe"], helper["helper_receipt"]["result"]["probe"]):
        require(probe["natural_exit"] and probe["exit_code"] == 0 and probe["job_active_before_close"] == 0 and plain(probe["requested"]) == plain(probe["actual_image"]), "probe path identity/natural lifecycle mismatch")
    helper_result = helper["helper_receipt"]["result"]
    require(helper_result["new_sha256"] == helper_result["probe"]["sha256"] == run_qa.FINAL39_SHA256 and helper_result["profile_paths_touched"] == 0, "helper final binary/protection mismatch")
    require(sha(plain(helper_result["target"])) == run_qa.FINAL39_SHA256, "helper installed bytes differ from final .39-2")
    require(sha(plain(helper_result["transaction"]) / "backup/HarborDock.exe") == actual["inputs"]["old_sha256"], "helper old binary not retained")
    archive = installation / "controlled39.zip"
    require(transfer["content_and_hash_verified"] and transfer["server_joined"] and transfer["prepared_binary_sha256"] == run_qa.FINAL39_SHA256 and transfer["archive_sha256"] == sha(archive), "actual transfer final .39-2 identity mismatch")
    with zipfile.ZipFile(archive) as package:
        require(hashlib.sha256(package.read("HarborDock.exe")).hexdigest() == run_qa.FINAL39_SHA256, "controlled archive EXE mismatch")
        require(json.loads(package.read("docs/verification.json"))["binary_sha256"] == run_qa.FINAL39_SHA256, "controlled archive verification mismatch")
    for path in [archive, *installation.rglob("*.json")]:
        add_evidence(path)

    # Root payload receipts are the retained first .39 attempt, never final proof.
    legacy = {"input": "product39-1 first release", "final_input": False, "stages": {}}
    for name in PAYLOAD_STAGES:
        receipt, log = QA / (name + ".json"), QA / (name + ".log")
        r = load(receipt)
        require(r["log_sha256"] == sha(log), "retained first .39 log changed")
        legacy["stages"][name] = {"receipt": str(receipt), "receipt_sha256": sha(receipt), "log": str(log), "log_sha256": sha(log), "status": r["status"]}
        add_evidence(receipt)
        add_evidence(log)
    legacy["new_sha256"] = last_json(QA / "actual-install.log")["inputs"]["new_sha256"]
    require(legacy["new_sha256"] == sha(FROZEN / "product39-1/HarborDock.exe"), "retained first .39 identity differs")
    previous = []
    for path in sorted([*QA.glob("*-previous-*.json"), *QA.glob("attempt-*/actual-install.json")]):
        r = load(path)
        add_evidence(path)
        log = path.with_suffix(".log")
        if log.exists():
            require(r["log_sha256"] == sha(log), "preserved historical log changed")
            add_evidence(log)
        if r.get("status") == "FAIL":
            previous.append({"path": str(path), "sha256": sha(path), "exit_code": r.get("exit_code"), "forced_cleanup": r.get("forced_cleanup"), "natural_exit": r.get("natural_exit"), "expected_runner_negative_test": path.name.startswith("runner-test-")})

    references = []
    for path, lines in [
        (PROJECT / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/update_notification/update_notification.h", [8]),
        (PROJECT / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/update_notification/update_notification.cpp", [94, 105, 137]),
        (PROJECT / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/update_notification_session.cpp", [255]),
        (PROJECT / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/application_settings/update_transport.cpp", [193, 226, 267, 301, 311]),
        (PROJECT / "02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/Controller.cs", [748]),
        (PROJECT / "02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/OnlineUpdate.cs", [331, 396, 443]),
    ]:
        references.append({"path": str(path), "sha256": sha(path), "lines": lines})
    artifacts = {name: file_evidence(QA / "target/debug" / name) for name in ("harbor-update-installer.exe", "update-installer-qa.exe", "update-panel-self-check.exe", "update-download-qa.exe")}
    for path in (FINAL39 / "source.json", FINAL39 / "integration-revision.json", QA / "extra-baseline43.json"):
        add_evidence(path)
    for name in ("natural", "nonzero", "timeout", "descendant"):
        for extension in ("json", "log"):
            add_evidence(QA / ("runner-test-" + name + "." + extension))

    write("source_hashes.json", sources)
    write("whitelist.json", {"schema": 2, "root": str(ROOT), "frozen_input": str(BASE), "frozen_input_files": len(base), "frozen_input_tree_sha256": tree_digest(base), "final_public39": {"source": str(FINAL39 / "source"), "files": len(final_base), "tree_sha256": FINAL39_TREE, "exe_sha256": run_qa.FINAL39_SHA256}, "extra_readonly_baseline": extra, "changes": changes + qa_rows, "outside_whitelist": outside, "unchanged_frozen_files": unchanged, "changed_existing_frozen_files": len(base) - unchanged, "added_product_files": sum(r["base_sha256"] is None for r in changes), "root_cargo": "merge only app-preferences/update-installer registration into cumulative .41", "lock_added_packages": sorted(set(new_lock) - set(old_lock)), "lock_existing_versions_preserved": True, "integration": integration})
    write("references.json", references)
    write("stage_evidence_hashes.json", {"schema": 1, "final_payload_attempt": str(attempt), "files": dict(sorted(raw_evidence.items()))})
    result = {"schema": 2, "batch": "update46", "status": "PASS_LOCAL_UPDATE_BATCH_FINAL39_2", "root": str(ROOT), "source_hashes": sources, "source_hashes_manifest_sha256": sha(QA / "source_hashes.json"), "whitelist_sha256": sha(QA / "whitelist.json"), "references_sha256": sha(QA / "references.json"), "stage_evidence_hashes_sha256": sha(QA / "stage_evidence_hashes.json"), "rust_all_targets_passed": 71, "rust_counts": {"catalog": 28, "installer": 9, "panel": 34}, "rust_reused_receipts_current_source_match": True, "python_passed": 7, "stages": stages, "final_public39": {"path": str(FINAL39 / "HarborDock.exe"), "exe_sha256": run_qa.FINAL39_SHA256, "source_tree_sha256": FINAL39_TREE}, "final_payload_attempt": str(attempt), "actual_install": actual, "actual_transfer": transfer, "actual_helper": helper, "retained_first39_evidence": legacy, "artifacts": artifacts, "failed_attempts_preserved": previous, "integration": integration, "qualifications": {"public_https": "pending", "clean_windows11": "pending", "host_lifetime_reminder_scheduler": "integration_required; current native update window consumes preference and owns its session"}, "goal_p5_complete": False, "committed": False, "pushed": False}
    write("worker-verified.json", result)
    print(json.dumps({"status": result["status"], "rust_tests": result["rust_counts"], "rust_total": 71, "python_tests": 7, "changed_product_files": len(changes), "qa_source_files": len(qa_rows), "unchanged_frozen_files": unchanged, "outside_whitelist": outside, "final39_sha256": run_qa.FINAL39_SHA256, "raw_evidence_files": len(raw_evidence), "manifests": {n: file_evidence(QA / n) for n in ("whitelist.json", "source_hashes.json", "worker-verified.json", "stage_evidence_hashes.json")}}, ensure_ascii=False))


if __name__ == "__main__":
    main()
