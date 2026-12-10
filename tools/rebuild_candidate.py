"""Rebuild an immutable candidate commit offline in an empty target and compare the EXE."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tomllib
import zipfile
from pathlib import Path, PurePosixPath
from workspace_members import require_members

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def check_tree(z, commit):
    if z.comment.decode("ascii") != commit or z.testzip():
        raise ValueError("source archive does not match commit")
    require_members(z.read("Cargo.toml"), z.namelist())
    for item in z.infolist():
        path = PurePosixPath(item.filename)
        if (
            path.is_absolute()
            or ".." in path.parts
            or ":" in item.filename
            or "\\" in item.filename
            or (item.external_attr >> 16) & 0o170000 not in (0, 0o100000, 0o040000)
        ):
            raise ValueError(f"invalid source entry: {item.filename}")


def rebuild(commit, candidate, output):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("pass the full product commit SHA")
    found = subprocess.check_output(
        ["git", "rev-parse", "--verify", commit + "^{commit}"], cwd=ROOT, text=True
    ).strip()
    if found != commit:
        raise ValueError("expected an immutable commit (not a tag object)")
    shell = shutil.which("pwsh") or shutil.which("powershell")
    if not shell or os.name != "nt":
        raise OSError("rebuilding the public x64 EXE requires Windows and PowerShell")
    candidate = candidate.resolve(strict=True)
    output = output.resolve()
    output.mkdir(parents=False, exist_ok=False)
    archive, src, target = (
        output / s for s in ("source.zip", "source", "clean-target")
    )
    subprocess.run(
        ["git", "archive", "--format=zip", "-o", str(archive), commit],
        cwd=ROOT,
        check=True,
    )
    with zipfile.ZipFile(archive) as z:
        check_tree(z, commit)
        z.extractall(src)
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    with (output / "build.log").open("wb") as log:
        subprocess.run(
            [
                shell,
                "-NonInteractive",
                "-File",
                str(src / "tools/build-public.ps1"),
                "-Offline",
            ],
            cwd=src,
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            check=True,
            timeout=1200,
        )
    binary = target / "x86_64-pc-windows-msvc/release/HarborDock.exe"
    args = dict(encoding="utf8", creationflags=subprocess.CREATE_NO_WINDOW, timeout=10)
    a, b = digest(candidate), digest(binary)
    with (src / "crates/dock-preview/Cargo.toml").open("rb") as f:
        version = "HarborDesk Dock " + tomllib.load(f)["package"]["version"]
    first = subprocess.check_output([str(candidate), "--version"], **args).strip()
    second = subprocess.check_output([str(binary), "--version"], **args).strip()
    report = dict(
        source_commit=commit,
        source_archive_sha256=digest(archive),
        candidate=a,
        fresh=b,
        version=version,
        version_matches=(first == second == version),
        identical=(a == b),
    )
    (output / "result.json").write_bytes(
        (json.dumps(report, indent=2) + "\n").encode("utf8")
    )
    if not (report["version_matches"] and report["identical"]):
        raise ValueError(f"clean rebuild mismatch; see {output / 'result.json'}")
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("commit")
    p.add_argument("exe", type=Path)
    p.add_argument("new_output_directory", type=Path)
    a = p.parse_args()
    print(json.dumps(rebuild(a.commit, a.exe, a.new_output_directory), indent=2))
