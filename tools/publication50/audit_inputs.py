#!/usr/bin/env python3
"""纯输入复验当前封存：只在显式 --out 下新增证据和可填写 request。"""
import argparse
import concurrent.futures
import json
from pathlib import Path
import sys
import zipfile

sys.dont_write_bytecode = True
import contracts as C
import evidence as E
import git_release as G
import make_spec as M


def pinned(path, **extras):
    return {**M.make_pin(str(path)), **extras}


def audit(qa, worktree, out):
    qa, worktree = C.absolute(str(qa)), C.absolute(str(worktree))
    out = Path(out).resolve()
    C.need(out.is_relative_to(Path(__file__).resolve().parent) and not out.exists(), "审核输出必须为sidecar内新目录")
    out.mkdir()
    inputs = {44: ("product44-3", "account44-manifest-3.json"),
              45: ("product45-2", "organizer45-manifest-2.json"),
              46: ("product46-8", "update46-manifest-8.json"),
              47: ("product47-2", "next-stage47-preparation/prepared47-3/manifest.json")}

    def product(item):
        number, (folder, manifest) = item
        root = qa / folder
        value = C.check_product(root, pinned(root / "verified.json"), pinned(root / "source.json"), number,
                                C.load(qa / manifest))
        feature = C.select_feature_paths(number, C.load(qa / manifest), value["source_meta"], value["inventory"]) if number >= 45 else []
        if number in (45, 46):
            C.check_integration(pinned(root / "integration.json"), root, number, feature, value["inventory"])
        receipt = {"passed": True, "product": str(root), "verified": pinned(root / "verified.json"),
                   "manifest": pinned(qa / manifest), "source_files": len(value["inventory"]),
                   "source_tree": value["tree"], "stages": len(value["stages"]), "feature_paths": feature,
                   "network": False, "product_executed": False}
        C.save_new(out / f"product{number}.json", receipt)
        return number, value

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        products = dict(pool.map(product, inputs.items()))
    reports = {}
    for number in (45, 46):
        n = qa / f"next-delivery{number}"
        path = n / ("b2/seal/delivery.json" if number == 45 else "qa-20261213-015414-87ea0218/delivery/verified.json")
        delivery = C.load(path)
        if number == 45:
            groups = [("b2/p/receipt.json", ["/scenarios/*/visits/*/native"]),
                      ("b2/x/verified.json", ["/menu/*/native", "/preferences/*/visits/*/native", "/restart/native"]),
                      ("b2/k/trial-verification/verified.json", ["/hosts/*/native"]),
                      ("b2/g/verified.json", ["/launches/*/native"])]
            archives = delivery["download_archives"]
        else:
            groups = [("qa-20261213-015414-87ea0218/pair-3/receipt.json", ["/identity", "/scenarios/*/visits/*/native"]),
                      (delivery["receipts"]["package.json"]["path"], ["/hosts/*/native"]),
                      ("qa-20261213-015414-87ea0218/gui-2/verified.json", ["/launches/*/native"]),
                      ("qa-20261213-015414-87ea0218/source-only-2/verified.json", ["/native"]),
                      ("qa-20261213-015414-87ea0218/contracts-3/verified.json", ["/native"])]
            archives = [{**a, "path": str(n / a["path"])} for a in delivery["downloads"][:3]]
        sessions = [pinned(n / rel, selectors=selectors) for rel, selectors in groups]
        # .46 public pair.json pins its raw receipt by an explicit hash in the public wrapper.
        if number == 46:
            public = C.load(n / delivery["receipts"]["pair.json"]["path"])
            C.need(public["raw_receipt_sha256"] == sessions[0]["sha256"], "配对原始receipt未被公开wrapper绑定")
            sessions[0]["delivery_wrapper"] = pinned(n / delivery["receipts"]["pair.json"]["path"])
        session_result = E.check_delivery_sessions({"delivery_sessions": sessions}, delivery)
        current, base = products[number], products[number - 1]
        package_results = []
        for role, row in zip(("trial", "source", "tools"), archives):
            archive = pinned(row["path"], role=role, source_prefix="HarborDesk/" if role == "source" else "")
            C.need(archive["sha256"] == row["sha256"], "delivery三ZIP哈希变化")
            result = C.verify_zip(Path(row["path"]).read_bytes(), archive, current["inventory"],
                                  current["exe_sha256"], base["exe_sha256"],
                                  C.file_sha(qa / "product46-8/harbor-update-installer.exe") if number == 46 else None)
            package_results.append({"role": role, "files": len(result), **archive})
        report = {"passed": True, "delivery": pinned(path), "sessions": session_result,
                  "archives": package_results, "pending_qualifications": delivery["pending_qualifications"],
                  "pending_conditions": delivery.get("pending_conditions", []), "release_qualification": False}
        C.save_new(out / f"delivery{number}.json", report)
        reports[number] = report
        if number != 45:
            continue
        # 精确已封存 carrier 与 tools ZIP 中的3个保护工具，均来自显式成员表。
        whitelist = C.load(n / "readback2/exact-whitelist.json")
        releases = [{"path": r["path"], "origin": r["source"]} for r in whitelist["paths"] if not r["path"].endswith(".zip")]
        with zipfile.ZipFile(archives[2]["path"]) as package:
            for member in package.namelist():
                if member != "rebuild_source.py" and member not in {r["path"] for r in releases}:
                    releases.append({"path": member, "origin": str(n / "carrier2" / member)})
        block = out / "readme45-block.md"
        block.write_text("<!-- cumulative-release -->\nHarborDock 当前累计版本：0.6.0-preview.45，保留 .44 回退。\n\n" +
                         "\n".join(f"- [{Path(r['path']).name}]({r['target_path']})" for r in archives) +
                         "\n<!-- /cumulative-release -->\n", encoding="utf8")
        request = {"version": 45, "expected_head": G.text(worktree, "rev-parse", "HEAD"),
                   "product_root": current["root"], "base_root": base["root"], "manifest": str(qa / inputs[45][1]),
                   "integration": str(qa / "product45-2/integration.json"), "delivery": str(path),
                   "delivery_claims": {"product_sha256": "/product_identity/exe_sha256", "base_sha256": "/rollback_identity/exe_sha256",
                                       "source_tree": "/product_identity/source_tree", "source_files": "/product_identity/source_files",
                                       "verified_sha256": "/product_identity/verified_sha256", "pending_qualifications": "/pending_qualifications",
                                       "jobs_empty": "/checks/all_jobs_empty"},
                   "delivery_sessions": sessions,
                   "archive_claims": {role: f"/download_archives/{i}/sha256" for i, role in enumerate(("trial", "source", "tools"))},
                   "archives": [{"role": role, "path": r["path"], "repository_path": r["target_path"],
                                 "source_prefix": "HarborDesk/" if role == "source" else ""}
                                for role, r in zip(("trial", "source", "tools"), archives)],
                   "release_files": releases, "support_source_paths": [], "extra_input_tools": [], "readme_block": str(block),
                   "rebuild": {"member": "rebuild_source.py", "args": ["{source_zip}", "{output}"],
                               "source_subdir": "HarborDesk", "timeout_seconds": 1800}}
        C.save_new(out / "request45.json", request)
        spec = M.build(request)
        C.save_new(out / "spec45.json", spec)
        full = C.check_spec(out / "spec45.json")
        C.save_new(out / "spec45-check.json", {"passed": True, "spec": pinned(out / "spec45.json"),
                   "features": len(full["integration_hashes"]), "payloads": len(full["payloads"]), "expected_head": spec["expected_head"],
                   "delivery_sessions": full["delivery_sessions"], "network": False, "git_writes": False,
                   "release_qualification": False})
    summary = {"schema": 1, "passed": True, "kind": "real_frozen_input_readonly_audit", "products": list(products),
               "deliveries": list(reports), "spec45_passed": True, "network": False, "git_writes": False,
               "cargo": False, "product_executed": False, "release_qualification": False}
    C.save_new(out / "verified.json", summary)
    return summary


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--qa-root", type=Path, required=True)
    p.add_argument("--worktree", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    try:
        print(json.dumps(audit(args.qa_root, args.worktree, args.out), ensure_ascii=False))
    except Exception as exc:
        if args.out.is_dir():
            C.save_new(args.out / "failure.json", {"passed": False, "error": type(exc).__name__ + ": " + str(exc)})
        raise
