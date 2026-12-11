"""Build the first frozen EXE from the immutable Git archive, not from concurrent uncommitted work."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tomllib
import zipfile
from pathlib import Path

from rebuild_candidate import ROOT, check_tree


def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def freeze(commit, out, cache):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("supply the full immutable product commit")
    identity = subprocess.check_output(
        ["git", "rev-parse", "--verify", commit + "^{commit}"], cwd=ROOT, text=True
    ).strip()
    if identity != commit:
        raise ValueError("not a product commit")
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    source = out / "source"
    archive = out / "source.zip"
    target = cache.resolve() if cache else out / "target"
    if target == source or target.is_relative_to(source):
        raise ValueError("build cache must be outside the immutable source")
    subprocess.run(
        ["git", "archive", "--format=zip", "-o", str(archive), commit],
        cwd=ROOT,
        check=True,
    )
    with zipfile.ZipFile(archive) as z:
        check_tree(z, commit)
        z.extractall(source)
    version = tomllib.loads(
        (source / "crates/dock-preview/Cargo.toml").read_text(encoding="utf8")
    )["package"]["version"]
    shell = shutil.which("pwsh") or shutil.which("powershell")
    assert shell
    with (out / "build.log").open("xb") as log:
        subprocess.run(
            [
                shell,
                "-NoProfile",
                "-NonInteractive",
                "-File",
                str(source / "tools/build-public.ps1"),
                "-Offline",
            ],
            cwd=source,
            env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
            stdout=log,
            stderr=subprocess.STDOUT,
            timeout=1200,
            check=True,
        )
    exe = out / "HarborDock.exe"
    shutil.copyfile(target / "x86_64-pc-windows-msvc/release/HarborDock.exe", exe)
    title = subprocess.check_output(
        [exe, "--version"], text=True, encoding="utf8", timeout=10
    ).strip()
    if title != f"HarborDesk Dock {version}":
        raise ValueError("archived manifest does not match frozen executable")
    result = dict(
        source_commit=commit,
        version=title,
        binary_sha256=sha(exe),
        source_archive_sha256=sha(archive),
    )
    (out / "freeze.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf8"
    )
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("commit")
    p.add_argument("out", type=Path)
    p.add_argument("--cache", type=Path)
    a = p.parse_args()
    print(json.dumps(freeze(a.commit, a.out, a.cache), indent=2))
