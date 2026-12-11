"""Package a verified commit, verify its ZIP, then run the UI suite against the actual extracted EXE."""

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

from package_public import ROOT, package
from rebuild_distributed_source import _check_archive_paths, _extract_source, inspect_source_zip

SUITES = (
    "qualify_series.py",
    "qualify_tray_bookmarks.py",
    "qualify_edge_startup.py",
    "qualify_subtasks.py",
    "qualify_music.py",
    "qualify_desktop.py",
    "qualify_lyrics.py",
    "qualify_appearance.py",
    "qualify_performance.py",
    "qualify_updates.py",
)


def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(commit, frozen, previous, release, output, suite):
    frozen, previous = frozen.resolve(strict=True), previous.resolve(strict=True)
    release, output = release.resolve(), output.resolve()
    package(commit, frozen, release, candidate=True)
    sums = {}
    for line in (release / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines():
        expected, name = line.split("  ", 1)
        assert Path(name).name == name and sha(release / name) == expected
        sums[name] = expected
    assert len(sums) == 2
    (portable,) = release.glob("*-windows-x64-candidate.zip")
    shell = shutil.which("pwsh") or shutil.which("powershell")
    dest = release / "portable"
    subprocess.run(
        [
            shell,
            "-NoProfile",
            "-NonInteractive",
            "-File",
            ROOT / "tools/verify-portable.ps1",
            portable,
            sums[portable.name],
        ],
        check=True,
        timeout=35,
    )
    dest.mkdir(exist_ok=False)
    with zipfile.ZipFile(portable) as z:
        assert z.comment.decode("ascii") == commit and z.testzip() is None
        z.extractall(dest)
    exe = dest / "HarborDock.exe"
    digest = sha(exe)
    proof = json.loads((dest / "docs/verification.json").read_bytes())
    assert digest == sha(frozen) == proof["binary_sha256"]
    # Execute the tests the recipient actually got. The development worktree
    # can already contain changes for the next candidate.
    (source_zip,) = release.glob('*-source-candidate.zip')
    details = inspect_source_zip(source_zip, sums[source_zip.name], commit, digest)
    with zipfile.ZipFile(source_zip) as archive:
        entries = _check_archive_paths(archive)
    source_root = _extract_source(source_zip, entries, details['root_name'], release / 'source')
    subprocess.run(
        [
            sys.executable,
            "-B",
            "-X",
            "utf8",
            source_root / "tools" / suite,
            exe,
            previous,
            output,
        ],
        check=True,
        timeout=480,
    )
    result = json.loads((output / "summary.json").read_bytes())
    assert (
        result["passed"]
        and result["exe_sha256"] == digest
        and result["previous_sha256"] == sha(previous)
    )
    receipt = {
        "verification_commit": commit,
        "product_commit": proof["product_source_commit"],
        "exe_sha256": digest,
        "archives": sums,
        "actual_extraction": True,
        "tested_previous_sha256": result["previous_sha256"],
        "passed_cases": sorted(result["cases"]),
    }
    with (output / "portable-receipt.json").open("x", encoding="utf8") as f:
        json.dump(receipt, f, indent=2)
        f.write("\n")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("commit")
    for name in ("frozen", "previous", "release", "output"):
        p.add_argument(name, type=Path)
    p.add_argument("--suite", choices=SUITES, required=True)
    a = p.parse_args()
    run(a.commit, a.frozen, a.previous, a.release, a.output, a.suite)
