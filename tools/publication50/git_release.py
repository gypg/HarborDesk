"""只对白名单生成 raw blob/外置 index；CAS 提交并保护工作树。"""
from __future__ import annotations

import os
import json
import time
from pathlib import Path
import re
import shutil
import subprocess

from contracts import (BRANCH, REMOTE, PRODUCT_ONLY, HEX40, HEX256, Error, need, safe_path,
                       sha, blob_sha, load, save_new, unique_paths, file_sha, no_links, disjoint)


_GIT_COMPLETED = 0
_GIT_PROGRESS_AT = 0.0

def git_environment(extra=None):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_") and
           k.upper() not in ("GCM_INTERACTIVE", "GIT_CURL_VERBOSE")}
    env.update(GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="never")
    env.update(extra or {})
    return env


def git(repo, *args, data=None, index=None):
    binary = shutil.which("git.exe") or shutil.which("git")
    need(binary, "要求已安装 Git")
    env = git_environment({"GIT_INDEX_FILE": str(index)} if index else {})
    try:
        result = subprocess.run([binary, "-C", str(repo), "-c", "core.fsmonitor=false", *args], input=data,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, timeout=60,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except subprocess.TimeoutExpired as exc:
        raise Error("Git 本地操作超时：" + " ".join(args)) from exc
    need(result.returncode == 0, f"Git 失败 {' '.join(args)}: {result.stderr.decode('utf8', 'replace')[-1200:]}")
    global _GIT_COMPLETED, _GIT_PROGRESS_AT
    _GIT_COMPLETED += 1
    completed_at = time.monotonic()
    if _GIT_COMPLETED == 1 or completed_at - _GIT_PROGRESS_AT >= 10:
        print(json.dumps({"phase": "local_git_command_completed",
                          "completed_commands": _GIT_COMPLETED,
                          "operation": args[0] if args else "git",
                          "returncode": result.returncode}), flush=True)
        _GIT_PROGRESS_AT = completed_at
    return result.stdout


def text(repo, *args, **kw):
    return git(repo, *args, **kw).decode("utf8").strip()


def empty_index(repo):
    need(not git(repo, "diff", "--cached", "--raw"), "原 Git index 必须为空")
    need(not git(repo, "ls-files", "--unmerged"), "原 Git index 含冲突")


def repository(repo, expected_head):
    repo = Path(repo).resolve(strict=True)
    need(text(repo, "rev-parse", "--show-toplevel").casefold() == str(repo).replace("\\", "/").casefold(),
         "--repo 必须是工作树根")
    need(text(repo, "rev-parse", "--show-object-format") == "sha1", "要求 Git SHA1 仓库")
    need(text(repo, "branch", "--show-current") == BRANCH, "分支变化")
    need(text(repo, "remote", "get-url", "--push", "origin") == REMOTE, "origin 必须固定 gypg/HarborDesk")
    need(text(repo, "rev-parse", "HEAD") == expected_head, "固定父提交变化")
    empty_index(repo)
    return repo


def path_state(path):
    path = Path(path)
    if path.is_symlink():
        return {"kind": "symlink", "target": os.readlink(path)}
    if not path.exists():
        return {"kind": "missing"}
    meta = path.lstat()
    if getattr(meta, "st_file_attributes", 0) & 0x400:
        return {"kind": "reparse", "mode": meta.st_mode}
    need(path.is_file(), f"保护路径不是普通文件：{path}")
    return {"kind": "file", "sha256": file_sha(path), "bytes": meta.st_size, "mode": meta.st_mode}


def snapshot(repo, extras):
    # 仅枚举 Git 已跟踪路径及显式目标；不把 untracked 扫描结果作为发布输入。
    names = [x.decode("utf8") for x in git(repo, "ls-files", "-z").split(b"\0") if x]
    names = sorted(set(names) | set(extras) | PRODUCT_ONLY)
    unique_paths(names)
    return {name: path_state(repo / name) for name in names}


def guard(repo, protected):
    for name, state in protected.items():
        need(path_state(repo / safe_path(name)) == state, f"受保护工作树字节/状态变化：{name}")


def patch_readme(original, block):
    start, end = b"<!-- cumulative-release -->", b"<!-- /cumulative-release -->"
    need(original.count(start) == original.count(end) == 1, "README 要求唯一现有 cumulative-release 块")
    need(block.count(start) == block.count(end) == 1 and block.startswith(start) and block.rstrip().endswith(end),
         "README 新块必须完整且只有一个累计标记块")
    a, b = original.index(start), original.index(end) + len(end)
    need(a < b and block.index(start) < block.index(end), "README 标记顺序错误")
    return original[:a] + block.rstrip(b"\r\n") + original[b:]


def tree_blobs(repo, commit):
    rows = {}
    for line in git(repo, "ls-tree", "-r", "-z", commit).split(b"\0"):
        if line:
            meta, name = line.split(b"\t", 1)
            mode, kind, digest = meta.split()
            rows[name.decode("utf8")] = (mode.decode(), kind.decode(), digest.decode())
    return rows


def rows_for(payloads):
    return [{"path": n, "sha256": sha(data), "bytes": len(data), "git_blob_sha1": blob_sha(data)}
            for n, data in sorted(payloads.items())]


def verify_index(repo, index, parent, files, changed_paths):
    names = [n.decode("utf8") for n in git(repo, "diff", "--cached", "--name-only", "--no-renames", "-z", parent,
                                          index=index).split(b"\0") if n]
    need(names == changed_paths, "外置 raw index 路径与精确白名单不符")
    for row in files:
        data = git(repo, "cat-file", "blob", ":" + row["path"], index=index)
        need(len(data) == row["bytes"] and sha(data) == row["sha256"] and blob_sha(data) == row["git_blob_sha1"],
             "index blob 字节不符：" + row["path"])
        entry = git(repo, "ls-files", "--stage", "--", row["path"], index=index).split(b" ", 1)[0]
        need(entry == b"100644", "发布 index 必须为普通文件")


def materialize_payloads(full, repo, parent):
    s = full["spec"]
    payloads = {n: Path(r["origin"]).read_bytes() for n, r in full["payloads"].items()}
    for name, raw in payloads.items():
        need(sha(raw) == full["payloads"][name]["sha256"], "输入在 stage 前变化")
    from contracts import pin
    block = pin(s["readme_block"]).read_bytes()
    old = git(repo, "show", parent + ":README.md")
    payloads["README.md"] = patch_readme(old, block)
    previous = tree_blobs(repo, parent)
    attrs_before = git(repo, "show", parent + ":.gitattributes") if ".gitattributes" in previous else b""
    normalized = []
    for name, data in sorted(payloads.items()):
        filtered = text(repo, "hash-object", "--path=" + name, "--stdin", data=data)
        if filtered != blob_sha(data):
            normalized.append(name)
    if normalized:
        # 原 .gitattributes 的所有字节保持；只追加真实观察到过滤差异的精确路径。
        addition = (b"" if not attrs_before or attrs_before.endswith(b"\n") else b"\n")
        addition += (f"# preview.{full['version']} exact bytes\n" + "".join(
            json_quote_attribute(n) + " -text whitespace=cr-at-eol\n" for n in normalized)).encode("utf8")
        payloads[".gitattributes"] = attrs_before + addition
    return payloads, normalized, previous


def prepare_stage(full, repo, out):
    s = full["spec"]
    repo = repository(repo, s["expected_head"])
    need(disjoint(repo, out) and not Path(out).exists(), "stage 要求全新外置 QA")
    out = Path(out).resolve()
    out.mkdir(parents=True)
    protected = snapshot(repo, list(full["payloads"]) + ["README.md", ".gitattributes"])
    for name, digest in full.get("integration_hashes", {}).items():
        need(protected[name].get("sha256") == digest, "集成功能 current/source 哈希变化：" + name)
    save_new(out / "protected-before.json", protected)
    parent = s["expected_head"]
    payloads, normalized, previous = materialize_payloads(full, repo, parent)
    rows = rows_for(payloads)
    changed = [r["path"] for r in rows if previous.get(r["path"], (None, None, None))[2] != r["git_blob_sha1"]]
    need(changed and not set(changed) & PRODUCT_ONLY, "空提交或 product-only 字节进入提交")
    index = out / "raw.index"
    git(repo, "read-tree", parent, index=index)
    git(repo, "update-index", "--no-split-index", index=index)
    for row in rows:
        if row["path"] not in changed:
            continue
        name, data = row["path"], payloads[row["path"]]
        written = text(repo, "hash-object", "-w", "--stdin", data=data)
        need(written == row["git_blob_sha1"], "hash-object raw 字节变化")
        git(repo, "update-index", "--add", "--cacheinfo", "100644", written, name, index=index)
    verify_index(repo, index, parent, rows, changed)
    guard(repo, protected)
    empty_index(repo)
    result = {"schema": 1, "kind": "harbordock_exact_raw_index", "passed": True, "version": full["version"],
              "spec_sha256": full["spec_sha256"], "parent": parent, "repo": str(repo), "index": str(index),
              "index_sha256": file_sha(index), "protected": protected, "files": rows, "changed_paths": changed,
              "normalization_paths": normalized, "original_index_empty": True, "worktree_preserved": True}
    save_new(out / "staged.json", result)
    return result


def json_quote_attribute(name):
    import json
    return json.dumps(safe_path(name), ensure_ascii=False)


def audit_commit(repo, commit, parent, files, changed_paths, require_head=True):
    need(HEX40.fullmatch(commit) and HEX40.fullmatch(parent), "要求精确40位提交")
    if require_head:
        need(text(repo, "rev-parse", "HEAD") == commit, "HEAD 不是待封存固定提交")
    need(text(repo, "branch", "--show-current") == BRANCH and
         text(repo, "remote", "get-url", "--push", "origin") == REMOTE, "封存仓库/分支变化")
    parents = text(repo, "rev-list", "--parents", "-n", "1", commit).split()
    need(parents == [commit, parent], "提交父链不符")
    names = [p.decode("utf8") for p in git(repo, "diff-tree", "--no-commit-id", "--name-only", "--no-renames",
                                         "-r", "-z", parent, commit).split(b"\0") if p]
    need(names == changed_paths, "commit exact diff-tree 路径不符")
    audited = []
    for row in files:
        raw = git(repo, "cat-file", "blob", commit + ":" + row["path"])
        need(len(raw) == row["bytes"] and sha(raw) == row["sha256"] and blob_sha(raw) == row["git_blob_sha1"],
             "commit blob 读回不符：" + row["path"])
        audited.append({**row, "git_blob_sha1": blob_sha(raw)})
    return {"commit": commit, "parent": parent, "files": audited, "changed_paths": names}


def check_stage(full, repo, staged_path):
    staged = load(staged_path)
    need(staged.get("schema") == 1 and staged.get("kind") == "harbordock_exact_raw_index" and
         staged.get("passed") is True and staged["spec_sha256"] == full["spec_sha256"] and
         staged["parent"] == full["spec"]["expected_head"] and staged["version"] == full["version"] and
         Path(staged["repo"]).resolve() == Path(repo).resolve(), "stage 绑定变化")
    need(file_sha(staged["index"]) == staged["index_sha256"], "外置 index 变化")
    unique_paths(r["path"] for r in staged["files"])
    need(staged["changed_paths"] == sorted(set(staged["changed_paths"])) and
         not set(staged["changed_paths"]) & PRODUCT_ONLY, "stage 白名单变化")
    payload_names = set(full["payloads"])
    need(set(r["path"] for r in staged["files"]) - {"README.md", ".gitattributes"} == payload_names,
         "stage files 不等于 spec payloads")
    for row in staged["files"]:
        if row["path"] in full["payloads"]:
            orig = full["payloads"][row["path"]]
            need((row["sha256"], row["bytes"]) == (orig["sha256"], orig["bytes"]), "stage/spec 字节不符")
    guard(repo, staged["protected"])
    derived, normalization, previous = materialize_payloads(full, repo, staged["parent"])
    need(staged["files"] == rows_for(derived) and staged["normalization_paths"] == normalization,
         "stage 元数据与原 README 标记块/实际过滤差异不符")
    expected_diff = [r["path"] for r in staged["files"]
                     if previous.get(r["path"], (None, None, None))[2] != r["git_blob_sha1"]]
    need(staged["changed_paths"] == expected_diff, "stage diff 白名单与父树不符")
    verify_index(repo, staged["index"], staged["parent"], staged["files"], staged["changed_paths"])
    return staged


def commit_stage(full, repo, staged_path, out):
    staged = check_stage(full, repo, staged_path)
    repo = repository(repo, staged["parent"])
    out = Path(out).resolve()
    need(disjoint(out, repo) and not out.exists(), "commit 要求新外置 QA")
    out.mkdir(parents=True)
    # write-tree 可更新 cache-tree 扩展；复制 index，保持原 stage 输入身份。
    commit_index = out / "commit.index"
    with commit_index.open("xb") as stream:
        stream.write(Path(staged["index"]).read_bytes())
    need(file_sha(commit_index) == staged["index_sha256"], "提交前外置 index 变化")
    tree = text(repo, "write-tree", index=commit_index)
    verify_index(repo, commit_index, staged["parent"], staged["files"], staged["changed_paths"])
    message = f"Publish HarborDock preview.{full['version']} frozen Rust source and paired trial\n"
    # 不调用 hooks，也不检出或覆盖工作树；index.lock + update-ref old-value 保证串行。
    commit = text(repo, "-c", "commit.gpgsign=false", "commit-tree", tree, "-p", staged["parent"],
                  data=message.encode("utf8"))
    audit = audit_commit(repo, commit, staged["parent"], staged["files"], staged["changed_paths"], False)
    save_new(out / "candidate-commit.json", {"commit": commit, "audit": audit})
    index_path = Path(text(repo, "rev-parse", "--path-format=absolute", "--git-path", "index"))
    lock = index_path.with_name(index_path.name + ".lock")
    guard(repo, staged["protected"])
    empty_index(repo)
    original_index = index_path.read_bytes()
    with lock.open("xb") as stream:
        stream.write(commit_index.read_bytes())
        stream.flush()
        os.fsync(stream.fileno())
    try:
        need(text(repo, "rev-parse", "HEAD") == staged["parent"], "提交前 HEAD 变化")
        need(index_path.read_bytes() == original_index, "提交锁定前原 index 变化")
        guard(repo, staged["protected"])
        git(repo, "update-ref", "-m", message.strip(), "refs/heads/" + BRANCH, commit, staged["parent"])
        os.replace(lock, index_path)
    except Exception:
        # 已写的 commit/blob 和全部外部证据保留；不倒退其他人的 ref。
        if lock.exists():
            lock.unlink()
        raise
    empty_index(repo)
    guard(repo, staged["protected"])
    audit = audit_commit(repo, commit, staged["parent"], staged["files"], staged["changed_paths"])
    record = {"schema": 1, "passed": True, "commit": commit, "parent": staged["parent"],
              "stage_sha256": file_sha(staged_path), "audit": audit, "index_empty": True,
              "worktree_preserved": True, "spec_sha256": full["spec_sha256"]}
    save_new(out / "commit-verified.json", record)
    return record


def seal(full, repo, staged_path, commit, out):
    staged = check_stage(full, repo, staged_path)
    # 先审计实际 commit 的 blob，再构建并验证 proof。无预写的占位 SHA。
    audited = audit_commit(repo, commit, staged["parent"], staged["files"], staged["changed_paths"])
    empty_index(repo)
    proof = {"schema": 1, "kind": "harbordock_fixed_publication45_48", "version": full["version"],
             "repository": REMOTE, "branch": BRANCH, "commit": commit, "parent": staged["parent"],
             "spec_sha256": full["spec_sha256"], "files": audited["files"],
             "changed_paths": audited["changed_paths"], "source_inventory": full["product"]["inventory"],
             "source_tree": full["product"]["tree"], "product_sha256": full["product"]["exe_sha256"],
             "base_sha256": full["base"]["exe_sha256"], "installer_sha256": full["installer_sha256"],
             "archives": full["archives"], "rebuild": full["spec"]["rebuild"],
             "transport": {"tls_backend": "openssl", "http_version": "HTTP/1.1"},
             "pending_qualifications": full["pending_qualifications"], "release_qualification": False}
    proof.update(pending_conditions=full.get("pending_conditions", []),
                 functional_parity_remaining=full.get("functional_parity_remaining", []))
    validate_proof(proof, full)
    need(not Path(out).exists() and disjoint(out, repo), "proof 要求全新外部路径")
    save_new(out, proof)
    return proof


def validate_proof(proof, full):
    need(proof.get("schema") == 1 and proof.get("kind") == "harbordock_fixed_publication45_48" and
         proof.get("version") == full["version"] and proof.get("spec_sha256") == full["spec_sha256"] and
         proof.get("repository") == REMOTE and proof.get("branch") == BRANCH and
         HEX40.fullmatch(str(proof.get("commit", ""))) and
         proof.get("parent") == full["spec"]["expected_head"], "固定 proof 身份不符")
    need(proof.get("release_qualification") is False and proof.get("pending_qualifications") == full["pending_qualifications"],
         "proof 资格状态被改变")
    need(proof.get("pending_conditions") == full.get("pending_conditions", []) and
         proof.get("functional_parity_remaining") == full.get("functional_parity_remaining", []), "proof 附加待验条件被改变")
    need(proof.get("transport") == {"tls_backend": "openssl", "http_version": "HTTP/1.1"}, "传输配置未固定")
    for key, value in {"source_inventory": full["product"]["inventory"], "source_tree": full["product"]["tree"],
                       "product_sha256": full["product"]["exe_sha256"], "base_sha256": full["base"]["exe_sha256"],
                       "installer_sha256": full["installer_sha256"], "archives": full["archives"],
                       "rebuild": full["spec"]["rebuild"]}.items():
        need(proof.get(key) == value, "proof/input 绑定不符：" + key)
    files = proof.get("files", [])
    unique_paths(r["path"] for r in files)
    need(files and [r["path"] for r in files] == sorted(r["path"] for r in files), "proof 白名单未排序")
    need(not set(r["path"] for r in files) & PRODUCT_ONLY, "proof 含 product-only")
    need(proof.get("changed_paths") == sorted(set(proof.get("changed_paths", []))) and
         set(proof["changed_paths"]) <= {r["path"] for r in files} and proof["changed_paths"], "proof diff-tree 白名单无效")
    for row in files:
        need(type(row.get("bytes")) is int and 0 <= row["bytes"] <= 512 * 1024 * 1024 and
             HEX256.fullmatch(str(row.get("sha256", ""))) and HEX40.fullmatch(str(row.get("git_blob_sha1", ""))),
             "proof blob 绑定无效")
    by_name = {r["path"]: r for r in files}
    need(set(by_name) - {"README.md", ".gitattributes"} == set(full["payloads"]), "proof 路径超出 spec")
    for name, row in full["payloads"].items():
        need(by_name[name]["sha256"] == row["sha256"] and by_name[name]["bytes"] == row["bytes"], "proof 文件与spec不符")
