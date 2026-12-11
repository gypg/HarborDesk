"""Build the staged product tree without including uncommitted work from a subsequent milestone."""

import argparse
import json
import os
import shutil
import subprocess
import zipfile
from pathlib import Path

from freeze_candidate import sha
from rebuild_candidate import ROOT, check_tree


def build(out, target):
    out, target = out.resolve(), target.resolve()
    out.mkdir(exist_ok=False, parents=True)
    tree = subprocess.check_output(["git", "write-tree"], cwd=ROOT, text=True).strip()
    src, archive = out / "source", out / "source.zip"
    subprocess.run(
        ["git", "archive", "--format=zip", "-o", archive, tree], cwd=ROOT, check=True
    )
    with zipfile.ZipFile(archive) as z:
        check_tree(z, "")  # A Git tree archive has no commit comment.
        z.extractall(src)
    with (out / "build.log").open("xb") as log:
        subprocess.run(
            ["cargo", "build", "--offline", "--locked", "-p", "harbor-dock-preview"],
            env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
            cwd=src,
            stdout=log,
            stderr=subprocess.STDOUT,
            timeout=600,
            check=True,
        )
    exe = out / "HarborDock.exe"
    shutil.copyfile(target / "debug/HarborDock.exe", exe)
    title = subprocess.check_output(
        [exe, "--version"], text=True, encoding="utf8", timeout=10
    ).strip()
    record = {"staged_tree": tree, "version": title, "debug_exe_sha256": sha(exe)}
    (out / "build.json").write_text(
        json.dumps(record, indent=2) + "\n", encoding="utf8"
    )
    print(json.dumps(record))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("target", type=Path)
    a = p.parse_args()
    build(a.out, a.target)
