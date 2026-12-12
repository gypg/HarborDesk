"""Pinned public music fix inputs; no checkout, network, build or Windows imports."""
import hashlib
import json
import os
from pathlib import Path
import stat

HERE = Path(__file__).resolve().parent
PUBLIC = HERE.parent / "music-hidden-exit"
PUBLIC_SUMMARY_SHA256 = "4dbab233cec47b25d157220a1697603a718ea9afe533d12baf04a096e32ceb9c"
PATCH_SHA256 = "589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73"
BEFORE = {
    "crates/music-panel/Cargo.toml": "ec899074581375b805bd4692ac13a86cfbdd14090cf7fc0b804ad9b638ea7024",
    "crates/music-panel/src/win32.rs": "3c5b22574099adb6a29b292f6a172959d7ae32aed1e53c9d92da1e592b90baa0",
}
AFTER = {
    "crates/music-panel/Cargo.toml": "2ff05a3b81221f4677d2378b6be57c362e730e9b0189bbbf0ee5b82f1d863bb1",
    "crates/music-panel/src/win32.rs": "852040fb15abcfbff1db04c4a78cf70a8af6a0b260caa0b41e51b0feda770e33",
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def content_digest(files):
    return digest(json.dumps(sorted(files.items()), ensure_ascii=False,
                             separators=(",", ":")).encode("utf-8"))


def checked_path(path, *, exists=True):
    path = Path(path)
    if ".." in path.parts:
        raise ValueError("parent traversal refused")
    path = Path(os.path.abspath(path))
    for part in reversed((path, *path.parents)):
        if os.path.lexists(part):
            info = part.lstat()
            if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
                raise ValueError("reparse point or symlink refused")
    if exists and not path.exists():
        raise ValueError("required input is missing")
    return path


def regular_bytes(path):
    path = checked_path(path)
    info = path.stat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError("input must be a regular file with one link")
    return path.read_bytes()


def public_files(names):
    """Read only exact bytes from the independently qualified 17-file public kit."""
    summary = regular_bytes(PUBLIC / "receipts/public-summary.json")
    if digest(summary) != PUBLIC_SUMMARY_SHA256:
        raise ValueError("public music summary SHA256 mismatch")
    pins = json.loads(summary)["public_payload_sha256"]
    result = {}
    for name in names:
        if name not in pins:
            raise ValueError("unregistered public helper")
        data = regular_bytes(PUBLIC / name)
        if digest(data) != pins[name]:
            raise ValueError("public music helper SHA256 mismatch: " + name)
        result[name] = data
    return result


def save_new(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
