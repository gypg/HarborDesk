"""Replay the pinned two-file fix from a published .30/.31 tree into a NEW tree."""
import sys
sys.dont_write_bytecode = True
import argparse
import json
import os
from pathlib import Path
import shutil
import tomllib
import zipfile

import replay_support as replay

HERE = Path(__file__).resolve().parent
PATCH_SHA = "589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73"

MEMBER = "crates/music-panel/src/win32.rs"
DEPENDENCIES = "crates/music-panel/Cargo.toml"
PUBLIC_HEADER = "pub(super) fn self_check() -> Result<(), String> {"
WORKER_HEADER = "fn self_check_on_hidden_thread() -> Result<(), String> {"


def scope_check(before, after):
    """Keep every original assertion and every interactive function byte-identical."""
    old, new = before[MEMBER], after[MEMBER]
    if old.count(PUBLIC_HEADER) != 1 or new.count(PUBLIC_HEADER) != 1 or new.count(WORKER_HEADER) != 1:
        raise ValueError("hidden self-check function identity mismatch")
    old_prefix, old_body = old.split(PUBLIC_HEADER, 1)
    new_prefix, wrapper = new.split(PUBLIC_HEADER, 1)
    wrapper, new_body = wrapper.split(WORKER_HEADER, 1)
    if old_prefix != new_prefix or old_body != new_body:
        raise ValueError("fix changed interactive code or existing self-check body")
    if ("ImmDisableIME" not in wrapper or "GetCurrentThreadId" not in wrapper
            or ".spawn(" not in wrapper or ".join()" not in wrapper):
        raise ValueError("fix lacks owned hidden worker initialization/join")
    expected = before[DEPENDENCIES].replace('    "Win32_UI_Input_KeyboardAndMouse",',
                '    "Win32_UI_Input_Ime",\n    "Win32_UI_Input_KeyboardAndMouse",', 1)
    if after[DEPENDENCIES] != expected:
        raise ValueError("fix changed dependencies beyond the explicit Ime feature")
    if "MUSIC_HIDDEN_STAGE" in new:
        raise ValueError("diagnostic stage logging remains in final fix")
    return {"interactive_code_identical": True, "all_existing_self_check_assertions_identical": True,
            "joined_worker_only": True, "explicit_ime_feature_only": True, "diagnostic_stage_logging": False}


def run(archive, archive_sha, manifest, manifest_sha, patch, patch_sha, output, version, target=None):
    output = Path(output).resolve()
    receipt = output.parent / (output.name + "-replay.json")
    if receipt.exists() or (target is not None and Path(target).exists()):
        raise ValueError("replay receipt or build target already exists")
    result = replay.prepare(archive, archive_sha, manifest, manifest_sha, patch, patch_sha, output)
    with zipfile.ZipFile(archive) as z:
        prefix = "HarborDesk/" if "HarborDesk/" + MEMBER in z.namelist() else ""
        before = {n: z.read(prefix + n).decode("utf-8") for n in (MEMBER, DEPENDENCIES)}
    after = {n: (output / n).read_text("utf-8") for n in (MEMBER, DEPENDENCIES)}
    result["scope"] = scope_check(before, after)
    doc = json.loads(Path(manifest).read_text("utf-8"))
    entries = {e["path"]: e["sha256"] for e in doc["files"]} if "files" in doc else doc
    changed = [n for n in entries.keys() | result["files_after"].keys()
               if entries.get(n) != result["files_after"].get(n)]
    if set(changed) != {MEMBER, DEPENDENCIES} or set(entries) != set(result["files_after"]):
        raise ValueError("fix changed members beyond the two music module inputs")
    actual = tomllib.loads((output / "crates/dock-preview/Cargo.toml").read_text("utf-8"))["package"]["version"]
    if actual != version:
        raise ValueError("source product version mismatch")
    result.update(version=actual, changed_files=sorted(changed), source_file_count=len(entries))
    if target:
        result["build"] = replay.build(output, target)
    with receipt.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return {k: v for k, v in result.items() if k != "files_after"}


def run_tree(source, output, version, patch=None, patch_sha=PATCH_SHA, target=None):
    """Read the input only; copy every verified member before applying the patch."""
    source, output = replay.checked_path(source), replay.checked_path(output)
    receipt = output.parent / (output.name + "-replay.json")
    if (os.path.lexists(output) or os.path.lexists(receipt)
            or output.is_relative_to(source) or source.is_relative_to(output)):
        raise ValueError("source/output overlap or output/receipt already exists")
    if target is not None:
        target = replay.checked_path(target)
        if (os.path.lexists(target) or target.is_relative_to(source)
                or source.is_relative_to(target) or target.is_relative_to(output)
                or output.is_relative_to(target)):
            raise ValueError("target exists or overlaps source/output")
    pins = json.loads((HERE / "baselines.json").read_text("utf-8"))
    if version not in pins["versions"] or pins["patch_sha256"] != PATCH_SHA or patch_sha != PATCH_SHA:
        raise ValueError("unsupported version or untrusted patch SHA256")
    pin = pins["versions"][version]
    patch = HERE / "music-hidden-only.patch" if patch is None else Path(patch)
    replay.check_hash(patch, PATCH_SHA)
    before_files = replay.inventory(source)
    if len(before_files) != pin["file_count"] or replay.content_digest(before_files) != pin["source_digest"]:
        raise ValueError("published source inventory/digest mismatch")
    actual = tomllib.loads((source / "crates/dock-preview/Cargo.toml").read_text("utf-8"))["package"]["version"]
    if actual != version or any(before_files.get(n) != digest for n, digest in pin["before"].items()):
        raise ValueError("published source version/music inputs mismatch")
    before = {n: (source / n).read_text("utf-8") for n in (MEMBER, DEPENDENCIES)}
    output.mkdir(parents=True, exist_ok=False)
    for name, digest in before_files.items():
        destination = output / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / name, destination)
        replay.check_hash(destination, digest)
    replay.apply_patch(output, patch)
    after_files = replay.inventory(output)
    changed = sorted(n for n in before_files.keys() | after_files.keys()
                     if before_files.get(n) != after_files.get(n))
    if (set(before_files) != set(after_files) or changed != sorted([MEMBER, DEPENDENCIES])
            or any(after_files.get(n) != digest for n, digest in pin["after"].items())):
        raise ValueError("patched files differ from final two-file fix")
    after = {n: (output / n).read_text("utf-8") for n in (MEMBER, DEPENDENCIES)}
    scope = scope_check(before, after)
    if replay.inventory(source) != before_files:
        raise ValueError("input source changed during replay")
    result = {"schema": 2, "result": "PASS", "kind": "published-tree-hidden-music-fix-replay",
              "version": version, "publication_commit": pin["publication_commit"],
              "base_commit": pin["base_commit"], "before_file_count": len(before_files),
              "before_source_digest": pin["source_digest"],
              "patch_sha256": PATCH_SHA, "changed_files": changed,
              "changed_file_sha256": {n: {"before": before_files[n], "after": after_files[n]} for n in changed},
              "after_source_digest": replay.content_digest(after_files),
              "unchanged_file_count": len(before_files) - 2,
              "source_input_unchanged": True, "scope": scope,
              "build_executed": target is not None}
    if target is not None:
        result["build"] = replay.build(output, target)
        if replay.inventory(output) != after_files or replay.inventory(source) != before_files:
            raise ValueError("source changed during offline build")
    with receipt.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    inputs = p.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--source-tree", type=Path)
    inputs.add_argument("--base-zip", type=Path)
    p.add_argument("--base-zip-sha256")
    p.add_argument("--base-manifest", type=Path)
    p.add_argument("--base-manifest-sha256")
    p.add_argument("--patch", type=Path, default=HERE / "music-hidden-only.patch")
    p.add_argument("--patch-sha256", default=PATCH_SHA)
    p.add_argument("--expected-version", required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--target", type=Path)
    a = p.parse_args()
    if a.source_tree:
        result = run_tree(a.source_tree, a.output, a.expected_version, a.patch, a.patch_sha256, a.target)
    else:
        if any(v is None for v in (a.base_zip_sha256, a.base_manifest, a.base_manifest_sha256)):
            p.error("ZIP replay requires its trusted SHA256 and manifest/SHA256")
        result = run(a.base_zip, a.base_zip_sha256, a.base_manifest, a.base_manifest_sha256,
                     a.patch, a.patch_sha256, a.output, a.expected_version, a.target)
    print(json.dumps(result, ensure_ascii=False))
