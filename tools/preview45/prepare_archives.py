"""Bind the independent source-only extractor and build the delivery-tools ZIP."""
from __future__ import annotations

import argparse
import ast
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import zipfile

from config import (
    SOURCE_FILES, SOURCE_NAME, SOURCE_TREE, TOOLS_NAME, VERSION_TEXT,
    digest, inventory, need, sha, tree_digest, write_json,
)
from package import source_archive

HERE = Path(__file__).resolve().parent
COPY = HERE.parents[1]
DOC = COPY / "docs" / "preview-45.md"


def bind_source_rebuilder(source_proof: dict, downloads: Path) -> tuple[Path, dict]:
    template = HERE / "rebuild_source.py"
    text = template.read_text(encoding="utf-8")
    replacements = {
        "ZIP_BYTES": str(source_proof["zip_bytes"]),
        "ZIP_SHA": repr(source_proof["zip_sha256"]),
        "TREE_SHA": repr(SOURCE_TREE),
        "FILES": str(SOURCE_FILES),
        "VERSION": repr(VERSION_TEXT),
    }
    for name, value in replacements.items():
        text, count = re.subn(r"^" + name + r"\s*=.*$",
                              lambda _match, n=name, v=value: n + " = " + v,
                              text, count=1, flags=re.M)
        need(count == 1, "source-only rebuilder identity anchor mismatch: " + name)
    ast.parse(text)
    script = downloads / "rebuild_source.py"
    with script.open("xb") as stream:
        stream.write(text.replace("\r\n", "\n").encode("utf-8"))
    return script, {"path": str(script), "sha256": sha(script),
                    "bytes": script.stat().st_size, "template_sha256": sha(template)}


def source_only_rebuild(script: Path, source_zip: Path, out: Path) -> dict:
    need(not out.exists() and out.parent.is_dir(), "source-only result must be a fresh external directory")
    out.mkdir()
    destination = out / "rebuilt-source-only"
    environment = {key: value for key, value in os.environ.items()
                   if not key.upper().startswith(("RUSTFLAGS", "CARGO", "RUSTC", "HARBOR"))}
    environment["PYTHONDONTWRITEBYTECODE"] = "1"
    command = [sys.executable, "-B", "-X", "utf8", str(script), str(source_zip), str(destination)]
    result = subprocess.run(command, cwd=out, env=environment, capture_output=True,
                            timeout=180, check=False)
    (out / "source-only.stdout.log").write_bytes(result.stdout)
    (out / "source-only.stderr.log").write_bytes(result.stderr)
    need(result.returncode == 0 and not result.stderr,
         f"source-only extractor returned {result.returncode}: {result.stderr.decode('utf-8', 'replace')}")
    proof_path = destination / "source-only-receipt.json"
    proof = json.loads(proof_path.read_bytes())
    rows = inventory(destination / "HarborDesk")
    need(proof["passed"] is True and proof["source_only"] is True
         and proof["cargo_started"] is False and proof["files"] == SOURCE_FILES
         and proof["tree"] == SOURCE_TREE and len(rows) == SOURCE_FILES
         and tree_digest(rows) == SOURCE_TREE,
         "independent source-only output identity mismatch")
    return {"schema": 1, "passed": True, "kind": "preview45_independent_source_only_rebuild",
            "command": command, "exit_code": result.returncode,
            "source_receipt": str(proof_path), "source_receipt_sha256": sha(proof_path),
            "files": len(rows), "tree": tree_digest(rows), "cargo_started": False,
            "source_zip_sha256": sha(source_zip)}


def tool_members(rebuilder: Path) -> dict[str, bytes]:
    need(DOC.is_file(), "preview45 product document is missing")
    files = {}
    for path in sorted(HERE.rglob("*")):
        if path.is_file():
            need("__pycache__" not in path.parts and path.suffix != ".pyc",
                 "generated Python cache entered delivery-tools")
            relative = path.relative_to(COPY).as_posix()
            files[relative] = path.read_bytes()
    files["rebuild_source.py"] = rebuilder.read_bytes()
    files["docs/preview-45.md"] = DOC.read_bytes()
    need(len(files) == len(set(name.casefold() for name in files)),
         "delivery-tools member names collide")
    return files


def write_tools_zip(files: dict[str, bytes], destination: Path) -> None:
    need(not destination.exists(), "delivery-tools ZIP already exists")
    with zipfile.ZipFile(destination, "x") as archive:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 13, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED,
                             compresslevel=9)
    with zipfile.ZipFile(destination) as archive:
        actual = {item.filename: digest(archive.read(item)) for item in archive.infolist()}
    expected = {name: digest(data) for name, data in files.items()}
    need(actual == expected, "delivery-tools ZIP member bytes differ from whitelist")


def main(downloads: Path, source_proof_path: Path, out: Path) -> dict:
    downloads = downloads.resolve(strict=True)
    source_proof_path = source_proof_path.resolve(strict=True)
    out = out.resolve()
    need(not out.exists() and out.parent.is_dir(), "archive preparation result must be new")
    out.mkdir()
    source_proof = json.loads(source_proof_path.read_bytes())
    source_zip = downloads / SOURCE_NAME
    need(source_proof["kind"] == "complete_preview45_source_archive"
         and source_proof["files"] == SOURCE_FILES and source_proof["tree"] == SOURCE_TREE
         and source_proof["zip_sha256"] == sha(source_zip),
         "source archive proof does not bind the current source ZIP")
    bound, bound_proof = bind_source_rebuilder(source_proof, downloads)
    source_only = source_only_rebuild(bound, source_zip, out / "source-only-1")
    files = tool_members(bound)
    tools_zip = downloads / TOOLS_NAME
    write_tools_zip(files, tools_zip)
    receipt = {
        "schema": 1, "passed": True, "kind": "preview45_delivery_archives",
        "source_archive": source_proof,
        "source_rebuilder": bound_proof,
        "source_only_rebuild": source_only,
        "delivery_tools": {"path": str(tools_zip), "sha256": sha(tools_zip),
                           "bytes": tools_zip.stat().st_size, "members": len(files),
                           "member_sha256": {name: digest(data) for name, data in sorted(files.items())}},
        "trial_archive": {"name": "HarborDock-preview45-44-trial-1.zip",
                          "source": "package verified the exact archive and both PowerShell hosts"},
        "release_qualification": False,
    }
    write_json(out / "archives.json", receipt)
    return receipt


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("downloads", "source_proof", "out"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    result = main(args.downloads, args.source_proof, args.out)
    print(json.dumps({"passed": result["passed"],
                      "source_zip_sha256": result["source_archive"]["zip_sha256"],
                      "tools_zip_sha256": result["delivery_tools"]["sha256"],
                      "tools_members": result["delivery_tools"]["members"],
                      "source_only_tree": result["source_only_rebuild"]["tree"]},
                     ensure_ascii=False), flush=True)
