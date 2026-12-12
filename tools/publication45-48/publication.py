#!/usr/bin/env python3
"""HarborDock .45–.48：显式输入、精确发布、固定提交匿名读回。Python3.11+。"""
from __future__ import annotations

import argparse
import ast
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import zipfile

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
from contracts import (Error, need, load, save_new, pin, file_sha, inventory, tree_digest, check_spec,
                       disjoint, safe_path, sha, verify_zip, VERSIONS, clean_execution, no_links)
import git_release as G
import transport as T

TIMEOUTS = {"stage": (1800, 300), "commit": (1800, 300), "seal": (1800, 300),
            "push": (180, 120), "readback": (1800, 300)}


def support_runner():
    binding = load(HERE / "support/binding.json")
    p = HERE / "support/private_desktop.py"
    need(binding.get("schema") == 1 and binding.get("files") == {"private_desktop.py": file_sha(p)},
         "共享 Desktop/Job runner 绑定变化")
    module_spec = importlib.util.spec_from_file_location("publication_shared_desktop", p)
    module = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(module)
    return module.run


def ensure_qa(out, full, repo=None):
    out = Path(out).resolve()
    no_links(out)
    need(not out.exists(), "使用全新 QA/attempt 目录；旧失败原件保留")
    for root in (full["product"]["root"], full["base"]["root"], repo):
        if root is not None:
            need(disjoint(out, root), "运行 QA 必须与 source/product/repo/carrier 分离")
    out.parent.mkdir(parents=True, exist_ok=True)
    return out


def preflight_output(spec, out, repo=None):
    """先守住输出根，失败回执也不能写入冻结源。"""
    out = Path(out).resolve()
    no_links(out)
    value = load(spec)
    need(not out.exists(), "QA 目录已存在；保留旧 attempt")
    for key in ("product_root", "base_root"):
        root = value.get(key)
        need(isinstance(root, str) and Path(root).is_absolute() and disjoint(out, root), "QA 与冻结 product 重叠")
    if repo:
        need(disjoint(out, repo), "QA 与 Git 工作树重叠")
    return out


def run_capture(command, folder, timeout, cwd=None):
    folder = Path(folder)
    folder.mkdir()
    started = time.monotonic()
    record = {"command": command, "timeout_seconds": timeout, "natural_exit": False, "passed": False}
    try:
        with (folder / "stdout.log").open("xb") as stdout, (folder / "stderr.log").open("xb") as stderr:
            p = subprocess.Popen(command, cwd=cwd, stdout=stdout, stderr=stderr, stdin=subprocess.DEVNULL,
                                 creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            try:
                code = p.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                # 此 worker 已属于外层 Job；返回失败后仍存活子进程会使 outer natural=false。
                p.kill()
                p.wait(timeout=5)
                record.update(exit_code=p.returncode, forced_cleanup=True)
                raise Error("子进程达到原总时限")
        record.update(exit_code=code, natural_exit=True, forced_cleanup=False, passed=code == 0)
        need(code == 0, "子进程非零退出")
        return record
    finally:
        record["elapsed_seconds"] = round(time.monotonic() - started, 3)
        record["logs"] = {leaf: file_sha(folder / leaf) for leaf in ("stdout.log", "stderr.log") if (folder / leaf).exists()}
        save_new(folder / "execution.json", record)


def extract_zip(path, out):
    out = Path(out)
    out.mkdir()
    with zipfile.ZipFile(path) as package:
        for info in package.infolist():
            if info.is_dir():
                continue
            name = safe_path(info.filename)
            target = out / name
            need(target.resolve().is_relative_to(out.resolve()), "解压越界")
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(package.read(info))
    return inventory(out)


def readback_worker(full, proof, out, fetcher=T.fetch, capture=run_capture):
    G.validate_proof(proof, full)
    out = Path(out)
    paths, fetched = T.fetch_all(proof, out / "downloads", fetcher)
    extracted = {}
    inventories = {}
    for archive in proof["archives"]:
        raw_path = paths[archive["repository_path"]]
        expected = verify_zip(raw_path.read_bytes(), archive, proof["source_inventory"],
                              proof["product_sha256"], proof["base_sha256"], proof["installer_sha256"])
        folder = out / (archive["role"] + "-extracted")
        actual = extract_zip(raw_path, folder)
        need(actual == expected, "实际 ZIP 解压字节不符")
        inventories[archive["role"]] = actual
        extracted[archive["role"]] = {"root": str(folder), "files": len(actual), "tree": tree_digest(actual)}
    tools = out / "tools-extracted"
    rebuild = proof["rebuild"]
    script = tools / rebuild["member"]
    need(file_sha(script) == rebuild["sha256"], "匿名 tools ZIP 重建脚本字节变化")
    rebuilt = out / "rebuild-source-only"
    archive = next(a for a in proof["archives"] if a["role"] == "source")
    substitutions = {"{source_zip}": str(paths[archive["repository_path"]]), "{output}": str(rebuilt)}
    args = [substitutions.get(value, value) for value in rebuild["args"]]
    # 使用匿名下载的真实重建入口；argv 与 spec 的两/三个位置参数精确对应。
    command = [sys.executable, "-B", "-X", "utf8", str(script), *args]
    rebuild_execution = capture(command, out / "rebuild-execution", rebuild["timeout_seconds"], cwd=tools)
    need(rebuild_execution.get("natural_exit") is True and rebuild_execution.get("exit_code") == 0 and
         rebuild_execution.get("passed") is True, "source-only 实际调用未自然通过")
    need(inventory(rebuilt / rebuild["source_subdir"]) == proof["source_inventory"], "实际 source-only 重建源码不符")
    probes = []
    trial = out / "trial-extracted"
    for version, digest in ((proof["version"], proof["product_sha256"]),
                            (proof["version"] - 1, proof["base_sha256"])):
        matches = [name for name, value in inventories["trial"].items()
                   if Path(name).name.casefold() == "harbordock.exe" and value == digest]
        need(len(matches) == 1, "解压后的新旧累计 EXE 不唯一")
        binary = trial / matches[0]
        folder = out / f"version-{version}"
        result = capture([str(binary), "--version"], folder, 45, cwd=binary.parent)
        need(result.get("passed") is True and result.get("natural_exit") is True and result.get("exit_code") == 0 and
             (folder / "stdout.log").read_text("utf8").splitlines() == [f"HarborDesk Dock 0.6.0-preview.{version}"] and
             not (folder / "stderr.log").read_bytes() and file_sha(binary) == digest,
             "匿名下载的新旧 EXE --version 输出/自然退出不符")
        probes.append({"version": version, "exe_sha256": digest, "execution": result})
    # 工具调用和版本探测后再次核对所有解压源码；绝不写回冻结 product。
    for role, record in extracted.items():
        need(inventory(record["root"]) == inventories[role], "读回过程中已解压载体变化：" + role)
    need(inventory(full["product"]["root"] + "/source") == full["product"]["inventory"] and
         inventory(full["base"]["root"] + "/source") == full["base"]["inventory"], "冻结源码变化")
    return {"schema": 1, "kind": "anonymous_fixed_commit_readback", "passed": True,
            "version": proof["version"], "commit": proof["commit"], "downloads": fetched,
            "all_raw_bytes_and_git_blob_sha1_equal": True, "extracted": extracted,
            "source_only_command": command, "source_only_execution": rebuild_execution,
            "natural_version_probes": probes, "pending_qualifications": proof["pending_qualifications"],
            "pending_conditions": proof["pending_conditions"],
            "functional_parity_remaining": proof["functional_parity_remaining"],
            "release_qualification": False}


def do_worker(options):
    need(os.name == "nt" and os.environ.get("HARBOR_ALMANAC_QA_DESKTOP"), "worker 必须由共享自有 Desktop/Job 外层启动")
    full = check_spec(options.spec)
    out = Path(options.out).resolve(strict=True)
    before = None
    if options.repo:
        before = G.snapshot(options.repo, full["payloads"])
    try:
        if options.command == "stage":
            result = G.prepare_stage(full, options.repo, out / "stage")
        elif options.command == "commit":
            result = G.commit_stage(full, options.repo, options.staged, out / "commit")
        elif options.command == "seal":
            result = G.seal(full, options.repo, options.staged, options.commit, out / "proof.json")
        else:
            proof = load(options.proof)
            G.validate_proof(proof, full)
            if options.command == "push":
                G.empty_index(options.repo)
                G.audit_commit(options.repo, proof["commit"], proof["parent"], proof["files"], proof["changed_paths"])
                print(json.dumps({"phase": "commit_audited_before_push", "commit": proof["commit"],
                                  "files": len(proof["files"])}, ensure_ascii=False), flush=True)
                result = T.push_fixed(options.repo, proof, out / "push")
                print(json.dumps({"phase": "git_push_natural_result", "commit": proof["commit"],
                                  "passed": result["passed"], "exit_code": result["exit_code"]},
                                 ensure_ascii=False), flush=True)
                G.audit_commit(options.repo, proof["commit"], proof["parent"], proof["files"], proof["changed_paths"])
                print(json.dumps({"phase": "commit_audited_after_push", "commit": proof["commit"],
                                  "files": len(proof["files"])}, ensure_ascii=False), flush=True)
            else:
                result = readback_worker(full, proof, out)
        if before is not None:
            G.guard(options.repo, before)
        save_new(out / "result.json", result)
        return 0
    except Exception as exc:
        save_new(out / "failure.json", {"passed": False, "error": type(exc).__name__ + ": " + str(exc),
                 "version": full["version"], "spec_sha256": full["spec_sha256"], "original_attempt_preserved": True})
        raise


def outer(options):
    preflight_output(options.spec, options.out, options.repo)
    full = check_spec(options.spec)
    need(options.execute, "运行发布/读回操作须显式 --execute；check 是纯输入校验")
    out = ensure_qa(options.out, full, options.repo)
    target = Path(options.target).resolve(strict=True)
    need(target.is_dir(), "要求已存在的外置 target（不运行 Cargo）")
    for root in (full["product"]["root"] + "/source", full["base"]["root"] + "/source", HERE, options.repo):
        if root is not None:
            need(disjoint(target, root), "target 必须与 source、repo、carrier 分离")
    need(disjoint(target, out), "QA 与 target 必须分离")
    out.mkdir()
    command = [sys.executable, "-B", "-X", "utf8", str(HERE / "publication.py"), options.command,
               "--spec", str(Path(options.spec).resolve()), "--out", str(out), "--worker"]
    for key in ("repo", "staged", "proof", "commit"):
        value = getattr(options, key, None)
        if value:
            command += ["--" + key, str(Path(value).resolve()) if key != "commit" else value]
    timeout, idle = TIMEOUTS[options.command]
    run = support_runner()
    extra = {k: "" for k in os.environ if k.upper().startswith("GIT_TRACE") or
             k.upper() in ("GIT_CURL_VERBOSE", "GIT_CONFIG_PARAMETERS") or k.upper().startswith("GIT_CONFIG_")}
    extra.update(PYTHONDONTWRITEBYTECODE="1")
    if options.command == "push":
        original_config = os.environ.get("GIT_CONFIG_GLOBAL") or str(Path.home() / ".gitconfig")
        need(Path(original_config).is_absolute(), "现有 Git 全局配置须为绝对路径")
        extra["HARBOR_PUBLICATION_CREDENTIAL_CONFIG"] = original_config
    execution = run(HERE, target, out, timeout, command=command, extra_env=extra, idle_timeout=idle)
    record = out / "result.json"
    passed = False
    try:
        clean_execution(execution)
        need(record.is_file(), "worker 未产生结果")
        value = load(record)
        # seal proof 由真实 audit 产生，无 passed 字段；其余结果必须显式 passed。
        need(value.get("passed") is True or options.command == "seal" and
             value.get("kind") == "harbordock_fixed_publication45_48", "worker 结果未通过")
        passed = True
    except Error:
        pass
    result = {"schema": 1, "kind": "owned_publication_execution", "command": options.command,
              "passed": passed, "version": full["version"], "spec_sha256": full["spec_sha256"],
              "execution": execution, "result_sha256": file_sha(record) if record.exists() else None,
              "logs": {n: file_sha(out / n) for n in ("stdout.log", "stderr.log") if (out / n).exists()},
              "pending_qualifications": full["pending_qualifications"], "release_qualification": False}
    result.update(pending_conditions=full["pending_conditions"], functional_parity_remaining=full["functional_parity_remaining"])
    save_new(out / "verified.json", result)
    print(json.dumps({"passed": passed, "command": options.command, "out": str(out)}, ensure_ascii=False))
    return 0 if passed else 1


def syntax_and_support():
    paths = sorted(HERE.glob("*.py")) + sorted((HERE / "support").glob("*.py"))
    for p in paths:
        ast.parse(p.read_bytes(), filename=str(p))
    binding = load(HERE / "support/binding.json")
    need(binding["files"] == {"private_desktop.py": file_sha(HERE / "support/private_desktop.py")}, "support 哈希不符")
    return {"passed": True, "python_files": len(paths), "support_sha256": binding["files"]["private_desktop.py"]}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest="command", required=True)
    syntax = subs.add_parser("syntax", help="纯语法与自含依赖哈希检查")
    syntax.add_argument("--out", type=Path, required=True)
    check = subs.add_parser("check", help="纯输入门禁；不写 Git、不联网、不运行产品")
    check.add_argument("--spec", type=Path, required=True)
    check.add_argument("--out", type=Path, required=True)
    for name in TIMEOUTS:
        sub = subs.add_parser(name)
        sub.add_argument("--spec", type=Path, required=True)
        sub.add_argument("--out", type=Path, required=True)
        sub.add_argument("--target", type=Path)
        sub.add_argument("--execute", action="store_true")
        sub.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
        sub.add_argument("--repo", type=Path, required=name in ("stage", "commit", "seal", "push"))
        if name in ("commit", "seal"):
            sub.add_argument("--staged", type=Path, required=True)
        if name == "seal":
            sub.add_argument("--commit", required=True)
        if name in ("push", "readback"):
            sub.add_argument("--proof", type=Path, required=True)
    opts = parser.parse_args(argv)
    try:
        if opts.command == "syntax":
            result = syntax_and_support()
            save_new(opts.out, result)
            print(json.dumps(result, ensure_ascii=False))
            return 0
        if opts.command == "check":
            preflight_output(opts.spec, opts.out)
            full = check_spec(opts.spec)
            out = ensure_qa(opts.out, full)
            out.mkdir()
            result = {"schema": 1, "kind": "publication_input_contract", "passed": True,
                      "version": full["version"], "spec_sha256": full["spec_sha256"],
                      "source_files": len(full["product"]["inventory"]), "source_tree": full["product"]["tree"],
                      "feature_and_release_files": len(full["payloads"]), "archives": 3,
                      "stages": len(full["product"]["stages"]), "network": False, "git_writes": False,
                      "pending_qualifications": full["pending_qualifications"], "release_qualification": False}
            result.update(pending_conditions=full["pending_conditions"], functional_parity_remaining=full["functional_parity_remaining"])
            result.update(delivery_sessions=full["delivery_sessions"], artifact_copy_binding=full["artifact_copy_binding"])
            save_new(out / "verified.json", result)
            print(json.dumps(result, ensure_ascii=False))
            return 0
        if opts.worker:
            return do_worker(opts)
        need(opts.target is not None, "--target 为必需的外置共享 runner 参数")
        return outer(opts)
    except (Error, OSError, KeyError, TypeError, ValueError) as exc:
        if getattr(opts, "out", None) and opts.command == "check" and not opts.out.exists():
            try:
                preflight_output(opts.spec, opts.out)
                opts.out.mkdir(parents=True)
                save_new(opts.out / "failure.json", {"schema": 1, "passed": False, "error": type(exc).__name__ + ": " + str(exc)})
            except (Error, OSError, ValueError):
                pass
        print("publication45-48: " + str(exc), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
