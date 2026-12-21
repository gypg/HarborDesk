"""按回执逐文件校验并重放 .29 私有桌面测试修复；默认只检查输入。"""
from pathlib import Path, PurePosixPath
import argparse
from datetime import datetime
import hashlib
import json
import os
import uuid


def sha(data):
    return hashlib.sha256(data).hexdigest()


def child(root, relative):
    name = PurePosixPath(relative)
    if name.is_absolute() or ".." in name.parts or ":" in relative or "\\" in relative:
        raise ValueError(f"invalid relative path: {relative}")
    target = root.joinpath(*name.parts).resolve()
    if not target.is_relative_to(root):
        raise ValueError(f"path outside selected root: {relative}")
    return target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--bundle", type=Path, default=Path(__file__).parent)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--apply", action="store_true")
    action.add_argument("--verify", action="store_true")
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    source = args.source.resolve(strict=True)
    bundle = args.bundle.resolve(strict=True)
    spec = json.loads((bundle / "patch-spec.json").read_text("utf-8"))
    baseline = json.loads((bundle / "baseline-source-manifest.json").read_text("utf-8-sig"))
    if sha((bundle / "baseline-source-manifest.json").read_bytes()) != spec["baseline_manifest_sha256"]:
        raise ValueError("baseline manifest hash mismatch")
    for patch in spec["patches"]:
        if sha(child(bundle, patch["path"]).read_bytes()) != patch["sha256"]:
            raise ValueError(f"patch hash mismatch: {patch['path']}")
    changes = {item["path"]: item for item in spec["files"]}
    for name, item in changes.items():
        payload = child(bundle, item["payload"]).read_bytes()
        if sha(payload) != item["after_sha256"] or len(payload) != item["after_bytes"]:
            raise ValueError(f"payload mismatch: {name}")
    expected = {item["path"]: item["sha256"] for item in baseline["files"]}
    if args.verify:
        expected.update({name: item["after_sha256"] for name, item in changes.items()})
    mismatches = []
    for name, wanted in expected.items():
        target = child(source, name)
        actual = sha(target.read_bytes()) if target.is_file() else None
        if actual != wanted:
            mismatches.append({"path": name, "expected": wanted, "actual": actual})
    if not args.verify:
        for name, item in changes.items():
            if item["before_sha256"] is None and child(source, name).exists():
                mismatches.append({"path": name, "expected": "absent"})
    if mismatches:
        raise ValueError(json.dumps({"source_mismatches": mismatches}, ensure_ascii=False))
    written = []
    if args.apply:
        for name, item in changes.items():
            target = child(source, name)
            target.parent.mkdir(parents=True, exist_ok=True)
            temporary = target.with_name(target.name + ".qa-" + uuid.uuid4().hex + ".tmp")
            with temporary.open("xb") as stream:
                stream.write(child(bundle, item["payload"]).read_bytes())
            os.replace(temporary, target)
            if sha(target.read_bytes()) != item["after_sha256"]:
                raise ValueError(f"write verification failed: {name}")
            written.append(name)
    result = {
        "local": datetime.now().astimezone().isoformat(),
        "action": "verify" if args.verify else "apply" if args.apply else "check",
        "source": str(source),
        "bundle": str(bundle),
        "baseline_file_count": len(baseline["files"]),
        "checked_source_files": len(expected),
        "patch_count": len(spec["patches"]),
        "payload_count": len(changes),
        "written": written,
        "passed": True,
    }
    if args.receipt:
        with args.receipt.open("x", encoding="utf-8") as stream:
            json.dump(result, stream, ensure_ascii=False, indent=2)
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()
