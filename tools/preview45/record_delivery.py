"""Seal one complete, unchanged-input preview45 sidecar batch."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import zipfile
from config import (PRODUCT, ROLLBACK, VERSION_TEXT, BASE_VERSION, SOURCE_FILES,
    SOURCE_TREE, BASE_FILES, BASE_TREE, NEW_EXE_SHA, OLD_EXE_SHA, NEW_VERIFIED_SHA,
    BASE_VERIFIED_SHA, SOURCE_NAME, TRIAL_NAME, TOOLS_NAME, inventory, tree_digest,
    product_identity, digest, need, sha, write_json)

HERE = Path(__file__).resolve().parent
COPY = HERE.parents[1]
PROTECTED = {"tools/preview45/" + name for name in
             ("prepare_input.py", "batch_check.py", "test_batch_check.py")}


def read(path):
    return json.loads(Path(path).read_bytes())


def binding(path, label):
    path = Path(path).resolve(strict=True)
    return dict(path=str(path), label=label, bytes=path.stat().st_size, sha256=sha(path))


def main(batch: Path, out: Path) -> dict:
    batch, out = batch.resolve(strict=True), out.resolve()
    need(not out.exists(), "delivery output must be fresh")
    input_path = batch / "input.json"
    inputs = read(input_path)
    frozen = inputs["carrier_files"]
    need(inventory(COPY) == frozen, "carrier changed during the complete batch")
    product = product_identity(PRODUCT, ROLLBACK)
    baseline = read(batch.parent / "baseline.json")
    base_rows = {row["path"]: row for row in baseline["initial_carrier_files"]}
    stages = read(batch / "stages.json")
    need(len(stages) == 5 and all(row["exit_code"] == 0 and row["carrier_unchanged"]
         for row in stages), "complete batch stage lifecycle failed")
    pair = read(batch / "p/verified.json")
    extra = read(batch / "x/verified.json")
    package = read(batch / "k/verified.json")
    hosts = read(batch / "k/trial-verification/verified.json")
    gui = read(batch / "g/verified.json")
    archives = read(batch / "a/archives.json")
    need(pair["passed"] and pair["completed_roundtrips"] == 5
         and pair["total_processes"] == pair["natural_exit0"] + pair["expected_protected_rejections"]
         and pair["expected_protected_rejections"] == 2
         and pair["owned_desktop_stages"] == pair["empty_jobs"] == 20
         and pair["forced_cleanup_stages"] == 0, "five scenario pair is incomplete")
    need(extra["passed"] and len(extra["menu"]) == 2 and len(extra["preferences"]) == 2
         and extra["restart"]["passed"], "menu/preferences/restart batch is incomplete")
    need(package["passed"] and package["product_verified_sha256"] == NEW_VERIFIED_SHA
         and package["rollback_verified_sha256"] == BASE_VERIFIED_SHA, "package identity mismatch")
    need(hosts["passed"] and len(hosts["hosts"]) == 2
         and all(len(h["direct_checks"]) == 5 and len(h["cmd_checks"]) == 5
                 and len(h["tamper_rejections"]) == 22 and h["passed"]
                 and h["native"]["active_before_cleanup"] == 0
                 and not h["native"]["forced_cleanup"] for h in hosts["hosts"]),
         "dual host/direct/check/CMD/tamper matrix incomplete")
    need(gui["passed"] and gui["zip_sha256"] == package["trial_zip"]["sha256"]
         and gui["actual_gui_launches"] == gui["natural_product_exit0"] == 4
         and gui["all_private_jobs_empty"] and gui["physical_input_desktop_unchanged"],
         "four actual extracted GUI parent chains incomplete")
    need(archives["passed"] and archives["source_only_rebuild"]["passed"]
         and archives["source_only_rebuild"]["tree"] == SOURCE_TREE
         and archives["source_archive"]["zip_sha256"] == package["source_archive"]["zip_sha256"],
         "source-only readback is not bound to this archive")
    protected = []
    worktree = Path(baseline["read_only_worktree"])
    for path in sorted(PROTECTED):
        expected = base_rows[path]["initial_sha256"]
        need(sha(worktree / path) == sha(COPY / path) == expected, "protected W input changed: " + path)
        protected.append(dict(path=path, sha256=expected, byte_identical=True))
    whitelist = []
    for path, new_hash in sorted(frozen.items()):
        if path in PROTECTED:
            continue
        need(path.startswith("tools/preview45/") or path == "docs/preview-45.md", "unexpected carrier path")
        whitelist.append(dict(path=path, source=str(COPY / path), new_sha256=new_hash,
            base_sha256=base_rows.get(path, {}).get("base_sha256"), bytes=(COPY / path).stat().st_size))
    downloads = batch / "d"
    archive_rows = []
    for name, expected in ((TRIAL_NAME, package["trial_zip"]["sha256"]),
        (SOURCE_NAME, package["source_archive"]["zip_sha256"]),
        (TOOLS_NAME, archives["delivery_tools"]["sha256"])):
        path = downloads / name
        need(sha(path) == expected, "archive identity changed: " + name)
        row = binding(path, "download_archive")
        row["target_path"] = "docs/downloads/" + name
        archive_rows.append(row)
    with zipfile.ZipFile(downloads / TOOLS_NAME) as archive:
        for path, h in frozen.items():
            need(digest(archive.read(path)) == h, "tools ZIP does not contain final carrier: " + path)
    evidence = [binding(path, "batch_evidence") for path in sorted(batch.rglob("*")) if path.is_file()]
    historical = baseline["historical_failures"]
    need(all(Path(row["path"]).stat().st_size == row["bytes"]
             and sha(row["path"]) == row["sha256"] for row in historical), "old failure originals changed")
    local_failures = []
    for name in ("a1", "a2", "x1", "x3", "k1", "k2", "b1", "b2", "b3"):
        root = batch.parent / name
        if root.exists() and root != batch:
            for path in sorted(root.rglob("*")):
                if path.is_file() and (path.name in ("failure.local.txt", "verified.json", "batch-failure.json", "batch-failure.local.txt") or "stderr" in path.name):
                    local_failures.append(binding(path, "retained_failed_attempt"))
    native = [v["native"] for case in read(batch / "p/receipt.json")["scenarios"] for v in case["visits"]]
    native += [v["native"] for v in extra["menu"]]
    native += [v["native"] for p in extra["preferences"] for v in p["visits"]]
    native += [extra["restart"]["native"]]
    native += [h["native"] for h in hosts["hosts"]]
    native += [g["native"] for g in gui["launches"]]
    need(all(row.get("active_before_cleanup") == 0 and not row.get("forced_cleanup")
             and row.get("input_desktop_unchanged") is True and row.get("desktop_handle_released") is True
             for row in native), "private Desktop/Job cleanup incomplete")
    value = dict(schema=1, kind="preview45_release_carrier_delivery", passed=True,
        version=VERSION_TEXT, rollback_version=BASE_VERSION, published=False, release_qualification=False,
        batch_input=binding(input_path, "single_carrier_input"),
        carrier_tree=tree_digest(frozen), carrier_source_files=len(whitelist), source_whitelist=whitelist,
        protected_worktree_inputs=protected, download_archives=archive_rows,
        product_identity=dict(path=str(PRODUCT), verified_sha256=NEW_VERIFIED_SHA,
            source_files=SOURCE_FILES, source_tree=SOURCE_TREE, exe_sha256=NEW_EXE_SHA),
        rollback_identity=dict(path=str(ROLLBACK), verified_sha256=BASE_VERIFIED_SHA,
            source_files=BASE_FILES, source_tree=BASE_TREE, exe_sha256=OLD_EXE_SHA),
        checks=dict(pair=pair, native_sessions=len(native), all_jobs_empty=True,
            all_desktop_handles_released=True, forced_cleanup_sessions=0,
            hosts=[dict(host=h["host"], direct=len(h["direct_checks"]), cmd=len(h["cmd_checks"]),
                        tamper_rejections=len(h["tamper_rejections"])) for h in hosts["hosts"]],
            actual_extracted_gui=4, preferences_schemas=[1,2], real_menu_177=[44,45], two_process_restart=True),
        source_only=archives["source_only_rebuild"], receipt_index=evidence,
        historical_failed_originals=historical, retained_local_failures=local_failures,
        reused_existing_organizer45_core_checks=129,
        reused_core_receipts=[binding(PRODUCT / (stage + "/receipt.json"), stage)
                             for stage in ("organizer45-native", "organizer45", "organizer-model", "organizer-native")],
        pending_qualifications=product.get("pending_qualifications", []),
        functional_parity_remaining=product.get("functional_parity_remaining", []),
        real_platform_actions="pending", integration_state="awaiting_mainline_readback")
    out.mkdir()
    write_json(out / "delivery.json", value)
    write_json(out / "worker-verified.json", dict(schema=1, passed=True,
        kind="preview45_sidecar_complete", delivery_sha256=sha(out / "delivery.json"),
        carrier_tree=tree_digest(frozen), files=len(whitelist), archives=3,
        evidence_files=len(evidence), same_batch=True, native_sessions=len(native),
        all_jobs_empty=True, source_files=SOURCE_FILES, source_tree=SOURCE_TREE,
        published=False, mainline_integration_pending=True))
    return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("batch", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    result = main(args.batch, args.out)
    print(json.dumps(dict(passed=result["passed"], source_files=result["carrier_source_files"],
        archives=len(result["download_archives"]), native_sessions=result["checks"]["native_sessions"],
        evidence_files=len(result["receipt_index"])), ensure_ascii=False), flush=True)
