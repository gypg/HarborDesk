"""Integrate exact verified calendar files, including the unchanged cumulative test guard."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("calendar38_integration", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)
LEGACY_PATH = "crates/calendar-widget/src/win32.rs"
LEGACY_SHA = "ee3215b97953bff86898b57918d282d996f247cf99540c89d24b37b933197c9a"
GUARD = "crates/calendar-widget/src/win32/test_thread.rs"


def main(product, worktree):
    proof = json.loads((product / "verified.json").read_bytes())
    frozen = json.loads((product / "source.json").read_bytes())
    source = product / "source"
    files = BATCH.inventory(source)
    assert proof["passed"] and proof["version"] == "HarborDesk Dock 0.6.0-preview.38"
    assert len(files) == proof["files"] == 900 and BATCH.tree_digest(files) == proof["tree"]
    expected = {row["path"]: row for row in frozen["changes"] if row["path"] not in ("Cargo.lock", "crates/dock-preview/Cargo.toml")}
    assert len(expected) == 15 and all(name.startswith(("crates/calendar-widget/", "tools/calendar38-qa/")) for name in expected)
    assert GUARD in files and GUARD not in expected
    expected[GUARD] = dict(path=GUARD, before_sha256=None, after_sha256=files[GUARD])
    def git(*args):
        return subprocess.check_output(["git", "-C", str(worktree), *args])
    dirty = [name for name in git("diff", "--name-only", "-z").decode().split("\0") if name]
    protected = {name: BATCH.sha(worktree / name) for name in dirty if name not in expected}
    index = git("diff", "--cached", "--raw")
    originals = {}
    legacy_preimage = False
    for name, row in expected.items():
        path = worktree / name
        data = path.read_bytes() if path.is_file() else None
        current = hashlib.sha256(data).hexdigest() if data is not None else None
        valid = current in (row["before_sha256"], row["after_sha256"])
        if name == LEGACY_PATH and current == LEGACY_SHA:
            assert name not in dirty and hashlib.sha256(git("show", "HEAD:" + name)).hexdigest() == LEGACY_SHA
            valid = True
            legacy_preimage = True
        assert valid, "Unreviewed current calendar bytes: " + name
        assert BATCH.sha(source / name) == row["after_sha256"]
        originals[name] = data
    receipt = product / "integration.json"
    assert not receipt.exists(), "Retain the previous integration receipt"
    for name, data in originals.items():
        BATCH.atomic_bytes(worktree / name, (source / name).read_bytes(), data)
    assert all(BATCH.sha(worktree / name) == value for name, value in protected.items())
    assert git("diff", "--cached", "--raw") == index
    result = dict(schema=1, version="0.6.0-preview.38", files=sorted(originals), file_hashes={name: BATCH.sha(worktree / name) for name in originals},
        outside_allowed=[], unrelated_tracked_dirty_preserved=len(protected), index_preserved=True,
        reviewed_legacy_tracked_preimage=dict(path=LEGACY_PATH, sha256=LEGACY_SHA, used=legacy_preimage),
        unchanged_cumulative_guard_added=dict(path=GUARD, sha256=files[GUARD], provenance="frozen preview37 test guard"))
    BATCH.json_new(receipt, result)
    print(json.dumps(dict(passed=True, files=len(originals), preserved_tracked_dirty=len(protected),
                          legacy_head_bytes_reviewed=legacy_preimage), ensure_ascii=False), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("product", type=Path)
    parser.add_argument("worktree", type=Path)
    options = parser.parse_args()
    main(options.product.resolve(strict=True), options.worktree.resolve(strict=True))
