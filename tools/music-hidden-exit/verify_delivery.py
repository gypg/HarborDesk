"""Read back the exact submit whitelist and UTF-8 SHA256SUMS; write no files."""
import sys
sys.dont_write_bytecode = True
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re

PREFIX = "tools/music-hidden-exit/"


def safe_name(name):
    p = PurePosixPath(name)
    if (not name or p.is_absolute() or "\\" in name or ":" in name
            or any(v in ("", ".", "..") for v in name.split("/"))):
        raise ValueError("unsafe delivery member")
    return name


def verify(root):
    root = Path(root)
    white = (root / "SUBMIT-WHITELIST.txt").read_text("utf-8").splitlines()
    names = []
    for line in white:
        if not line.startswith(PREFIX):
            raise ValueError("whitelist escapes allowed tool directory")
        names.append(safe_name(line[len(PREFIX):]))
    if len(names) != len(set(n.casefold() for n in names)):
        raise ValueError("duplicate whitelist member")
    actual = {p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()}
    if set(names) != actual:
        raise ValueError("delivery membership differs from exact whitelist")
    sums = {}
    for line in (root / "SHA256SUMS").read_text("utf-8").splitlines():
        match = re.fullmatch(r"([a-f0-9]{64})  (.+)", line)
        if match is None:
            raise ValueError("invalid UTF-8 checksum line")
        digest, name = match.groups()
        name = safe_name(name)
        if name in sums:
            raise ValueError("duplicate checksum member")
        sums[name] = digest
    if set(sums) != actual - {"SHA256SUMS"}:
        raise ValueError("checksum membership differs from whitelist")
    for name, expected in sums.items():
        if hashlib.sha256((root / name).read_bytes()).hexdigest() != expected:
            raise ValueError("delivery member SHA256 mismatch: " + name)
    return {"schema": 1, "result": "PASS", "whitelisted_files": len(names),
            "hashes_verified": len(sums), "root": PREFIX.rstrip("/")}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, default=Path(__file__).resolve().parent)
    a = p.parse_args()
    print(json.dumps(verify(a.root), ensure_ascii=False))
