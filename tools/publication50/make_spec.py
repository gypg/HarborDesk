#!/usr/bin/env python3
"""从显式 request 计算 spec 哈希；不扫描 W，不创建合格发布。"""
from __future__ import annotations

import argparse
import copy
from pathlib import Path
import json
import sys
import zipfile

sys.dont_write_bytecode = True
from contracts import (VERSIONS, REMOTE, BRANCH, HEX40, Error, need, absolute, safe_path, file_sha,
                       sha, load, save_new, disjoint, unique_paths, check_standalone_rebuild, check_published_receipt,
                       paired_installer_declaration, pin as check_pin)


def make_pin(value):
    p = absolute(value)
    need(p.is_file(), "显式输入不存在：" + str(p))
    return {"path": str(p), "sha256": file_sha(p), "bytes": p.stat().st_size}


def build(request):
    number = request.get("version")
    need(type(number) is int and number in VERSIONS, "要求整数版本45..48")
    need(HEX40.fullmatch(str(request.get("expected_head", ""))), "expected_head 必须是主线审阅的实际40位父提交")
    root, base = absolute(request["product_root"]), absolute(request["base_root"])
    pins = {"manifest": make_pin(request["manifest"]), "delivery": make_pin(request["delivery"]),
            "verified": make_pin(str(root / "verified.json")), "source": make_pin(str(root / "source.json")),
            "base_verified": make_pin(str(base / "verified.json")), "base_source": make_pin(str(base / "source.json"))}
    if number >= 46:
        pins["artifact_evidence"] = make_pin(request["artifact_evidence"])
    if number in (45, 46) or request.get("integration"):
        pins["integration"] = make_pin(request.get("integration") or str(root / "integration.json"))
    if number in (49, 50):
        pins["support_integration"] = make_pin(request["support_integration"])
    if request.get("archive_adaptation"):
        pins["archive_adaptation"] = make_pin(request["archive_adaptation"])
    spec = {"schema": 1, "version": number, "repository": REMOTE, "branch": BRANCH,
            "expected_head": request["expected_head"], "product_root": str(root), "base_root": str(base), **pins,
            "delivery_claims": request["delivery_claims"], "archives": [], "release_files": [], "published_receipts": [],
            "delivery_sessions": request["delivery_sessions"], "archive_claims": request["archive_claims"],
            "extra_input_tools": [],
            "support_source_paths": request.get("support_source_paths", []), "readme_block": make_pin(request["readme_block"]),
            "release_qualification": False, "artifacts": {"exe": make_pin(str(root / "HarborDock.exe"))}}
    if "revision" in request:
        from contracts import revision50_archives
        revision50_archives(request)
        spec["revision"] = request["revision"]
        spec["revision_parent_publication"] = copy.deepcopy(request["revision_parent_publication"])
    if number >= 46:
        spec["artifacts"]["installer"] = make_pin(str(root / "harbor-update-installer.exe"))
    receipt_paths = request.get("receipt_paths", {})
    for role, row in pins.items():
        name = safe_path(receipt_paths.get(role, f"tools/preview{number}/receipts/{role}.json"))
        spec["published_receipts"].append({**row, "repository_path": name})
        spec["release_files"].append({"path": name, "origin": row["path"], "sha256": row["sha256"], "bytes": row["bytes"]})
    for row in request["archives"]:
        pin = make_pin(row["path"])
        ar = {**pin, "role": row["role"], "repository_path": safe_path(row["repository_path"]),
              "source_prefix": row.get("source_prefix", "")}
        if "revision" in row:
            ar["revision"] = row["revision"]
        if "paired_installers48" in row:
            need(number == 48, "双安装器声明仅可用于 .48")
            ar["paired_installers48"] = copy.deepcopy(row["paired_installers48"])
            members = paired_installer_declaration(ar, spec["artifacts"]["exe"]["sha256"],
                                                  load(pins["base_verified"]["path"])["exe_sha256"],
                                                  spec["artifacts"]["installer"]["sha256"])
            for member_row in members:
                for key in ("artifact", "verified", "native_stage", "native"):
                    check_pin(member_row[key])
            check_pin(ar["paired_installers48"]["base_publication"]["proof"])
        if "paired_installers49" in row or "auxiliary49" in row:
            from contracts import paired_installer_declaration49
            need(number == 49, "49资产仅可用于49")
            ar["paired_installers49"] = copy.deepcopy(row["paired_installers49"])
            ar["auxiliary49"] = copy.deepcopy(row["auxiliary49"])
            members49 = paired_installer_declaration49(ar, spec["artifacts"]["exe"]["sha256"], load(pins["base_verified"]["path"])["exe_sha256"], spec["artifacts"]["installer"]["sha256"])
            for member49 in members49:
                for key49 in ("artifact", "verified", "native_stage", "native"):
                    check_pin(member49[key49])
            check_pin(ar["paired_installers49"]["base_publication"]["proof"])
            for member49 in ar["auxiliary49"]["members"]: check_pin(member49["artifact"])
        if "paired_installers50" in row or "auxiliary50" in row:
            from contracts import paired_installer_declaration50, auxiliary50_declaration
            need(number == 50 and row["role"] == "trial", "50资产仅可用于50trial")
            ar["paired_installers50"] = copy.deepcopy(row["paired_installers50"])
            ar["auxiliary50"] = copy.deepcopy(row["auxiliary50"])
            members50 = paired_installer_declaration50(ar,spec["artifacts"]["exe"]["sha256"],
                load(pins["base_verified"]["path"])["exe_sha256"],spec["artifacts"]["installer"]["sha256"])
            for member50 in members50:
                for key50 in ("artifact","verified","native_stage","native"): check_pin(member50[key50])
            check_pin(ar["paired_installers50"]["base_publication"]["proof"])
            for member50 in ar["auxiliary50"]["members"]: check_pin(member50["artifact"])
            for product50 in ar["auxiliary50"]["products"]:
                for key50 in ("source","verified","native_stage","native"): check_pin(product50[key50])
        spec["archives"].append(ar)
        spec["release_files"].append({"path": ar["repository_path"], "origin": ar["path"],
                                      "sha256": ar["sha256"], "bytes": ar["bytes"]})
    for row in request.get("release_files", []):
        pin = make_pin(row["origin"])
        spec["release_files"].append({"path": safe_path(row["path"]), "origin": pin["path"],
                                      "sha256": pin["sha256"], "bytes": pin["bytes"]})
    for row in request.get("extra_input_tools", []):
        pin = make_pin(row["origin"])
        precise = {"path": safe_path(row["path"]), "origin": pin["path"], "sha256": pin["sha256"], "bytes": pin["bytes"]}
        spec["extra_input_tools"].append(precise)
        if precise["path"] not in {r["path"] for r in spec["release_files"]}:
            spec["release_files"].append(precise)
    unique_paths(r["path"] for r in spec["release_files"])
    for row in request.get("published_receipts", []):
        # 已生成的必需 pins 不重复列；额外 pin 原样校验并发布，禁止重算掩盖输入错误。
        declared = next((r for r in request.get("release_files", []) if r["path"] == row["repository_path"]), None)
        if declared is not None:
            for key in ("sha256", "bytes"):
                if key in declared:
                    need(declared[key] == row[key], "额外公开回执与 request.release_files 显式 pin 不符")
        check_published_receipt(row, spec["release_files"])
        spec["published_receipts"].append(dict(row))
    unique_paths(r["repository_path"] for r in spec["published_receipts"])
    tools = [a for a in spec["archives"] if a["role"] == "tools"]
    need(len(tools) == 1, "要求一个 tools ZIP")
    rebuild = request["rebuild"]
    member = safe_path(rebuild["member"])
    with zipfile.ZipFile(tools[0]["path"]) as package:
        data = package.read(member)
    spec["rebuild"] = {"member": member, "sha256": sha(data),
                       "args": rebuild.get("args", ["{source_zip}", "{output}", "--source-only"]),
                       "source_subdir": safe_path(rebuild["source_subdir"]), "timeout_seconds": rebuild["timeout_seconds"]}
    if "standalone_rebuild" in request:
        # 显式 pin 原样保留；错误声明不能通过重新计算哈希或长度被修正为通过。
        spec["standalone_rebuild"] = request["standalone_rebuild"]
    check_standalone_rebuild({**request, "rebuild": spec["rebuild"]}, data)
    check_standalone_rebuild(spec, data)
    return spec


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--request", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    opts = parser.parse_args(argv)
    try:
        request = load(opts.request)
        out = opts.out.resolve()
        for name in ("product_root", "base_root"):
            need(disjoint(out, request[name]), "spec 不能写入冻结 product")
        value = build(request)
        save_new(out, value)
        print(json.dumps({"written": str(out), "version": value["version"], "spec_sha256": file_sha(out),
                          "status": "input_created_requires_check", "release_qualification": False}, ensure_ascii=False))
        return 0
    except (Error, OSError, KeyError, TypeError, ValueError, zipfile.BadZipFile) as exc:
        print("make_spec: " + str(exc), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
