"""Apply only the verified organizer overlay, including the pinned first-batch preimage."""
import argparse
import copy
import importlib.util
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor39_integrate_batch", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)


def main(product, previous, manifest, worktree):
    proof = json.loads((product / "verified.json").read_bytes())
    old = json.loads((previous / "verified.json").read_bytes())
    plan = BATCH.validate(json.loads(manifest.read_bytes()))
    BATCH.require(proof["passed"] and old["passed"] and proof["version"] == old["version"] == "HarborDesk Dock 0.6.0-preview.39"
                  and proof["manifest_sha256"] == BATCH.sha(manifest), "Two pinned organizer source revisions required")
    for root, row in ((product, proof), (previous, old)):
        files = BATCH.inventory(root / "source")
        BATCH.require(BATCH.tree_digest(files) == row["tree"] and BATCH.sha(root / "HarborDock.exe") == row["exe_sha256"],
                      "Verified product identity changed")
    revised = copy.deepcopy(plan)
    changes = []
    for row in revised["overlay"]:
        if row["path"] in plan["product_only_paths"]:
            continue
        old_file = previous / "source" / row["path"]
        old_hash = BATCH.sha(old_file) if old_file.is_file() else None
        if old_hash != row["after_sha256"]:
            BATCH.require(row["path"] == "crates/icon-collections/src/native.rs"
                          and plan["mainline_fixes"][0]["before_sha256"] == old_hash
                          and plan["mainline_fixes"][0]["after_sha256"] == row["after_sha256"],
                          "Unexpected additional integration preimage")
            row["before_sha256"] = old_hash
            changes.append(dict(path=row["path"], accepted_previous_verified_sha256=old_hash,
                                final_sha256=row["after_sha256"]))
    result = BATCH.integrate(product / "source", worktree, product / "integration.json", revised)
    audit = dict(schema=1, passed=True, manifest_sha256=BATCH.sha(manifest),
                 source_tree=proof["tree"], previous_source_tree=old["tree"], explicit_previous_preimages=changes,
                 integration_receipt_sha256=BATCH.sha(product / "integration.json"),
                 product_only_paths=plan["product_only_paths"], unrelated_changes_and_index_preserved=True)
    BATCH.json_new(product / "integration-revision.json", audit)
    print(json.dumps(audit, ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "previous", "manifest", "worktree"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=True) for name in ("product", "previous", "manifest", "worktree")))
