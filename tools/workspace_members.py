"""Check the Git index (not the working folder) for unpublished Cargo workspace dependencies."""

import fnmatch
import subprocess
import tomllib
from pathlib import Path, PurePosixPath


def require_members(manifest_bytes, paths):
    manifests = {str(PurePosixPath(p).parent) for p in paths if PurePosixPath(p).name == "Cargo.toml"}
    workspace = tomllib.loads(manifest_bytes.decode("utf8"))["workspace"]
    for path in [*workspace.get("members", []), *workspace.get("default-members", [])]:
        if not any(fnmatch.fnmatchcase(candidate, path) for candidate in manifests):
            raise ValueError(f"workspace manifest missing from source: {path}/Cargo.toml")


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    manifest = subprocess.check_output(["git", "show", ":Cargo.toml"], cwd=root)
    files = subprocess.check_output(["git", "ls-files", "--cached", "-z"], cwd=root).decode("utf8").split("\0")
    require_members(manifest, files)
    print("PASS staged Cargo workspace members and default members are present in Git")
