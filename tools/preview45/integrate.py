"""Apply exactly the sealed preview45 whitelist, preserving three W input tools."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import os
import uuid


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream,"sha256").hexdigest()


def main(delivery: Path, worktree: Path, out: Path, apply: bool=False) -> dict:
    delivery, worktree, out = delivery.resolve(strict=True), worktree.resolve(strict=True), out.resolve()
    if out.exists(): raise ValueError("integration receipt must be new")
    value=json.loads(delivery.read_bytes())
    if value.get("passed") is not True: raise ValueError("delivery is not passed")
    rows=[]
    for row in value["source_whitelist"]:
        rows.append(dict(path=row["path"],source=row["source"],sha256=row["new_sha256"],
                         base_sha256=row["base_sha256"],bytes=row["bytes"]))
    for row in value["download_archives"]:
        rows.append(dict(path=row["target_path"],source=row["path"],sha256=row["sha256"],
                         base_sha256=None,bytes=row["bytes"]))
    names=[row["path"].casefold() for row in rows]
    if len(names)!=len(set(names)): raise ValueError("duplicate target path")
    for protected in value["protected_worktree_inputs"]:
        if sha(worktree / protected["path"])!=protected["sha256"]:
            raise ValueError("protected input changed: "+protected["path"])
    for row in rows:
        parts=PurePosixPath(row["path"])
        if parts.is_absolute() or ".." in parts.parts or any(x in row["path"] for x in ("\\",":")):
            raise ValueError("unsafe target")
        target=worktree.joinpath(*parts.parts)
        if not target.resolve().is_relative_to(worktree): raise ValueError("target outside worktree")
        if sha(row["source"])!=row["sha256"]: raise ValueError("source hash mismatch: "+row["path"])
        if target.exists():
            current=sha(target)
            if current not in (row["sha256"],row["base_sha256"]):
                raise ValueError("target has an unrelated change: "+row["path"])
        elif row["base_sha256"] is not None:
            raise ValueError("expected base target missing: "+row["path"])
    out.mkdir()
    for row in rows:
        target=worktree/row["path"]
        row["before_sha256"]=sha(target) if target.is_file() else None
        if apply and row["before_sha256"]!=row["sha256"]:
            target.parent.mkdir(parents=True,exist_ok=True)
            if target.exists():
                backup=out/"backups"/row["path"]
                backup.parent.mkdir(parents=True,exist_ok=True)
                backup.write_bytes(target.read_bytes())
            temporary=target.with_name(target.name+".pending-"+uuid.uuid4().hex)
            with temporary.open("xb") as stream:
                stream.write(Path(row["source"]).read_bytes());stream.flush();os.fsync(stream.fileno())
            if sha(temporary)!=row["sha256"]: raise ValueError("temporary file hash mismatch")
            os.replace(temporary,target)
        row["after_sha256"]=sha(target) if target.is_file() else None
    if apply and not all(row["after_sha256"]==row["sha256"] for row in rows):
        raise ValueError("integration readback failed")
    result=dict(schema=1,passed=True,applied=apply,delivery_sha256=sha(delivery),worktree=str(worktree),
                exact_paths=rows,protected_inputs_preserved=True,git_operations=False)
    (out/"verified.json").write_text(json.dumps(result,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    return result


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ("delivery","worktree","out"):parser.add_argument(name,type=Path)
    parser.add_argument("--apply",action="store_true")
    args=parser.parse_args()
    result=main(args.delivery,args.worktree,args.out,args.apply)
    print(json.dumps(dict(passed=True,applied=result["applied"],paths=len(result["exact_paths"])),ensure_ascii=False))
