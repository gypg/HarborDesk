"""Standalone hash-pinned source-only ZIP extraction for preview45."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import stat
import zipfile

ZIP_BYTES = 0
ZIP_SHA = "@SOURCE_ZIP_SHA@"
TREE_SHA = "@SOURCE_TREE_SHA@"
FILES = 0
VERSION = "@VERSION_TEXT@"


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def inventory(root: Path) -> dict[str, str]:
    rows = {}
    for path in root.rglob("*"):
        meta = path.lstat()
        if path.is_symlink() or getattr(meta, "st_file_attributes", 0) & 0x400:
            raise ValueError("source-only tree contains a reparse point: " + str(path))
        if stat.S_ISREG(meta.st_mode):
            rows[path.relative_to(root).as_posix()] = sha(path.read_bytes())
    return rows


def tree_digest(rows: dict[str, str]) -> str:
    encoded = json.dumps(sorted(rows.items()), ensure_ascii=False,
                         separators=(",", ":")).encode("utf-8")
    return sha(encoded)


def unpack(archive: Path, output: Path) -> dict:
    if output.exists() or not output.parent.is_dir():
        raise ValueError("source-only output must be a new directory under an existing parent")
    if archive.stat().st_size != ZIP_BYTES:
        raise ValueError("source ZIP length mismatch")
    raw = archive.read_bytes()
    if sha(raw) != ZIP_SHA:
        raise ValueError("source ZIP SHA256 mismatch")
    output.mkdir()
    with zipfile.ZipFile(archive) as package:
        infos = package.infolist()
        names = [item.filename for item in infos]
        folded = {name.casefold() for name in names}
        if len(names) != FILES or len(folded) != FILES:
            raise ValueError("source ZIP member count or uniqueness mismatch")
        for item in infos:
            name = PurePosixPath(item.filename)
            if (len(name.parts) < 2 or name.parts[0] != "HarborDesk"
                    or name.is_absolute() or ".." in name.parts
                    or name.as_posix() != item.filename
                    or any(char in item.filename for char in ("\\", ":"))
                    or not stat.S_ISREG(item.external_attr >> 16)):
                raise ValueError("unsafe source ZIP member: " + item.filename)
            target = output.joinpath(*name.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(package.read(item))
    source = output / "HarborDesk"
    rows = inventory(source)
    if len(rows) != FILES or tree_digest(rows) != TREE_SHA:
        raise ValueError("extracted frozen source identity mismatch")
    result = {"schema": 1, "passed": True, "kind": "preview45_source_only_rebuild",
              "version": VERSION, "files": FILES, "tree": TREE_SHA,
              "zip_bytes": ZIP_BYTES, "zip_sha256": ZIP_SHA,
              "source_only": True, "cargo_started": False}
    with (output / "source-only-receipt.json").open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    print(json.dumps(unpack(args.archive.resolve(strict=True), args.output.resolve()),
                     ensure_ascii=False))
