"""Check the Git index (not the working folder) for unpublished Cargo workspace dependencies."""

import fnmatch
import subprocess
import tomllib
from pathlib import Path, PurePosixPath


def _workspace_declarations(manifest_bytes):
    try:
        manifest = tomllib.loads(manifest_bytes.decode("utf8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError):
        raise ValueError("workspace manifest is invalid") from None
    workspace = manifest.get("workspace")
    if not isinstance(workspace, dict):
        raise ValueError("workspace manifest is missing")
    declarations = {}
    for group in ("members", "default-members"):
        values = workspace.get(group, [])
        if not isinstance(values, list) or any(not isinstance(item, str) for item in values):
            raise ValueError(f"workspace {group} declaration is invalid")
        normalized = set()
        for value in values:
            path = value.replace("\\", "/")
            while path.startswith("./"):
                path = path[2:]
            path = path.rstrip("/") or "."
            normalized.add(path)
        declarations[group] = normalized
    return declarations


def require_members(manifest_bytes, paths):
    declarations = _workspace_declarations(manifest_bytes)
    manifests = {str(PurePosixPath(p).parent) for p in paths if PurePosixPath(p).name == "Cargo.toml"}
    for path in sorted(declarations["members"] | declarations["default-members"]):
        if not any(fnmatch.fnmatchcase(candidate, path) for candidate in manifests):
            raise ValueError(f"workspace manifest missing from source: {path}/Cargo.toml")


def require_consistent_declarations(index_manifest, worktree_manifest):
    index = _workspace_declarations(index_manifest)
    worktree = _workspace_declarations(worktree_manifest)
    for group in ("members", "default-members"):
        added = sorted(worktree[group] - index[group])
        removed = sorted(index[group] - worktree[group])
        if added or removed:
            details = []
            if added:
                details.append("not staged: " + ", ".join(added))
            if removed:
                details.append("only in Git index: " + ", ".join(removed))
            raise ValueError(
                f"Git index and working tree Cargo.toml differ in {group}: {'; '.join(details)}"
            )


def check_staged_workspace(root):
    manifest = subprocess.check_output(["git", "show", ":Cargo.toml"], cwd=root)
    files = subprocess.check_output(
        ["git", "ls-files", "--cached", "-z"], cwd=root
    ).decode("utf8").split("\0")
    if "Cargo.toml" not in files:
        raise ValueError("Cargo.toml is missing from the Git index")
    require_members(manifest, files)
    try:
        worktree_manifest = (Path(root) / "Cargo.toml").read_bytes()
    except OSError:
        raise ValueError("working tree Cargo.toml is unavailable") from None
    require_consistent_declarations(manifest, worktree_manifest)


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    try:
        check_staged_workspace(root)
    except (ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"ERROR: {error}") from None
    print("PASS staged Cargo workspace members and default members are present in Git")
