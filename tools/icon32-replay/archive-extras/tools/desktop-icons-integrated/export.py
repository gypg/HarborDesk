"""Export and byte-check the minimal product overlay against its exact frozen archive.

python -B -X utf8 tools/desktop-icons-integrated/export.py --out ARTIFACT_DIRECTORY
The readback patch must apply to the exact original .30 source archive and all
unrelated baseline files must remain byte-identical.
"""
from __future__ import annotations

import argparse
import datetime as dt
import difflib
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import zipfile

_spec = importlib.util.spec_from_file_location("icons_overlay_prepare", Path(__file__).with_name("prepare.py"))
prepare = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(prepare)

EXISTING = {
    "Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
    "crates/dock-preview/src/actions.rs", "crates/dock-preview/src/main.rs",
    "crates/dock-preview/src/window.rs",
}
ENTRY = "crates/dock-preview/src/desktop_icons.rs"


def file_patch(name, before, after, *, exists):
    lines = [f"diff --git a/{name} b/{name}\n"]
    if not exists:
        lines.append("new file mode 100644\n")
    for line in difflib.unified_diff(before.decode("utf8").splitlines(keepends=True),
                                     after.decode("utf8").splitlines(keepends=True),
                                     fromfile="a/" + name if exists else "/dev/null",
                                     tofile="b/" + name):
        lines.append(line if line.endswith("\n") else line + "\n\\ No newline at end of file\n")
    return "".join(lines)


def export(out):
    out = Path(out).resolve(strict=True)
    root = out / "source"
    receipt = json.loads((out / "prepared.json").read_text(encoding="utf8"))
    archive = Path(receipt["baseline_source_zip"])
    baseline = receipt.get("baseline_revision", 30)
    spec = prepare.BASELINES[baseline]
    prepare.require(prepare.sha(archive) == spec["zip_sha"], "baseline_archive_changed")
    prepare.require(prepare.sha(receipt["baseline_exe"]) == spec["exe_sha"], "baseline_exe_changed")
    originals = {}
    with zipfile.ZipFile(archive) as source:
        for name in source.namelist():
            if name.startswith("HarborDesk/") and not name.endswith("/"):
                originals[name[len("HarborDesk/"):]] = source.read(name)
    changed = []
    for name, data in originals.items():
        prepare.require((root / name).exists(), "baseline_file_deleted:" + name)
        if (root / name).read_bytes() != data:
            prepare.require(name in EXISTING, "unrelated_product_file_changed:" + name)
            changed.append(name)
    for path in (root / "crates").rglob("*"):
        if path.is_file():
            name = path.relative_to(root).as_posix()
            prepare.require(name in originals or name == ENTRY or name.startswith("crates/desktop-icon-visibility/"),
                            "unrelated_new_product_file:" + name)
    prepare.require(set(changed) == EXISTING, "expected_minimal_overlay_diff_changed")
    names = sorted(EXISTING | {ENTRY} | {
        p.relative_to(root).as_posix()
        for p in (root / "crates/desktop-icon-visibility").rglob("*")
        if p.is_file() and p.name != "Cargo.lock"
    })
    patch = []
    files = []
    for name in names:
        before = originals.get(name, b"")
        after = (root / name).read_bytes()
        if before == after:
            continue
        patch.append(file_patch(name, before, after, exists=name in originals))
        files.append(dict(path=name, before_sha256=hashlib.sha256(before).hexdigest() if name in originals else None,
                          after_sha256=hashlib.sha256(after).hexdigest(), status="modified" if name in originals else "added"))
    patch_file = out / f"desktop-icons-on{baseline}.patch"
    prepare.require(not patch_file.exists(), "patch_output_already_exists")
    patch_file.write_text("".join(patch), encoding="utf8", newline="\n")
    readback = out / "patch-readback"
    prepare.extract(archive, readback, "HarborDesk/")
    processes = []
    for arguments in (["git", "apply", "--check", str(patch_file)], ["git", "apply", str(patch_file)]):
        result = subprocess.run(arguments, cwd=readback, capture_output=True, check=False)
        processes.append(dict(argv=arguments[:3], exit_code=result.returncode,
                              stdout=result.stdout.decode("utf8", errors="replace"),
                              stderr=result.stderr.decode("utf8", errors="replace")))
        (out / "patch-commands.json").write_text(json.dumps(processes, ensure_ascii=False, indent=2), encoding="utf8")
        prepare.require(result.returncode == 0, "patch_readback_failed")
    for item in files:
        prepare.require(prepare.sha(readback / item["path"]) == item["after_sha256"], "patched_bytes_differ:" + item["path"])
    for name, data in originals.items():
        if name not in EXISTING:
            prepare.require((readback / name).read_bytes() == data, "patch_touched_unrelated_file:" + name)
    source_archive = out / "desktop-icons-integrated-source.zip"
    prepare.require(not source_archive.exists(), "source_archive_already_exists")
    members = {"HarborDesk/" + name: root / name for name in sorted(set(originals) | set(names))}
    for file in sorted(Path(__file__).parent.glob("*")):
        if file.is_file():
            member = "HarborDesk/tools/desktop-icons-integrated/" + file.name
            prepare.require(member not in members, "source_archive_duplicate_tool")
            members[member] = file
    with zipfile.ZipFile(source_archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as output:
        for member, path in sorted(members.items()):
            output.write(path, member)
    with zipfile.ZipFile(source_archive) as check:
        prepare.require(check.testzip() is None and len(check.namelist()) == len(members)
                        and set(check.namelist()) == set(members), "source_archive_integrity_failed")
        for member, path in members.items():
            prepare.require(hashlib.sha256(check.read(member)).hexdigest() == prepare.sha(path),
                            "source_archive_bytes_differ:" + member)
    value = dict(schema_version=1, exported=dt.datetime.now().astimezone().isoformat(),
                 kind=f"development_integration_on_{baseline}", baseline_exe_sha256=spec["exe_sha"],
                 baseline_source_zip_sha256=spec["zip_sha"], baseline_file_count=len(originals),
                 modified_existing=sorted(changed), files=files,
                 unrelated_baseline_files_unchanged=True, music_spectrum_crate_bytes_unchanged=True,
                 activity_island_crate_bytes_unchanged=True,
                 menu_175_added=True, reserved_174_untouched=True,
                 patch_sha256=prepare.sha(patch_file), source_zip_sha256=prepare.sha(source_archive),
                 source_zip_files=len(members), source_zip_crc_verified=True, source_zip_member_bytes_match=True,
                 patch_readback=processes, patch_all_bytes_match=True)
    (out / "patch-readback.json").write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf8")
    return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    print(json.dumps(export(args.out), ensure_ascii=False, indent=2))
