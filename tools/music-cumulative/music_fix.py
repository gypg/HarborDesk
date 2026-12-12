"""Apply the pinned public two-file music fix to a caller-owned fresh source tree."""
import argparse
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import threading
import tomllib

from music_cumulative_contract import (AFTER, BEFORE, HERE, PATCH_SHA256, PUBLIC_SUMMARY_SHA256,
                                       checked_path, content_digest, digest, public_files, regular_bytes)

_APPLY_LOCK = threading.Lock()


def inventory(source):
    source = checked_path(source)
    if not source.is_dir():
        raise ValueError("source must be a directory")
    files = {}
    def visit(directory):
        # The ancestry is checked once, then every child is inspected without
        # following links. Avoid restatting every ancestor for every tree file.
        with os.scandir(directory) as entries:
            for entry in entries:
                # Windows DirEntry's cached stat can report st_nlink == 0;
                # lstat obtains the real link count required by this contract.
                info = Path(entry.path).lstat()
                if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
                    raise ValueError("reparse point or symlink refused")
                if stat.S_ISDIR(info.st_mode):
                    visit(Path(entry.path))
                elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                    files[Path(entry.path).relative_to(source).as_posix()] = digest(Path(entry.path).read_bytes())
                else:
                    raise ValueError("source member must be a regular file with one link")
    visit(source)
    return dict(sorted(files.items()))


def _patch_parts(patch):
    """Extract exact context replacements from this pinned, two single-hunk diff."""
    result, member, old, new = {}, None, [], []
    in_hunk = False
    for line in patch.splitlines(keepends=True):
        if line.startswith(b"--- a/"):
            if member is not None:
                result[member] = (b"".join(old), b"".join(new))
            member = line[6:].strip().decode("utf-8")
            if member in result or member not in BEFORE:
                raise ValueError("unexpected or repeated patch member")
            old, new, in_hunk = [], [], False
        elif line.startswith(b"+++ b/"):
            if line[6:].strip().decode("utf-8") != member:
                raise ValueError("patch rename refused")
        elif line.startswith(b"@@ "):
            if in_hunk or not re.fullmatch(rb"@@ -\d+,\d+ \+\d+,\d+ @@\n", line):
                raise ValueError("unsupported patch hunk")
            in_hunk = True
        elif in_hunk and line[:1] in (b" ", b"-", b"+"):
            if line[:1] != b"+":
                old.append(line[1:])
            if line[:1] != b"-":
                new.append(line[1:])
        else:
            raise ValueError("unsupported patch content")
    if member is not None:
        result[member] = (b"".join(old), b"".join(new))
    if set(result) != set(BEFORE):
        raise ValueError("patch must contain exactly the two music inputs")
    return result


def _plan(source):
    patch = public_files(["music-hidden-only.patch"])["music-hidden-only.patch"]
    if digest(patch) != PATCH_SHA256:
        raise ValueError("untrusted music patch")
    before = {name: regular_bytes(source / name) for name in BEFORE}
    if {name: digest(data) for name, data in before.items()} != BEFORE:
        raise ValueError("music input SHA256 mismatch; only original .31 inputs are accepted")
    after = {}
    for name, (old, new) in _patch_parts(patch).items():
        if not old or before[name].count(old) != 1:
            raise ValueError("music patch context is not unique")
        after[name] = before[name].replace(old, new, 1)
    if {name: digest(data) for name, data in after.items()} != AFTER:
        raise ValueError("patched music SHA256 mismatch")
    return before, after


def _stamp(path):
    info = path.stat()
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns


def _write_stage(path, data, mode):
    with path.open("xb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    path.chmod(mode)


def _replace(staged, destination):
    os.replace(staged, destination)


def apply_into(source: str | Path, dry_run: bool = False) -> dict:
    """Return a path-free dict; reject unknown/already-fixed input hashes.

    The caller owns an inactive, fresh tree and serializes other writers. This
    function builds nothing and writes no receipt into it. Each replacement is
    atomic; an error rolls back this call's replacements without overwriting a
    different writer's bytes. Dry run performs no filesystem writes.
    """
    if type(dry_run) is not bool:
        raise ValueError("dry_run must be bool")
    source = checked_path(source)
    if HERE.is_relative_to(source):
        raise ValueError("use a fresh tree separate from this tool checkout")
    with _APPLY_LOCK:
        before_files = inventory(source)
        before, after = _plan(source)
        stamps = {name: _stamp(source / name) for name in BEFORE}
        product = source / "crates/dock-preview/Cargo.toml"
        version = tomllib.loads(regular_bytes(product).decode("utf-8"))["package"]["version"]
        if not isinstance(version, str) or not re.fullmatch(
                r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version):
            raise ValueError("invalid source product version")
        planned = dict(before_files, **AFTER)
        if any(before_files.get(name) != BEFORE[name] for name in BEFORE):
            raise ValueError("source changed while planning")
        if not dry_run:
            installed = []
            # Sibling staging is on the destination volume, outside the input
            # inventory. No temporary or backup member enters the source tree.
            with tempfile.TemporaryDirectory(prefix=".music-cumulative-", dir=source.parent) as temp:
                stage = Path(temp)
                modes = {name: stat.S_IMODE((source / name).stat().st_mode) for name in BEFORE}
                for index, name in enumerate(BEFORE):
                    _write_stage(stage / f"old-{index}", before[name], modes[name])
                    _write_stage(stage / f"new-{index}", after[name], modes[name])
                try:
                    if inventory(source) != before_files:
                        raise ValueError("source changed before apply")
                    for index, name in enumerate(BEFORE):
                        target = checked_path(source / name)
                        if regular_bytes(target) != before[name] or _stamp(target) != stamps[name]:
                            raise ValueError("music input changed during apply")
                        _replace(stage / f"new-{index}", target)
                        installed.append((index, name))
                    if inventory(source) != planned:
                        raise ValueError("source changed during apply")
                except BaseException:
                    blocked = []
                    for index, name in reversed(installed):
                        try:
                            target = checked_path(source / name)
                            if regular_bytes(target) != after[name]:
                                raise ValueError("different writer owns current bytes")
                            _replace(stage / f"old-{index}", target)
                        except (OSError, ValueError):
                            blocked.append(name)
                    if blocked:
                        raise ValueError("apply failed; rollback refused changed inputs: " + ", ".join(blocked)) from None
                    raise
        elif inventory(source) != before_files:
            raise ValueError("source changed during dry run")
        return {"schema": 1, "result": "PASS", "kind": "cumulative-hidden-music-fix",
                "dry_run": dry_run, "applied": not dry_run, "source_version": version,
                "patch_sha256": PATCH_SHA256, "public_summary_sha256": PUBLIC_SUMMARY_SHA256,
                "source_file_count": len(before_files), "before_source_digest": content_digest(before_files),
                "after_source_digest": content_digest(planned), "changed_files": sorted(BEFORE),
                "changed_file_sha256": {name: {"before": BEFORE[name], "after": AFTER[name]} for name in BEFORE},
                "other_file_count": len(before_files) - 2, "other_files_unchanged": True,
                "source_receipt_written": False, "build_executed": False}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    print(json.dumps(apply_into(args.source, args.dry_run), ensure_ascii=False))
