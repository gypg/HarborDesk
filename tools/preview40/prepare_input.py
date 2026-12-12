"""Pin the clock40 worker's explicit payload over the verified cumulative preview39 source."""
import argparse
import importlib.util
import json
from pathlib import Path
import shutil

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor40_batch", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)
QA_FILES = ("audit.py", "references.json", "references.md", "run.ps1", "run.py", "self-audit.md")


def main(base, worker, candidate, manifest, worker_proof):
    files = BATCH.inventory(base)
    proof = json.loads((base.parent / "verified.json").read_bytes())
    BATCH.require(proof["passed"] and proof["version"] == "HarborDesk Dock 0.6.0-preview.39"
                  and len(files) == proof["files"] == 920 and BATCH.tree_digest(files) == proof["tree"],
                  "Verified cumulative preview39 required")
    BATCH.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(), "Fresh clock inputs required")
    handoff_path = worker / "tools/clock40-qa/changed-files.json"
    handoff = json.loads(handoff_path.read_bytes())
    BATCH.require(handoff["integration_file_count"] == len(handoff["files"]) == 17,
                  "Exact clock40 worker file list required")
    changed = {}
    for row in handoff["files"]:
        name = BATCH.valid_path(row["path"])
        BATCH.require(name.startswith("crates/clock-widget/")
                      and files.get(name) == (row["base"]["sha256"] if row["base"] else None)
                      and BATCH.sha(worker / name) == row["new"]["sha256"], "Clock source identity changed: " + name)
        changed[name] = row["new"]["sha256"]
    qa_map = {row["path"].replace("\\", "/"): row["sha256"] for row in handoff["qa_support"]}
    for filename in QA_FILES:
        name = "tools/clock40-qa/" + filename
        BATCH.require(name in qa_map and BATCH.sha(worker / name) == qa_map[name], "Clock QA source identity changed")
        changed[name] = qa_map[name]
    test_rows = {}
    for name in ("test", "native", "restart"):
        row = handoff["tests"][name]
        BATCH.require(row["exit_code"] == 0 and row["matches_final_crate"]
                      and BATCH.sha(Path(row["result"])) == row["result_hash"]["sha256"]
                      and BATCH.sha(Path(row["log"])) == row["log_hash"]["sha256"], "Clock runtime receipt changed")
        test_rows[name] = dict(exit_code=0, matches_final_crate=True, result_sha256=row["result_hash"]["sha256"],
                               log_sha256=row["log_hash"]["sha256"])
    candidate.mkdir(parents=True)
    shutil.copytree(worker / "crates/clock-widget", candidate / "crates/clock-widget")
    for filename in QA_FILES:
        name = "tools/clock40-qa/" + filename
        BATCH.atomic_bytes(candidate / name, (worker / name).read_bytes(), None)
    previous_manifest = json.loads((manifest.parent / "organizer39-manifest-2.json").read_bytes())
    stages = [dict(name="clock", program="cargo", args=["test", "-p", "harbor-clock-widget", "--all-targets"],
                   timeout_seconds=900, idle_timeout_seconds=360, tests=dict(passed=47, ignored=0, targets=3)),
              dict(name="workspace", program="cargo", args=["test", "--workspace", "--all-targets", "--no-fail-fast"],
                   timeout_seconds=1800, idle_timeout_seconds=360, tests=dict(passed=1160, ignored=5, targets=97)),
              dict(name="doctests", program="cargo", args=["test", "--workspace", "--doc"], timeout_seconds=600,
                   tests=dict(passed=3, ignored=0, targets=55)),
              dict(name="build", program="cargo", args=["build", "-p", "harbor-dock-preview", "--bin", "HarborDock"],
                   timeout_seconds=900),
              dict(name="version", program="product", args=["--version"], timeout_seconds=60, stdout=["$VERSION"]),
              dict(name="clock-check", program="product", args=["--clock-check"], timeout_seconds=900,
                   idle_timeout_seconds=360, stdout=["PASS clock rules, native controls and in-window expiry"])]
    stages.extend(row for row in previous_manifest["stages"]
                  if row["name"] in ("organizer-model", "organizer-native", "calendar-check", "capture-check", "countdown-check", "taskbar-check"))
    worker_receipt = dict(schema=1, kind="clock40_worker_readback", passed=True, changed_files=changed,
                          handoff_sha256=BATCH.sha(handoff_path), tests=test_rows,
                          library_and_integration_tests_passed=47, separate_restart_processes=2,
                          original_worker_preserved=True)
    BATCH.json_new(worker_proof, worker_receipt)
    plan = dict(schema=1, version="0.6.0-preview.40", base_version="0.6.0-preview.39", base_files=len(files),
                base_tree_sha256=proof["tree"], allowed_prefixes=["crates/clock-widget/", "tools/clock40-qa/"],
                checked_feature_prefixes=["crates/clock-widget"],
                overlay=[dict(path=name, before_sha256=files.get(name), after_sha256=digest) for name, digest in sorted(changed.items())],
                stages=stages, component_tests={**proof["component_tests"], "harbor-clock-widget": 47},
                verification_scope="core_development", pending_qualifications=proof["pending_qualifications"],
                functional_parity_remaining=proof["functional_parity_remaining"] + [
                    "Clock requests DWM blur with GDI fallback; Lume optical refraction runtime remains a visual difference"],
                worker_verification_sha256=BATCH.sha(worker_proof),
                references=["01 Lume core/clock/clock_types.h:12,17,66; clock renderer/session and native widget lifecycle",
                            "02 GlassBoard ClockCatalog.cs:9,15,27,41; WidgetWindow.cs lifecycle and WidgetStyle.cs"])
    BATCH.validate(plan)
    BATCH.json_new(manifest, plan)
    BATCH.require(BATCH.inventory(base) == files, "Verified preview39 input changed")
    print(json.dumps(dict(passed=True, overlay_files=len(changed), product_files=len(files) + sum(files.get(name) is None for name in changed),
                          manifest_sha256=BATCH.sha(manifest)), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "worker", "candidate", "manifest", "worker_proof"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=name in ("base", "worker"))
           for name in ("base", "worker", "candidate", "manifest", "worker_proof")))
