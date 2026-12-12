"""Pin performance41 source over cumulative preview40 with a product-only CLI message merge."""
import argparse
import importlib.util
import json
from pathlib import Path
import shutil

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor41_batch", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)
QA_FILES = {"tools/performance41-qa/README.md", "tools/performance41-qa/run_native_checks.py",
            "tools/performance41-qa/test_native_receipts.py"}
MAIN = "crates/dock-preview/src/main.rs"
PERFORMANCE_CHECK = "PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume"
NATIVE_CHECK = "PASS performance41: hidden native lifecycle and five real counter samples; source and resources released"


def main(base, worker, candidate, manifest, worker_proof):
    files = BATCH.inventory(base)
    proof = json.loads((base.parent / "verified.json").read_bytes())
    BATCH.require(proof["passed"] and proof["version"] == "HarborDesk Dock 0.6.0-preview.40"
                  and len(files) == proof["files"] == 936 and BATCH.tree_digest(files) == proof["tree"],
                  "Verified cumulative preview40 required")
    BATCH.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(), "Fresh performance inputs required")
    handoff_path = worker / "tools/performance41-qa/source-hashes41.json"
    handoff = json.loads(handoff_path.read_bytes())
    BATCH.require(handoff["all_runtime_source_hashes_match_native_receipt"]
                  and handoff["inventory"]["outside_whitelist_changes"] == 0, "Exact performance worker handoff required")
    changed = {}
    for row in handoff["changes"]:
        name = BATCH.valid_path(row["path"])
        if not (name.startswith("crates/performance-panel/") or name in QA_FILES):
            continue
        BATCH.require(files.get(name) == row["base_sha256"] and BATCH.sha(worker / name) == row["new_sha256"],
                      "Performance source identity changed: " + name)
        changed[name] = row["new_sha256"]
    BATCH.require(len(changed) == 13 and QA_FILES.issubset(changed), "Exact thirteen-file performance input required")
    tests = {}
    for name, row in handoff["tests"].items():
        log = Path(row.get("log_path", row.get("log", "")))
        BATCH.require(row["exit_code"] == 0 and log.is_file() and BATCH.sha(log) == row["log_sha256"],
                      "Performance runtime log identity changed")
        tests[name] = dict(exit_code=0, log_sha256=row["log_sha256"])
    BATCH.require(handoff["tests"]["all_targets"]["passed"] == 21
                  and handoff["tests"]["python_receipt_contracts"]["passed"] == 5
                  and handoff["device_qualification"]["samples"] == 5, "Actual performance tests/observations required")
    candidate.mkdir(parents=True)
    shutil.copytree(worker / "crates/performance-panel", candidate / "crates/performance-panel")
    for name in QA_FILES:
        BATCH.atomic_bytes(candidate / name, (worker / name).read_bytes(), None)
    wrapper = "tools/performance41-qa/batch_check.py"
    BATCH.atomic_bytes(candidate / wrapper, (HERE / "native_check.py").read_bytes(), None)
    changed[wrapper] = BATCH.sha(candidate / wrapper)
    data = (base / MAIN).read_bytes()
    old = "PASS hidden performance panel: system CPU and physical memory, pause and resume sampling"
    BATCH.require(data.decode("utf8").count(old) == 1, "Exact product performance message anchor required")
    BATCH.atomic_bytes(candidate / MAIN, data.decode("utf8").replace(old, PERFORMANCE_CHECK).encode("utf8"), None)
    changed[MAIN] = BATCH.sha(candidate / MAIN)
    previous_manifest = json.loads((manifest.parent / "clock40-manifest-1.json").read_bytes())
    stages = [dict(name="performance", program="cargo", args=["test", "-p", "harbor-performance-panel", "--all-targets"],
                   timeout_seconds=900, tests=dict(passed=21, ignored=0, targets=2)),
              dict(name="workspace", program="cargo", args=["test", "--workspace", "--all-targets", "--no-fail-fast"],
                   timeout_seconds=1800, idle_timeout_seconds=360, tests=dict(passed=1173, ignored=5, targets=97)),
              dict(name="doctests", program="cargo", args=["test", "--workspace", "--doc"], timeout_seconds=600,
                   tests=dict(passed=3, ignored=0, targets=55)),
              dict(name="build", program="cargo", args=["build", "-p", "harbor-dock-preview", "--bin", "HarborDock"],
                   timeout_seconds=900),
              dict(name="fixture-build", program="cargo", args=["build", "-p", "harbor-performance-panel", "--bin", "performance-panel-self-check"],
                   timeout_seconds=900),
              dict(name="version", program="product", args=["--version"], timeout_seconds=60, stdout=["$VERSION"]),
              dict(name="performance-check", program="product", args=["--performance-check"], timeout_seconds=90, stdout=[PERFORMANCE_CHECK]),
              dict(name="performance-native", program="python", args=["$SOURCE/" + wrapper, "--exe", "$FIXTURE"],
                   timeout_seconds=180, stdout=[NATIVE_CHECK])]
    stages.extend(row for row in previous_manifest["stages"] if row["name"] in
                  ("clock-check", "organizer-model", "organizer-native", "calendar-check", "capture-check", "countdown-check", "taskbar-check"))
    worker_receipt = dict(schema=1, kind="performance41_worker_readback", passed=True, changed_files=changed,
                          handoff_sha256=BATCH.sha(handoff_path), tests=tests, rust_tests=21, python_tests=5,
                          device_qualification=handoff["device_qualification"], original_worker_preserved=True,
                          cross_module_shared_consumers_connected=False, product_only_paths=[MAIN])
    BATCH.json_new(worker_proof, worker_receipt)
    plan = dict(schema=1, version="0.6.0-preview.41", base_version="0.6.0-preview.40", base_files=len(files),
                base_tree_sha256=proof["tree"], allowed_prefixes=["crates/performance-panel/", "tools/performance41-qa/"],
                allowed_files=[MAIN], product_only_paths=[MAIN], checked_feature_prefixes=["crates/performance-panel"],
                fixture_executable="performance-panel-self-check.exe",
                overlay=[dict(path=name, before_sha256=files.get(name), after_sha256=digest) for name, digest in sorted(changed.items())],
                stages=stages, component_tests={**proof["component_tests"], "harbor-performance-panel": 21},
                verification_scope="core_development", pending_qualifications=proof["pending_qualifications"],
                functional_parity_remaining=proof["functional_parity_remaining"] + [
                    "Performance sharing is process-local; activity-island and spectrum production consumers remain unconnected"],
                worker_verification_sha256=BATCH.sha(worker_proof),
                references=["01 Lume platform/windows/performance/performance_sampler.cpp:45,61; "
                            "core/performance/performance_metrics.cpp:9,39; performance_monitor.cpp:13,47",
                            "02 GlassBoard WidgetManager.cs:31; WidgetWindow.cs:714,843,2236; no GPU/network sampler equivalent"])
    BATCH.validate(plan)
    BATCH.json_new(manifest, plan)
    BATCH.require(BATCH.inventory(base) == files, "Verified preview40 input changed")
    print(json.dumps(dict(passed=True, overlay_files=len(changed), product_files=len(files) + sum(files.get(name) is None for name in changed),
                          manifest_sha256=BATCH.sha(manifest)), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "worker", "candidate", "manifest", "worker_proof"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=name in ("base", "worker"))
           for name in ("base", "worker", "candidate", "manifest", "worker_proof")))
