#!/usr/bin/env python3
"""显式复制自含载体，绑定全部成员和 SHA256；不包含本地 attempt/输入路径。"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import zipfile

sys.dont_write_bytecode = True
from contracts import need, file_sha, sha, save_new, load, inventory

HERE = Path(__file__).resolve().parent
FILES = ("publication.py", "contracts.py", "git_release.py", "transport.py", "make_spec.py", "bundle.py",
         "evidence.py", "audit_inputs.py", "test_publication.py", "README.md", "spec.schema.json", "artifact-evidence.schema.json",
         "spec-request45.example.json", "reference-audit.json", "support/private_desktop.py", "support/binding.json")


def create(out):
    out = Path(out).resolve()
    need(not out.exists() and out != HERE, "要求新载体目录")
    out.mkdir(parents=True)
    rows = {}
    for name in FILES:
        raw = (HERE / name).read_bytes()
        target = out / name
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as stream:
            stream.write(raw)
        rows[name] = sha(raw)
    save_new(out / "carrier-manifest.json", {"schema": 1, "kind": "standalone_publication45_48_carrier",
                                           "files": rows, "requires": "Python 3.11+; installed Git; Windows x64 for run",
                                           "operator_paths_embedded": False})
    archive = out.with_name(out.name + ".zip")
    need(not archive.exists(), "载体 ZIP 已存在")
    with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as package:
        for name in (*FILES, "carrier-manifest.json"):
            package.write(out / name, name)
    result = {"schema": 1, "passed": True, "carrier": str(out), "archive": str(archive),
              "members": len(FILES) + 1, "sha256": file_sha(archive)}
    save_new(out.with_name(out.name + "-verified.json"), result)
    return result


def verify(root):
    root = Path(root).resolve()
    manifest = load(root / "carrier-manifest.json")
    need(manifest.get("kind") == "standalone_publication45_48_carrier" and set(manifest["files"]) == set(FILES),
         "载体成员契约不符")
    actual = inventory(root)
    actual.pop("carrier-manifest.json")
    need(actual == manifest["files"], "载体文件集合/字节不符")
    return {"passed": True, "members": len(actual) + 1, "carrier": str(root)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("create").add_argument("--out", type=Path, required=True)
    sub.add_parser("verify").add_argument("--root", type=Path, required=True)
    opts = parser.parse_args()
    print(json.dumps(create(opts.out) if opts.command == "create" else verify(opts.root), ensure_ascii=False))
