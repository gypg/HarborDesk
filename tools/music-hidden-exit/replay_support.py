"""Verify an exact baseline ZIP/manifest, apply integration.patch in a NEW tree.

Build only HarborDock and its dependency graph, offline, locked, with -j2.
Public receipts contain hashes, versions and relative member names.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import zipfile


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def check_hash(path, expected):
    if not re.fullmatch("[0-9a-f]{64}", expected or "") or sha(path) != expected:
        raise ValueError("trusted SHA256 mismatch: " + Path(path).name)


def member_name(name):
    p = PurePosixPath(name)
    if (not name or "\\" in name or name.startswith("/") or ":" in name
            or any(v in ("", ".", "..") for v in name.rstrip("/").split("/"))
            or any(ord(c) < 32 for c in name)):
        raise ValueError("unsafe ZIP member")
    reserved = {"CON", "PRN", "AUX", "NUL", *(f"COM{i}" for i in range(1, 10)),
                *(f"LPT{i}" for i in range(1, 10))}
    for part in p.parts:
        if (part.endswith((".", " ")) or part.split(".")[0].upper() in reserved
                or any(c in '<>"|?*' for c in part)):
            raise ValueError("unsafe ZIP member")
    return p


def checked_path(path):
    path = Path(os.path.abspath(path))
    for ancestor in reversed((path, *path.parents)):
        if not os.path.lexists(ancestor):
            continue
        info = ancestor.lstat()
        if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
            raise ValueError("reparse point refused")
    return path


def inventory(root):
    root = checked_path(root)
    result = {}
    def visit(directory):
        for p in sorted(directory.iterdir()):
            info = p.lstat()
            if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
                raise ValueError("source reparse point refused")
            if p.parent == root and p.name == ".git":
                continue  # Git metadata is not part of a published source inventory.
            if p.is_dir():
                visit(p)
            elif stat.S_ISREG(info.st_mode):
                result[p.relative_to(root).as_posix()] = sha(p)
            else:
                raise ValueError("non-regular source member refused")
    visit(root)
    return dict(sorted(result.items()))


def content_digest(files):
    data = json.dumps(sorted(files.items()), ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def apply_patch(output, patch):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
    env["GIT_CEILING_DIRECTORIES"] = str(output)
    for flags in (["--check"], []):
        result = subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn",
                                 *flags, str(Path(patch).resolve())], cwd=output, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        if result.returncode:
            raise ValueError("patch does not apply to verified source")


def prepare(archive, archive_sha, manifest, manifest_sha, patch, patch_sha, output):
    for path, expected in ((archive, archive_sha), (manifest, manifest_sha), (patch, patch_sha)):
        check_hash(path, expected)
    output = checked_path(output)
    if os.path.lexists(output):
        raise ValueError("output already exists")
    proof = json.loads(Path(manifest).read_text("utf-8"))
    entries = proof["files"] if "files" in proof else [{"path": k, "sha256": v} for k, v in proof.items()]
    expected_files = {e["path"]: e["sha256"] for e in entries}
    if len(expected_files) != len(entries) or not expected_files:
        raise ValueError("invalid baseline manifest")
    for n in expected_files:
        member_name(n)
    with zipfile.ZipFile(archive) as z:
        for entry in z.infolist():
            member_name(entry.filename)
            if (entry.external_attr >> 16) & 0o170000 == 0o120000:
                raise ValueError("ZIP symlink refused")
        members = [i for i in z.infolist() if not i.is_dir()]
        names = [str(member_name(i.filename)) for i in members]
        if len({n.casefold() for n in names}) != len(names):
            raise ValueError("duplicate ZIP member")
        roots = {n.split("/")[0] for n in names}
        prefix = "HarborDesk/" if roots == {"HarborDesk"} else ""
        normalized = {n[len(prefix):]: i for n, i in zip(names, members)}
        if set(normalized) != set(expected_files):
            raise ValueError("baseline ZIP membership mismatch")
        for n, i in normalized.items():
            if (i.external_attr >> 16) & 0o170000 == 0o120000:
                raise ValueError("ZIP symlink refused")
            if i.file_size > 32 * 1024 * 1024:
                raise ValueError("oversize baseline member")
            if hashlib.sha256(z.read(i)).hexdigest() != expected_files[n]:
                raise ValueError("baseline member hash mismatch: " + n)
        output.mkdir(parents=True)
        for n, i in normalized.items():
            p = output / n
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(z.read(i))
    apply_patch(output, patch)
    return {"result": "PASS", "baseline_zip_sha256": archive_sha, "baseline_manifest_sha256": manifest_sha,
            "integration_patch_sha256": patch_sha, "files_after": inventory(output)}


def build(source, target):
    target = Path(target).resolve()
    if target.exists():
        raise ValueError("build target already exists")
    target.mkdir(parents=True)
    command = ["cargo", "build", "--offline", "--locked", "-j2", "-p", "harbor-dock-preview"]
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    with (target / "build.log").open("xb") as log:
        subprocess.run(command, cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    return {"command": command, "exe_sha256": sha(target / "debug/HarborDock.exe")}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base-zip", required=True, type=Path)
    p.add_argument("--base-zip-sha256", required=True)
    p.add_argument("--base-manifest", required=True, type=Path)
    p.add_argument("--base-manifest-sha256", required=True)
    p.add_argument("--patch", required=True, type=Path)
    p.add_argument("--patch-sha256", required=True)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--target", type=Path)
    a = p.parse_args()
    receipt = a.output.resolve().parent / (a.output.name + "-replay.json")
    if receipt.exists():
        p.error("replay receipt already exists")
    result = prepare(a.base_zip, a.base_zip_sha256, a.base_manifest, a.base_manifest_sha256,
                     a.patch, a.patch_sha256, a.output)
    if a.target:
        result["build"] = build(a.output, a.target)
    with receipt.open("x", encoding="utf-8") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
    print(json.dumps({k: v for k, v in result.items() if k != "files_after"}, ensure_ascii=False))
