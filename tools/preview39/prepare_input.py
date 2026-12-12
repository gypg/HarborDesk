"""Compose only the reviewed organizer39 payload over the immutable preview38 source."""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor39_batch", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)

VERSION = "0.6.0-preview.39"
BASE_VERSION = "0.6.0-preview.38"
BASE_TREE = "5bf02fd7714e0a00e19aa1a9c0124adbb63c973d3b016777b19e1db14c59ca50"
PRODUCT_ONLY = ["Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
                "crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs"]
NATIVE_MARKER = "PASS organizer39: 50 model/file/storage/crash/native checks; natural exit and owned fixture preserved"


def replace_once(data: bytes, before: str, after: str) -> bytes:
    text = data.decode("utf8")
    BATCH.require(text.count(before) == 1, "Wrong reviewed metadata anchor: " + before)
    return text.replace(before, after).encode("utf8")


def main(base: Path, worker: Path, candidate: Path, manifest: Path, worker_proof: Path):
    files = BATCH.inventory(base)
    BATCH.require(len(files) == 900 and BATCH.tree_digest(files) == BASE_TREE, "Pinned preview38 baseline required")
    BATCH.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(),
                  "New candidate and receipts required")
    delivery_path = worker / "tools/icon-collections39-qa/delivery.json"
    delivery = json.loads(delivery_path.read_bytes())
    BATCH.require(delivery["status"] == "runtime_verified" and delivery["runtime"]["unique_rust_tests_passed"] == 22
                  and delivery["runtime"]["hidden_checks"] == dict(model_cases=19, file_cases=12, storage_cases=6,
                      crash_cases=3, native_cases=10), "Actual organizer runtime delivery required")
    runtime_root = Path(delivery["evidence_root"]).resolve(strict=True)
    runtime = json.loads((runtime_root / "runtime-results.json").read_bytes())
    hashes = json.loads((runtime_root / "source_hashes.json").read_bytes())
    BATCH.require(runtime["status"] == "passed" and runtime["final_delivery_sha256"] == BATCH.sha(delivery_path),
                  "Worker runtime identity changed")
    # The worker excludes its two generated receipts from the recursive source
    # hash map to avoid self-reference; the final runtime report pins them.
    payload = {**hashes["payload_files"],
               "tools/icon-collections39-qa/delivery.json": runtime["final_delivery_sha256"],
               "tools/icon-collections39-qa/static-audit.json": runtime["final_static_audit_sha256"]}
    BATCH.require(set(payload) == set(delivery["changed_existing"] + delivery["new_files"]),
                  "Worker payload inventory changed")
    BATCH.require(all(BATCH.sha(worker / name) == digest for name, digest in payload.items()),
                  "Worker payload bytes changed")
    BATCH.require(len(delivery["changed_existing"]) == len(PRODUCT_ONLY)
                  and set(delivery["changed_existing"]) == set(PRODUCT_ONLY),
                  "Unexpected organizer metadata/entry list")
    candidate.mkdir(parents=True)
    composed = {}
    for name in sorted(payload):
        data = (worker / name).read_bytes()
        if name in ("Cargo.lock", "crates/dock-preview/Cargo.toml"):
            data = replace_once(data, 'version = "0.6.0-preview.36"', 'version = "' + VERSION + '"')
        elif name in PRODUCT_ONLY:
            # The entry points and workspace registration are byte-identical in
            # S36 and S38. Verify the exact old bytes before using worker output.
            BATCH.require(files[name] == hashes["frozen_source_files"][name],
                          "Review a new cumulative entry merge: " + name)
        BATCH.atomic_bytes(candidate / name, data, None)
        composed[name] = hashlib.sha256(data).hexdigest()
    wrapper_name = "tools/icon-collections39-qa/batch_check.py"
    wrapper = (HERE / "native_check.py").read_bytes()
    BATCH.atomic_bytes(candidate / wrapper_name, wrapper, None)
    composed[wrapper_name] = hashlib.sha256(wrapper).hexdigest()
    previous = json.loads((base.parent / "verified.json").read_bytes())
    previous_manifest = json.loads((manifest.parent / "calendar38-manifest-1.json").read_bytes())
    stages = [dict(name="organizer", program="cargo", args=["test", "-p", "harbor-icon-collections", "--all-targets"],
                   timeout_seconds=900, tests=dict(passed=21, ignored=0, targets=3)),
              dict(name="workspace", program="cargo", args=["test", "--workspace", "--all-targets", "--no-fail-fast"],
                   timeout_seconds=1500, tests=dict(passed=1128, ignored=5, targets=96)),
              dict(name="doctests", program="cargo", args=["test", "--workspace", "--doc"],
                   timeout_seconds=600, tests=dict(passed=3, ignored=0, targets=55)),
              dict(name="build", program="cargo", args=["build", "-p", "harbor-dock-preview", "--bin", "HarborDock"],
                   timeout_seconds=900),
              dict(name="version", program="product", args=["--version"], timeout_seconds=60, stdout=["$VERSION"]),
              dict(name="organizer-model", program="product", args=["--icon-collections-model-check"],
                   timeout_seconds=60, stdout=["图标收纳纯模型契约通过：19 项"]),
              dict(name="organizer-native", program="python", args=["$SOURCE/" + wrapper_name, "--exe", "$PRODUCT"],
                   timeout_seconds=180, stdout=[NATIVE_MARKER])]
    stages.extend(stage for stage in previous_manifest["stages"]
                  if stage["name"] in ("calendar-check", "capture-check", "countdown-check", "taskbar-check"))
    plan = dict(schema=1, version=VERSION, base_version=BASE_VERSION, base_files=len(files), base_tree_sha256=BASE_TREE,
                allowed_prefixes=["crates/icon-collections/", "tools/icon-collections39-qa/"], allowed_files=PRODUCT_ONLY,
                product_only_paths=PRODUCT_ONLY, checked_feature_prefixes=["crates/icon-collections"],
                overlay=[dict(path=name, before_sha256=files.get(name), after_sha256=digest)
                         for name, digest in sorted(composed.items())], stages=stages,
                component_tests={**previous["component_tests"], "harbor-icon-collections": 21},
                verification_scope="core_development", pending_qualifications=previous["pending_qualifications"],
                functional_parity_remaining=previous["functional_parity_remaining"] + [
                    "Organizer uses one switching panel; Lume has simultaneous independent host windows",
                    "Organizer tab split/merge/reorder is explicit; cross-window drag remains",
                    "Organizer operates selected owned directories; user/public desktop maintenance remains",
                    "Organizer native tabs/list are functional; original material/icon/lock appearance remains"],
                worker_verification_sha256=BATCH.sha(worker_proof) if worker_proof.is_file() else None,
                references=["01 Lume apps/shell/organizer_session.cpp:185; core/organizer/organizer_model.cpp:199; "
                            "platform/windows/organizer/desktop_organizer_source.cpp:56",
                            "02 GlassBoard WidgetManager.cs:31; DesktopWatcher.cs; WidgetRegistry.cs; "
                            "no matching collection/tab organizer"])
    receipt = dict(schema=1, kind="organizer39_worker_readback", passed=True,
                   worker_delivery_sha256=BATCH.sha(delivery_path), runtime_results_sha256=BATCH.sha(runtime_root / "runtime-results.json"),
                   source_hashes_sha256=BATCH.sha(runtime_root / "source_hashes.json"), payload=payload,
                   original_worker_preserved=True, product_only_paths=PRODUCT_ONLY,
                   composed_product_metadata={name: composed[name] for name in PRODUCT_ONLY}, runtime=delivery["runtime"],
                   behavior_differences=delivery["behavior_differences"])
    BATCH.json_new(worker_proof, receipt)
    plan["worker_verification_sha256"] = BATCH.sha(worker_proof)
    BATCH.validate(plan)
    BATCH.json_new(manifest, plan)
    BATCH.require(BATCH.inventory(base) == files, "Immutable preview38 source changed")
    print(json.dumps(dict(passed=True, candidate_files=len(composed), new_files=sum(files.get(name) is None for name in composed),
                          product_files=900 + sum(files.get(name) is None for name in composed),
                          manifest_sha256=BATCH.sha(manifest)), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "worker", "candidate", "manifest", "worker_proof"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=name in ("base", "worker"))
           for name in ("base", "worker", "candidate", "manifest", "worker_proof")))
