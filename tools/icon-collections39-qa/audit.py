"""只读比较冻结输入与副本，并检查白名单、入口和锁文件依赖。"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import tomllib


EXACT = {
    "Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
    "crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs",
}
PREFIX = ("crates/icon-collections/", "tools/icon-collections39-qa/")


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def audit(source: Path, copy: Path) -> dict:
    original = {p.relative_to(source).as_posix(): p for p in source.rglob("*") if p.is_file()}
    current = {p.relative_to(copy).as_posix(): p for p in copy.rglob("*") if p.is_file()}
    original_hashes = {name: sha(path) for name, path in original.items()}
    current_hashes = {name: sha(path) for name, path in current.items()}
    changed = sorted(name for name in current if name not in original or current_hashes[name] != original_hashes[name])
    deleted = sorted(set(original) - set(current))
    forbidden = [name for name in changed + deleted if name not in EXACT and not name.startswith(PREFIX)]
    if forbidden:
        raise ValueError(f"白名单外差异：{forbidden}")
    if deleted:
        raise ValueError(f"不应删除冻结输入文件：{deleted}")
    root = tomllib.loads((copy / "Cargo.toml").read_text("utf-8"))
    assert "crates/icon-collections" in root["workspace"]["members"]
    lock = tomllib.loads((copy / "Cargo.lock").read_text("utf-8"))
    packages = {package["name"]: package for package in lock["package"]}
    crate = tomllib.loads((copy / "crates/icon-collections/Cargo.toml").read_text("utf-8"))
    assert set(packages["harbor-icon-collections"]["dependencies"]) == {"serde", "serde_json", "sha2", "windows", "windows-sys"}
    assert "harbor-icon-collections" in packages["harbor-dock-preview"]["dependencies"]
    for name in ("serde", "serde_json", "sha2", "windows", "windows-sys"):
        dependency = crate.get("dependencies", {}).get(name) or crate["target"]["cfg(windows)"]["dependencies"][name]
        version = dependency if isinstance(dependency, str) else dependency["version"]
        assert version.lstrip("=") == packages[name]["version"], (name, version)
    main = (copy / "crates/dock-preview/src/main.rs").read_text("utf-8")
    actions = (copy / "crates/dock-preview/src/actions.rs").read_text("utf-8")
    assert all(flag in main for flag in ("--icon-collections", "--icon-collections-check", "--icon-collections-model-check"))
    assert '(177, "图标收纳 · 指定目录", Action::IconCollections)' in actions
    assert "TODO" not in "\n".join(p.read_text("utf-8") for p in (copy / "crates/icon-collections").rglob("*.rs"))
    rust_tests = sum(p.read_text("utf-8").count("#[test]") for p in (copy / "crates/icon-collections").rglob("*.rs"))
    payload = [name for name in changed if name not in {
        "tools/icon-collections39-qa/static-audit.json", "tools/icon-collections39-qa/delivery.json",
    }]
    return {
        "status": "static_audit_passed", "source": str(source), "copy": str(copy),
        "source_file_count": len(original), "unchanged_original_files": len(original) - len([name for name in changed if name in original]),
        "changed_existing": [name for name in changed if name in original],
        "new_files": [name for name in changed if name not in original],
        "forbidden_changes": forbidden, "rust_test_functions_authored": rust_tests,
        "source_tree_sha256": hashlib.sha256("".join(f"{name}\0{original_hashes[name]}\n" for name in sorted(original)).encode("utf-8")).hexdigest(),
        "changed_existing_sha256": {name: {"source": original_hashes[name], "copy": current_hashes[name]} for name in changed if name in original},
        "payload_files_sha256": {name: current_hashes[name] for name in payload},
        "payload_sha256": hashlib.sha256("".join(f"{name}\0{current_hashes[name]}\n" for name in payload).encode("utf-8")).hexdigest(),
        "audit_mode": "read_only_static",
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--copy", type=Path, default=Path(__file__).resolve().parents[2])
    args = parser.parse_args()
    print(json.dumps(audit(args.source.resolve(), args.copy.resolve()), ensure_ascii=False, indent=2))
