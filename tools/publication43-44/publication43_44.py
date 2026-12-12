#!/usr/bin/env python3
"""Pin, push, and anonymously read back one exact HarborDock .43/.44 commit."""

from __future__ import annotations

import argparse
import base64
import getpass
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import time
from urllib.parse import quote
from urllib.request import Request, urlopen
import zipfile
from io import BytesIO


HERE = Path(__file__).resolve().parent
SUPPORTED = (43, 44)
REPOSITORY = "gypg/HarborDesk"
REMOTE = "https://github.com/gypg/HarborDesk.git"
RAW_ROOT = "https://raw.githubusercontent.com/gypg/HarborDesk"
SHA256_RE = re.compile(r"[0-9a-f]{64}\Z")
SHA1_RE = re.compile(r"[0-9a-f]{40}\Z")
COMMIT_RE = SHA1_RE
VERSION_RE = re.compile(r"0\.6\.0-preview\.(43|44)\Z")
MAX_FILE_BYTES = 512 * 1024 * 1024


class PublicationError(RuntimeError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise PublicationError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha1_git_blob(data: bytes) -> str:
    return hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def load_json(path: Path):
    try:
        return json.loads(path.read_bytes())
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise PublicationError(f"cannot read JSON receipt: {path}: {exc}") from exc


def write_json_new(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as stream:
        stream.write((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8"))


def safe_repo_path(name: str) -> str:
    require(isinstance(name, str) and bool(name), "empty Git path")
    require("\\" not in name and "\x00" not in name and ":" not in name, "non-portable Git path")
    require(not any(ord(ch) < 32 for ch in name), "control character in Git path")
    path = PurePosixPath(name)
    require(not path.is_absolute() and path.as_posix() == name, "Git path must be canonical and relative")
    require(all(part not in ("", ".", "..") for part in path.parts), "unsafe Git path")
    require(not any(ch in name for ch in "*?[]"), "wildcards are not a whitelist")
    return name


def inventory_tree(root: Path) -> dict[str, str]:
    require(root.is_dir(), f"source tree is missing: {root}")
    result: dict[str, str] = {}
    for path in root.rglob("*"):
        attrs = getattr(path.lstat(), "st_file_attributes", 0)
        require(not path.is_symlink() and not attrs & 0x400, f"source tree contains a link/reparse point: {path}")
        if path.is_file():
            name = path.relative_to(root).as_posix()
            safe_repo_path(name)
            result[name] = sha256_file(path)
    require(bool(result), "source tree is empty")
    return result


def tree_digest(rows: dict[str, str]) -> str:
    body = json.dumps(sorted(rows.items()), ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    return sha256_bytes(body)


def load_bindings(path: Path):
    data = load_json(path)
    require(data.get("schema") == 1 and data.get("kind") == "harbordock_publication43_44_frozen_bindings",
            "unsupported frozen-input binding schema")
    require(data.get("repository") == REMOTE and data.get("repository_slug") == REPOSITORY,
            "publication repository is not pinned")
    require(data.get("transport") == {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
            "publication transport must pin OpenSSL and HTTP/1.1")
    require(set(data.get("versions", {})) == {"43", "44"}, "bindings must cover exactly .43 and .44")
    return data


def verify_zip(data: bytes, role: str, source_inventory: dict[str, str] | None,
               source_prefix: str, product_sha: str, rollback_sha: str) -> dict:
    try:
        with zipfile.ZipFile(BytesIO(data)) as archive:
            bad = archive.testzip()
            require(bad is None, f"{role} ZIP CRC failure: {bad}")
            members: dict[str, str] = {}
            for info in archive.infolist():
                if info.is_dir():
                    continue
                name = safe_repo_path(info.filename)
                require(name not in members, f"duplicate ZIP member: {name}")
                members[name] = sha256_bytes(archive.read(info))
    except (OSError, zipfile.BadZipFile, RuntimeError, KeyError) as exc:
        if isinstance(exc, PublicationError):
            raise
        raise PublicationError(f"invalid {role} ZIP: {exc}") from exc

    if role == "source":
        require(source_inventory is not None, "source inventory is required")
        expected = {source_prefix + name: digest for name, digest in source_inventory.items()}
        require(members == expected, "source ZIP file set or file bytes differ from frozen source")
    elif role == "trial":
        binaries = {name: digest for name, digest in members.items() if PurePosixPath(name).name.lower() == "harbordock.exe"}
        require(product_sha in binaries.values(), "trial ZIP does not contain the frozen current HarborDock.exe")
        require(rollback_sha in binaries.values(), "trial ZIP does not contain the frozen rollback HarborDock.exe")
        require(sum(value == product_sha for value in binaries.values()) == 1
                and sum(value == rollback_sha for value in binaries.values()) == 1,
                "trial ZIP current/rollback binaries are ambiguous")
    else:
        require(role == "tools", "unknown ZIP role")
        require(bool(members), "delivery-tools ZIP is empty")
    return {"members": len(members), "member_hashes": members}


def verify_frozen_binding(bindings_path: Path, number: int) -> dict:
    bindings = load_bindings(bindings_path)
    key = str(number)
    require(number in SUPPORTED, "explicit .43 or .44 version required")
    item = bindings["versions"][key]
    version = f"0.6.0-preview.{number}"
    require(item.get("release_version") == version, "frozen-input version mismatch")
    require(item.get("expected_branch") and item["expected_branch"] == bindings["expected_branch"],
            "fixed publication branch mismatch")
    require(item.get("fixed_commit") is None, "this task must not bake in a commit that has not been created")

    receipts = item.get("frozen_receipts")
    require(isinstance(receipts, list) and receipts, "frozen receipt list is required")
    receipt_rows = []
    receipt_kinds = set()
    receipt_values = {}
    for row in receipts:
        kind = row.get("kind")
        require(isinstance(kind, str) and kind not in receipt_kinds, "receipt kinds must be unique")
        receipt_kinds.add(kind)
        source_path = Path(row["path"]).resolve(strict=True)
        expected = row.get("sha256")
        require(SHA256_RE.fullmatch(str(expected)), f"invalid pinned receipt SHA: {kind}")
        raw = source_path.read_bytes()
        require(sha256_bytes(raw) == expected, f"frozen receipt bytes changed: {kind}")
        repo_path = safe_repo_path(row["repository_path"])
        receipt_rows.append({"kind": kind, "path": str(source_path), "sha256": expected,
                             "bytes": len(raw), "repository_path": repo_path})
        try:
            receipt_values[kind] = json.loads(raw)
        except (UnicodeDecodeError, json.JSONDecodeError):
            receipt_values[kind] = None

    product = item["product"]
    verified = receipt_values["product-verified"]
    source_meta = receipt_values["source-manifest"]
    require(isinstance(verified, dict) and verified.get("passed") is True
            and verified.get("version") == f"HarborDesk Dock {version}", "frozen product receipt identity mismatch")
    require(verified.get("source_preserved") is True and verified.get("release_qualification") is False,
            "preview qualification state changed")
    require(isinstance(source_meta, dict) and source_meta.get("version") == version
            and source_meta.get("files") == verified.get("files") == product.get("source_files"),
            "source manifest count/version mismatch")

    source_root = Path(product["source_root"]).resolve(strict=True)
    actual_inventory = inventory_tree(source_root)
    computed_tree = tree_digest(actual_inventory)
    require(len(actual_inventory) == product["source_files"], "frozen source file count changed")
    require(computed_tree == verified.get("tree") == source_meta.get("tree"), "frozen source tree hash mismatch")
    exe_path = Path(product["exe_path"]).resolve(strict=True)
    exe_sha = sha256_file(exe_path)
    require(exe_sha == product["exe_sha256"] == verified.get("exe_sha256"), "frozen product executable changed")

    rollback = item["rollback"]
    rollback_verified = receipt_values["rollback-verified"]
    require(isinstance(rollback_verified, dict) and rollback_verified.get("passed") is True
            and rollback_verified.get("version") == f"HarborDesk Dock 0.6.0-preview.{number - 1}",
            "frozen rollback identity mismatch")
    rollback_path = Path(rollback["exe_path"]).resolve(strict=True)
    rollback_sha = sha256_file(rollback_path)
    require(rollback_sha == rollback["exe_sha256"] == rollback_verified.get("exe_sha256"),
            "frozen rollback executable changed")

    delivery = receipt_values.get("delivery")
    require(isinstance(delivery, dict) and delivery.get("passed") is True
            and delivery.get("release_qualification") is False, "sealed delivery receipt changed or qualified scope widened")
    frozen_source = delivery.get("frozen_source", {})
    delivery_exe_sha = (delivery.get("current_sha256") or delivery.get("product_sha256")
                        or (frozen_source.get("sha256") if isinstance(frozen_source, dict) else None))
    require(delivery_exe_sha == exe_sha,
            "delivery receipt does not bind the frozen product executable")
    delivery_source_files = (delivery.get("source_stats", {}).get("files")
                             if isinstance(delivery.get("source_stats"), dict) else None)
    if delivery_source_files is None and isinstance(frozen_source, dict):
        delivery_source_files = frozen_source.get("files")
    require(delivery_source_files == len(actual_inventory), "delivery receipt does not bind the frozen source count")

    artifacts = item.get("archives")
    require(isinstance(artifacts, list) and {row.get("role") for row in artifacts} == {"trial", "source", "tools"},
            "exact trial/source/tools ZIP roles are required")
    artifact_rows = []
    artifact_roles = set()
    for row in artifacts:
        role = row["role"]
        require(role not in artifact_roles, "ZIP roles must be unique")
        artifact_roles.add(role)
        local = Path(row["path"]).resolve(strict=True)
        safe_repo_path(row["repository_path"])
        raw = local.read_bytes()
        require(len(raw) == row["bytes"] and sha256_bytes(raw) == row["sha256"], f"frozen {role} ZIP changed")
        detail = verify_zip(raw, role, actual_inventory if role == "source" else None,
                            row.get("source_prefix", ""), exe_sha, rollback_sha)
        artifact_rows.append({**row, "path": str(local), "verification": detail})

    return {
        "version": number,
        "release_version": version,
        "branch": bindings["expected_branch"],
        "repository": bindings["repository"],
        "bindings_sha256": sha256_file(bindings_path),
        "source": {"root": str(source_root), "files": len(actual_inventory), "tree_sha256": computed_tree,
                   "exe_sha256": exe_sha, "inventory": actual_inventory},
        "rollback": {"version": number - 1, "exe_sha256": rollback_sha},
        "receipts": receipt_rows,
        "archives": artifact_rows,
        "release_qualification": False,
        "pending_qualifications": verified.get("pending_qualifications", []),
    }


def load_whitelist(path: Path) -> list[dict]:
    value = load_json(path)
    rows = value.get("files") if isinstance(value, dict) else value
    require(isinstance(rows, list) and rows, "non-empty explicit commit whitelist required")
    result = []
    seen = set()
    for row in rows:
        name = safe_repo_path(row.get("path"))
        key = name.casefold()
        require(key not in seen, "duplicate/case-colliding commit path")
        seen.add(key)
        digest = row.get("sha256")
        size = row.get("bytes")
        require(isinstance(digest, str) and SHA256_RE.fullmatch(digest), f"invalid file SHA-256: {name}")
        require(isinstance(size, int) and size >= 0, f"invalid file byte count: {name}")
        result.append({"path": name, "sha256": digest, "bytes": size})
    require([row["path"] for row in result] == sorted(row["path"] for row in result),
            "commit whitelist must be sorted by exact repository path")
    return result


def verify_binding_paths(binding: dict, files: list[dict]) -> None:
    by_path = {row["path"]: row for row in files}
    for artifact in binding["archives"]:
        row = by_path.get(artifact["repository_path"])
        require(row is not None and row["sha256"] == artifact["sha256"] and row["bytes"] == artifact["bytes"],
                f"ZIP is absent from exact commit whitelist or differs: {artifact['role']}")
    for receipt in binding["receipts"]:
        row = by_path.get(receipt["repository_path"])
        require(row is not None and row["sha256"] == receipt["sha256"] and row["bytes"] == receipt["bytes"],
                f"frozen receipt is absent from exact commit whitelist or differs: {receipt['kind']}")


def git_output(repo: Path, *args: str) -> bytes:
    git = shutil.which("git.exe") or shutil.which("git")
    require(git is not None, "Git is required")
    try:
        return subprocess.check_output([git, "-C", str(repo), *args], stderr=subprocess.PIPE, timeout=30)
    except subprocess.CalledProcessError as exc:
        raise PublicationError(f"Git query failed ({' '.join(args)}): {exc.stderr.decode('utf-8', 'replace')[-1000:]}") from exc
    except subprocess.TimeoutExpired as exc:
        raise PublicationError(f"Git query timed out: {' '.join(args)}") from exc


def audit_commit(repo: Path, commit: str, branch: str, files: list[dict], git_call=git_output) -> dict:
    require(COMMIT_RE.fullmatch(commit) is not None, "a fixed full 40-hex commit is required")
    require(repo.is_dir(), "Git worktree path is required")
    head = git_call(repo, "rev-parse", "HEAD").decode("ascii").strip()
    current_branch = git_call(repo, "branch", "--show-current").decode("utf-8").strip()
    remote = git_call(repo, "remote", "get-url", "--push", "origin").decode("utf-8").strip().rstrip("/")
    resolved = git_call(repo, "rev-parse", "--verify", f"{commit}^{{commit}}").decode("ascii").strip()
    parents = git_call(repo, "rev-list", "--parents", "-n", "1", commit).decode("ascii").split()
    changed_raw = git_call(repo, "diff-tree", "--root", "--no-commit-id", "--name-only", "-r", "-z", commit)
    changed = [name for name in changed_raw.decode("utf-8").split("\0") if name]
    expected = [row["path"] for row in files]
    require(head == commit and resolved == commit, "local HEAD does not equal the fixed publication commit")
    require(current_branch == branch, "publication branch changed")
    require(remote == REMOTE, "origin push URL is not the pinned HarborDesk GitHub repository")
    require(len(parents) == 2 and parents[0] == commit, "publication commit must have one reviewed parent")
    require(changed == expected, "commit changed paths differ from the exact sorted whitelist")
    rows = []
    for row in files:
        raw = git_call(repo, "cat-file", "blob", f"{commit}:{row['path']}")
        require(len(raw) == row["bytes"] and sha256_bytes(raw) == row["sha256"],
                f"fixed commit bytes differ from whitelist: {row['path']}")
        rows.append({**row, "git_blob_sha1": sha1_git_blob(raw)})
    return {"head": head, "branch": current_branch, "remote": remote, "parents": parents[1:], "files": rows}


def build_push_command(git: str, repo: Path, commit: str, branch: str) -> list[str]:
    require(COMMIT_RE.fullmatch(commit) is not None, "fixed full commit required for push")
    return [git, "-C", str(repo), "-c", "http.sslBackend=openssl", "-c", "http.version=HTTP/1.1",
            "-c", "credential.helper=", "-c", "http.lowSpeedLimit=1024", "-c", "http.lowSpeedTime=40",
            "push", "--porcelain", "origin", f"{commit}:refs/heads/{branch}"]


def push_environment(token: str) -> dict:
    require(isinstance(token, str) and token.strip(), "non-empty in-memory GitHub token required")
    header = base64.b64encode(("x-access-token:" + token.strip()).encode("utf-8")).decode("ascii")
    env = dict(os.environ)
    env.update({"GIT_TERMINAL_PROMPT": "0", "GCM_INTERACTIVE": "never",
                "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader",
                "GIT_CONFIG_VALUE_0": "AUTHORIZATION: basic " + header})
    return env


def validate_proof(proof: dict, bindings_path: Path | None = None) -> None:
    require(proof.get("schema") == 1 and proof.get("kind") == "harbordock_fixed_publication_commit",
            "unsupported fixed-commit proof")
    number = proof.get("version")
    require(number in SUPPORTED and proof.get("release_version") == f"0.6.0-preview.{number}",
            "proof must identify exactly preview .43 or .44")
    require(COMMIT_RE.fullmatch(str(proof.get("commit", ""))) is not None, "proof does not pin a full commit SHA")
    require(proof.get("repository") == REMOTE and proof.get("repository_slug") == REPOSITORY,
            "proof repository is not pinned")
    require(proof.get("branch") == "feature/night9-edge-search", "proof branch is not pinned")
    require(proof.get("transport") == {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
            "proof transport is not pinned")
    files = proof.get("files")
    require(isinstance(files, list) and files, "proof has no exact file whitelist")
    names = []
    seen = set()
    for row in files:
        name = safe_repo_path(row.get("path"))
        require(name.casefold() not in seen, "proof whitelist contains a duplicate/case collision")
        seen.add(name.casefold())
        names.append(name)
        require(isinstance(row.get("bytes"), int) and row["bytes"] >= 0, f"invalid byte count: {name}")
        require(SHA256_RE.fullmatch(str(row.get("sha256", ""))) is not None, f"invalid SHA-256: {name}")
        require(SHA1_RE.fullmatch(str(row.get("git_blob_sha1", ""))) is not None, f"invalid Git blob SHA: {name}")
    require(names == sorted(names), "proof whitelist is not sorted")
    by_path = {row["path"]: row for row in files}
    source = proof.get("source")
    require(isinstance(source, dict) and isinstance(source.get("inventory"), dict), "proof source inventory is missing")
    require(SHA256_RE.fullmatch(str(source.get("tree_sha256", ""))) is not None
            and SHA256_RE.fullmatch(str(source.get("exe_sha256", ""))) is not None,
            "proof source tree or EXE hash is invalid")
    inv = source["inventory"]
    require(len(inv) == source.get("files") and tree_digest(inv) == source.get("tree_sha256"),
            "proof source inventory/tree binding mismatch")
    for name, digest in inv.items():
        safe_repo_path(name)
        require(SHA256_RE.fullmatch(str(digest)) is not None, f"invalid source member hash: {name}")
    archives = proof.get("archives")
    require(isinstance(archives, list) and {row.get("role") for row in archives} == {"trial", "source", "tools"},
            "proof must pin trial, source, and delivery-tools ZIPs")
    for archive in archives:
        row = by_path.get(archive.get("repository_path"))
        require(row is not None and row["sha256"] == archive.get("sha256") and row["bytes"] == archive.get("bytes"),
                f"archive is not pinned by commit whitelist: {archive.get('role')}")
    rollback = proof.get("rollback")
    require(isinstance(rollback, dict) and SHA256_RE.fullmatch(str(rollback.get("exe_sha256", ""))) is not None,
            "proof rollback EXE hash is invalid")
    receipts = proof.get("receipts")
    require(isinstance(receipts, list) and receipts, "proof has no frozen receipt bindings")
    for receipt in receipts:
        row = by_path.get(receipt.get("repository_path"))
        require(row is not None and row["sha256"] == receipt.get("sha256") and row["bytes"] == receipt.get("bytes"),
                f"receipt is not pinned by commit whitelist: {receipt.get('kind')}")
    require(proof.get("release_qualification") is False, "preview publication must retain the frozen qualification state")
    if bindings_path is not None:
        require(sha256_file(bindings_path) == proof.get("bindings_sha256"), "frozen input bindings file changed")


def validate_proof_against_bindings(proof: dict, bindings_path: Path) -> dict:
    validate_proof(proof, bindings_path)
    frozen = verify_frozen_binding(bindings_path, proof["version"])
    require(proof["source"] == frozen["source"], "proof source inventory differs from frozen source")
    require(proof["rollback"] == frozen["rollback"], "proof rollback identity differs from frozen receipt")
    require(proof["receipts"] == frozen["receipts"], "proof frozen receipt list differs from current pinned inputs")
    frozen_archives = [{key: row[key] for key in ("role", "path", "repository_path", "bytes", "sha256", "source_prefix") if key in row}
                       for row in frozen["archives"]]
    require(proof["archives"] == frozen_archives, "proof ZIP identities differ from current pinned inputs")
    return frozen


def verify_public_blobs(proof: dict, fetcher) -> dict:
    validate_proof(proof)
    commit = proof["commit"]
    fetched = {}
    rows = []
    for row in proof["files"]:
        url = f"{RAW_ROOT}/{commit}/" + quote(row["path"], safe="/")
        raw = fetcher(url)
        require(len(raw) == row["bytes"] and sha256_bytes(raw) == row["sha256"],
                f"anonymous public blob differs: {row['path']}")
        require(sha1_git_blob(raw) == row["git_blob_sha1"], f"fixed Git blob differs: {row['path']}")
        fetched[row["path"]] = raw
        rows.append({"path": row["path"], "bytes": len(raw), "sha256": row["sha256"],
                     "git_blob_equal": True, "url": url})

    by_repo = {row["repository_path"]: row for row in proof["archives"]}
    for role, archive in by_repo.items():
        info = next(row for row in proof["archives"] if row["repository_path"] == role)
        details = verify_zip(fetched[role], info["role"], proof["source"]["inventory"] if info["role"] == "source" else None,
                             info.get("source_prefix", ""), proof["source"]["exe_sha256"],
                             proof["rollback"]["exe_sha256"])
        info["readback_members"] = details["members"]
    return {"passed": True, "commit": commit, "anonymous": True, "downloaded_blobs": len(rows),
            "all_fixed_git_blobs_equal": True, "files": rows, "source_tree_sha256": proof["source"]["tree_sha256"],
            "source_files": proof["source"]["files"], "archives": proof["archives"]}


def http_fetch(url: str) -> bytes:
    request = Request(url, headers={"User-Agent": "HarborDock-Publication-Readback/1.0", "Connection": "close"})
    try:
        with urlopen(request, timeout=25) as response:
            final_url = response.geturl()
            require(final_url.startswith("https://"), "public readback redirected away from HTTPS")
            data = response.read(MAX_FILE_BYTES + 1)
            require(len(data) <= MAX_FILE_BYTES, "public blob exceeds readback limit")
            return data
    except PublicationError:
        raise
    except Exception as exc:
        raise PublicationError(f"anonymous HTTPS readback failed: {url}: {exc}") from exc


def ensure_external_output(path: Path, repo: Path) -> Path:
    out = path.resolve()
    repository = repo.resolve()
    require(out != repository and repository not in out.parents and out not in repository.parents,
            "proof/receipt output must stay outside the Git worktree")
    require(not out.exists(), "fresh external output path required")
    return out


def seal_command(options) -> int:
    bindings_path = options.bindings.resolve(strict=True)
    full = verify_frozen_binding(bindings_path, options.version)
    files = load_whitelist(options.whitelist.resolve(strict=True))
    verify_binding_paths(full, files)
    audited = audit_commit(options.repo.resolve(strict=True), options.commit.lower(), full["branch"], files)
    proof = {
        "schema": 1,
        "kind": "harbordock_fixed_publication_commit",
        "version": options.version,
        "release_version": full["release_version"],
        "repository": full["repository"],
        "repository_slug": REPOSITORY,
        "branch": full["branch"],
        "commit": options.commit.lower(),
        "transport": {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
        "bindings_sha256": full["bindings_sha256"],
        "source": full["source"],
        "rollback": full["rollback"],
        "receipts": full["receipts"],
        "archives": [{key: row[key] for key in ("role", "path", "repository_path", "bytes", "sha256", "source_prefix") if key in row}
                     for row in full["archives"]],
        "files": audited["files"],
        "commit_parent": audited["parents"][0],
        "local_head": audited["head"],
        "release_qualification": False,
        "pending_qualifications": full["pending_qualifications"],
    }
    validate_proof(proof, bindings_path)
    target = ensure_external_output(options.output, options.repo)
    write_json_new(target, proof)
    print(json.dumps({"passed": True, "version": options.version, "fixed_commit": proof["commit"],
                      "whitelist_files": len(proof["files"]), "proof": str(target)}, ensure_ascii=False))
    return 0


def push_command(options) -> int:
    require(options.execute, "push execution requires the explicit --execute switch")
    proof = load_json(options.proof.resolve(strict=True))
    validate_proof_against_bindings(proof, options.bindings.resolve(strict=True))
    require(proof["version"] == options.version, "proof version does not match command version")
    audit_commit(options.repo.resolve(strict=True), proof["commit"], proof["branch"], proof["files"])
    target = ensure_external_output(options.receipt, options.repo)
    git = shutil.which("git.exe") or shutil.which("git")
    require(git is not None, "Git is required")
    token = getpass.getpass("GitHub token (kept in process memory): ")
    env = push_environment(token)
    command = build_push_command(git, options.repo.resolve(strict=True), proof["commit"], proof["branch"])
    start = time.monotonic()
    try:
        result = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                env=env, timeout=210, check=False, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except subprocess.TimeoutExpired as exc:
        raise PublicationError("bounded fixed-commit push reached its 210-second hard deadline") from exc
    finally:
        token = None
        env.pop("GIT_CONFIG_VALUE_0", None)
    elapsed = round(time.monotonic() - start, 3)
    stdout = result.stdout.decode("utf-8", "replace")
    stderr = result.stderr.decode("utf-8", "replace")
    secret_text = "x-access-token:"
    stdout = stdout.replace(secret_text, "[redacted]")
    stderr = stderr.replace(secret_text, "[redacted]")
    payload = {"schema": 1, "kind": "fixed_commit_push", "passed": result.returncode == 0,
               "version": options.version, "commit": proof["commit"], "branch": proof["branch"],
               "transport": proof["transport"], "credential_storage": "prompted-in-memory; not logged or written",
               "http_exit_code": result.returncode, "elapsed_seconds": elapsed,
               "stdout_tail": stdout[-2000:], "stderr_tail": stderr[-2000:]}
    write_json_new(target, payload)
    print(json.dumps({"passed": payload["passed"], "commit": proof["commit"], "receipt": str(target)}, ensure_ascii=False))
    return 0 if payload["passed"] else 1


def readback_command(options) -> int:
    proof_path = options.proof.resolve(strict=True)
    proof = load_json(proof_path)
    validate_proof_against_bindings(proof, options.bindings.resolve(strict=True))
    require(proof["version"] == options.version, "proof version does not match command version")
    out = ensure_external_output(options.output, options.repo)
    out.mkdir(parents=True, exist_ok=False)
    try:
        receipt = verify_public_blobs(proof, options.fetcher or http_fetch)
        receipt["proof_sha256"] = sha256_file(proof_path)
        receipt["bindings_sha256"] = proof["bindings_sha256"]
        write_json_new(out / "public-readback.json", receipt)
        print(json.dumps({"passed": True, "version": options.version, "commit": proof["commit"],
                          "downloaded_blobs": receipt["downloaded_blobs"], "receipt": str(out / 'public-readback.json')},
                         ensure_ascii=False))
        return 0
    except Exception as exc:
        # Keep an explicit failed attempt directory and its failure receipt for diagnosis.
        failure = {"schema": 1, "passed": False, "version": options.version, "commit": proof.get("commit"),
                   "error": f"{type(exc).__name__}: {exc}"}
        if not (out / "public-readback.json").exists():
            write_json_new(out / "public-readback.json", failure)
        raise


def contract_selftest() -> int:
    """Exercise proof, transport, ZIP, and anonymous readback contracts using local fixtures only."""
    import tempfile

    checks = 0

    def check(test, label):
        nonlocal checks
        require(bool(test), "contract assertion failed: " + label)
        checks += 1

    def rejects(call, label):
        nonlocal checks
        try:
            call()
        except PublicationError:
            checks += 1
            return
        raise PublicationError("contract must reject: " + label)

    def make_zip(path: Path, members: dict[str, bytes]) -> bytes:
        with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for name, raw in members.items():
                archive.writestr(name, raw)
        return path.read_bytes()

    with tempfile.TemporaryDirectory(prefix="harbordock-publication43-44-contract-") as temp:
        root = Path(temp)
        for number in SUPPORTED:
            source = root / f"source-{number}"
            (source / "crates/demo/src").mkdir(parents=True)
            (source / "Cargo.toml").write_bytes(b"[workspace]\nmembers = []\n")
            (source / "crates/demo/src/lib.rs").write_bytes(f"pub const PREVIEW: u32 = {number};\n".encode())
            inventory = inventory_tree(source)
            tree = tree_digest(inventory)
            current = f"harbordock-preview{number}-exe".encode()
            rollback = f"harbordock-preview{number - 1}-exe".encode()
            current_sha = sha256_bytes(current)
            rollback_sha = sha256_bytes(rollback)
            exe = root / f"current-{number}.exe"
            prev = root / f"rollback-{number}.exe"
            exe.write_bytes(current)
            prev.write_bytes(rollback)
            verification = {"passed": True, "version": f"HarborDesk Dock 0.6.0-preview.{number}",
                            "files": len(inventory), "tree": tree, "source_preserved": True,
                            "exe_sha256": current_sha, "release_qualification": False, "pending_qualifications": []}
            source_manifest = {"version": f"0.6.0-preview.{number}", "files": len(inventory), "tree": tree}
            rollback_verification = {"passed": True, "version": f"HarborDesk Dock 0.6.0-preview.{number - 1}",
                                     "exe_sha256": rollback_sha}
            delivery = {"passed": True, "release_qualification": False, "current_sha256": current_sha,
                        "source_stats": {"files": len(inventory)}}
            receipt_values = {"product-verified": verification, "source-manifest": source_manifest,
                              "rollback-verified": rollback_verification, "delivery": delivery}
            receipt_rows = []
            for kind, value in receipt_values.items():
                file = root / f"{kind}-{number}.json"
                raw = (json.dumps(value, sort_keys=True) + "\n").encode()
                file.write_bytes(raw)
                repo_name = f"tools/preview{number}/receipts/{kind}.json"
                receipt_rows.append({"kind": kind, "path": str(file), "sha256": sha256_bytes(raw),
                                     "bytes": len(raw), "repository_path": repo_name})
            trial = make_zip(root / f"trial-{number}.zip", {
                "HarborDock.exe": current, f"preview{number - 1}/HarborDock.exe": rollback})
            source_zip = make_zip(root / f"source-{number}.zip", {
                "HarborDesk/" + name: (source / Path(*name.split("/"))).read_bytes() for name in inventory})
            tools = make_zip(root / f"tools-{number}.zip", {"README.md": b"sealed tools"})
            artifact_specs = []
            for role, raw in (("trial", trial), ("source", source_zip), ("tools", tools)):
                artifact_path = root / f"{role}-{number}.zip"
                if role == "trial":
                    artifact_path.write_bytes(raw)
                elif role == "tools":
                    artifact_path.write_bytes(raw)
                artifact_specs.append({"role": role, "path": str(artifact_path),
                                       "repository_path": f"docs/downloads/preview{number}-{role}.zip",
                                       "bytes": len(raw), "sha256": sha256_bytes(raw),
                                       "source_prefix": "HarborDesk/" if role == "source" else ""})
            # The source role ZIP above is held by its archive file path as well.
            (root / f"source-{number}.zip").write_bytes(source_zip)
            archive_path = str(root / f"source-{number}.zip")
            artifact_specs[1]["path"] = archive_path
            whitelist = []
            for row in receipt_rows:
                whitelist.append({"path": row["repository_path"], "sha256": row["sha256"], "bytes": row["bytes"]})
            for row in artifact_specs:
                whitelist.append({"path": row["repository_path"], "sha256": row["sha256"], "bytes": row["bytes"]})
            whitelist.sort(key=lambda row: row["path"])
            item = {"release_version": f"0.6.0-preview.{number}", "expected_branch": "feature/night9-edge-search",
                    "fixed_commit": None,
                    "product": {"source_root": str(source), "source_files": len(inventory), "exe_path": str(exe),
                                "exe_sha256": current_sha},
                    "rollback": {"exe_path": str(prev), "exe_sha256": rollback_sha},
                    "frozen_receipts": receipt_rows, "archives": artifact_specs}
            binding = {"schema": 1, "kind": "harbordock_publication43_44_frozen_bindings",
                       "repository": REMOTE, "repository_slug": REPOSITORY,
                       "expected_branch": "feature/night9-edge-search",
                       "transport": {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
                       "versions": {"43": item if number == 43 else {**item, "release_version": "0.6.0-preview.43"},
                                    "44": item if number == 44 else {**item, "release_version": "0.6.0-preview.44"}}}
            # Keep only the current version semantically valid; validate_frozen_binding selects the requested slot.
            binding["versions"] = {str(number): item, str(87 - number): {**item, "release_version": f"0.6.0-preview.{87 - number}"}}
            bindings_file = root / f"bindings-{number}.json"
            bindings_file.write_text(json.dumps(binding, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            verified = verify_frozen_binding(bindings_file, number)
            check(verified["source"]["files"] == len(inventory) and verified["source"]["tree_sha256"] == tree,
                  f".{number} frozen source tree")
            verify_binding_paths(verified, whitelist)
            check(len(artifact_specs) == 3 and {row["role"] for row in artifact_specs} == {"trial", "source", "tools"},
                  f".{number} exact ZIP roles")

            commit = ("a" if number == 43 else "b") * 40
            proof_files = [{**row, "git_blob_sha1": sha1_git_blob(
                next((r["sha256"].encode() for r in []), b""))} for row in []]
            # Fixture commit blob bytes are modeled directly; the fake public reader sees these exact bytes.
            payloads = {}
            for row in receipt_rows:
                payloads[row["repository_path"]] = Path(row["path"]).read_bytes()
            for row in artifact_specs:
                payloads[row["repository_path"]] = Path(row["path"]).read_bytes()
            proof_files = [{"path": name, "bytes": len(raw), "sha256": sha256_bytes(raw),
                            "git_blob_sha1": sha1_git_blob(raw)} for name, raw in sorted(payloads.items())]
            proof = {"schema": 1, "kind": "harbordock_fixed_publication_commit", "version": number,
                     "release_version": f"0.6.0-preview.{number}", "repository": REMOTE,
                     "repository_slug": REPOSITORY, "branch": "feature/night9-edge-search", "commit": commit,
                     "transport": {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
                     "bindings_sha256": sha256_file(bindings_file),
                     "source": {"files": len(inventory), "tree_sha256": tree, "exe_sha256": current_sha,
                                "inventory": inventory},
                     "rollback": {"exe_sha256": rollback_sha}, "receipts": receipt_rows,
                     "archives": [{key: row[key] for key in ("role", "path", "repository_path", "bytes", "sha256", "source_prefix")}
                                  for row in artifact_specs], "files": proof_files,
                     "release_qualification": False, "pending_qualifications": []}
            validate_proof(proof, bindings_file)
            check(True, f".{number} immutable proof schema")

            changed_paths = [row["path"] for row in proof_files]
            fake_git_calls = []
            def fake_git(_repo, *args):
                fake_git_calls.append(args)
                if args == ("rev-parse", "HEAD"):
                    return (commit + "\n").encode()
                if args == ("branch", "--show-current"):
                    return b"feature/night9-edge-search\n"
                if args == ("remote", "get-url", "--push", "origin"):
                    return (REMOTE + "\n").encode()
                if args == ("rev-parse", "--verify", f"{commit}^{{commit}}"):
                    return (commit + "\n").encode()
                if args == ("rev-list", "--parents", "-n", "1", commit):
                    return (commit + " " + "c" * 40 + "\n").encode()
                if args == ("diff-tree", "--root", "--no-commit-id", "--name-only", "-r", "-z", commit):
                    return ("\0".join(changed_paths) + "\0").encode()
                if len(args) == 3 and args[0] == "cat-file" and args[1] == "blob":
                    return payloads[args[2].split(":", 1)[1]]
                raise PublicationError("unexpected fake Git query")

            commit_audit = audit_commit(root, commit, "feature/night9-edge-search", proof_files, fake_git)
            check(len(commit_audit["files"]) == len(proof_files), f".{number} exact commit whitelist and blob audit")
            check(not any(args and args[-1] in ("add", "commit", "push") for args in fake_git_calls),
                  f".{number} contract performs no Git writes")
            extra_git = lambda _repo, *args: ("unexpected.txt\0".encode() if args and args[0] == "diff-tree"
                                               else fake_git(_repo, *args))
            rejects(lambda: audit_commit(root, commit, "feature/night9-edge-search", proof_files, extra_git),
                    f".{number} extra commit path")

            urls = []
            def fake_fetch(url):
                urls.append(url)
                prefix = f"{RAW_ROOT}/{commit}/"
                require(url.startswith(prefix), "readback URL is not pinned to the fixed commit")
                repo_path = url[len(prefix):]
                from urllib.parse import unquote
                name = unquote(repo_path)
                require(name in payloads, "unexpected anonymous readback path")
                return payloads[name]

            receipt = verify_public_blobs(proof, fake_fetch)
            check(receipt["downloaded_blobs"] == len(proof_files) and receipt["anonymous"] is True,
                  f".{number} anonymous fixed-commit readback")
            check(all(f"/{commit}/" in url for url in urls), f".{number} readback URLs pin commit")

            command = build_push_command("git.exe", root, commit, "feature/night9-edge-search")
            check("http.sslBackend=openssl" in command and "http.version=HTTP/1.1" in command,
                  f".{number} OpenSSL and HTTP/1.1 push transport")
            check(command[-1] == f"{commit}:refs/heads/feature/night9-edge-search" and "--force" not in command,
                  f".{number} exact non-force commit ref")
            env = push_environment("fixture-token-never-written")
            check("fixture-token-never-written" not in " ".join(command)
                  and bool(env["GIT_CONFIG_VALUE_0"]), f".{number} credential is passed only in process memory")

            rejects(lambda: validate_proof({**proof, "version": 45}), f".{number} unsupported version")
            rejects(lambda: validate_proof({**proof, "commit": "HEAD"}), f".{number} symbolic commit")
            bad_files = [dict(row) for row in proof["files"]]
            bad_files[0]["path"] = "../outside"
            rejects(lambda: validate_proof({**proof, "files": bad_files}), f".{number} traversal path")
            broken = dict(proof)
            broken["files"] = [dict(row) for row in proof["files"]]
            broken["files"][0]["sha256"] = "0" * 64
            rejects(lambda: verify_public_blobs(broken, fake_fetch), f".{number} altered public blob")

    return checks


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check-inputs", help="verify frozen source, receipts, and ZIPs without Git writes")
    check.add_argument("--version", type=int, choices=SUPPORTED, required=True)
    check.add_argument("--bindings", type=Path, default=HERE / "frozen-inputs.json")
    seal = commands.add_parser("seal", help="bind an already-created exact commit to its frozen input whitelist")
    seal.add_argument("--version", type=int, choices=SUPPORTED, required=True)
    seal.add_argument("--bindings", type=Path, default=HERE / "frozen-inputs.json")
    seal.add_argument("--repo", type=Path, required=True)
    seal.add_argument("--commit", required=True)
    seal.add_argument("--whitelist", type=Path, required=True)
    seal.add_argument("--output", type=Path, required=True)
    push = commands.add_parser("push", help="push one locally verified fixed commit")
    push.add_argument("--version", type=int, choices=SUPPORTED, required=True)
    push.add_argument("--bindings", type=Path, default=HERE / "frozen-inputs.json")
    push.add_argument("--repo", type=Path, required=True)
    push.add_argument("--proof", type=Path, required=True)
    push.add_argument("--receipt", type=Path, required=True)
    push.add_argument("--execute", action="store_true")
    readback = commands.add_parser("readback", help="download and compare every exact public Git blob anonymously")
    readback.add_argument("--version", type=int, choices=SUPPORTED, required=True)
    readback.add_argument("--bindings", type=Path, default=HERE / "frozen-inputs.json")
    readback.add_argument("--repo", type=Path, required=True)
    readback.add_argument("--proof", type=Path, required=True)
    readback.add_argument("--output", type=Path, required=True)
    readback.add_argument("--contract-fixture", action="store_true", help=argparse.SUPPRESS)
    test = commands.add_parser("contract", help="run local-only wrapper contract fixtures")

    options = parser.parse_args(argv)
    try:
        if options.command == "contract":
            checks = contract_selftest()
            print(json.dumps({"passed": True, "checks": checks, "network": False,
                              "git_commit": False, "git_push": False}, ensure_ascii=False))
            return 0
        if options.command == "check-inputs":
            verified = verify_frozen_binding(options.bindings.resolve(strict=True), options.version)
            print(json.dumps({"passed": True, "version": options.version, "source_files": verified["source"]["files"],
                              "archives": len(verified["archives"]), "frozen_receipts": len(verified["receipts"]),
                              "release_qualification": False}, ensure_ascii=False))
            return 0
        if options.command == "seal":
            return seal_command(options)
        if options.command == "push":
            return push_command(options)
        if options.command == "readback":
            require(options.version == load_json(options.proof.resolve(strict=True)).get("version"),
                    "proof version does not match command version")
            return readback_command(options)
        raise PublicationError("unknown command")
    except PublicationError as exc:
        print(f"publication43-44: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
