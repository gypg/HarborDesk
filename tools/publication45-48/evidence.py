"""原始 session、累计 target 链和仅文档链接适配的逐字节验证。"""
from pathlib import Path
import io
import posixpath
import re
from urllib.parse import urlsplit, unquote
import zipfile

from contracts import (need, pin, load, pointer, absolute, disjoint, file_sha, sha,
                       clean_execution, unique_paths, zip_inventory, safe_path)


def expand(value, selector):
    """JSON pointer 加显式 * 数组展开；不会扫描磁盘寻找通过记录。"""
    need(isinstance(selector, str) and selector.startswith("/"), "session selector 要求绝对 JSON pointer")
    values = [value]
    for part in selector[1:].split("/"):
        if part == "*":
            need(all(isinstance(v, list) and v for v in values), "session * 必须匹配非空数组")
            values = [item for v in values for item in v]
        else:
            values = [pointer(v, "/" + part) for v in values]
    return values


def check_delivery_sessions(spec, delivery):
    groups = spec.get("delivery_sessions", [])
    need(isinstance(groups, list) and groups, "必须显式提供真实 delivery 原始 session 回执及 selector")
    sessions, records = [], []
    for group in groups:
        rp = pin(group)
        references = delivery.get("receipt_index", []) + list(delivery.get("receipts", {}).values())
        if references and not any(r.get("sha256") == group["sha256"] for r in references):
            wrapper = load(pin(group["delivery_wrapper"]))
            need(any(r.get("sha256") == group["delivery_wrapper"]["sha256"] for r in references) and
                 wrapper.get("raw_receipt_sha256") == group["sha256"], "session 回执未被同一 delivery 哈希引用")
        record = load(rp)
        need(record.get("passed") is True, "delivery 原始回执未通过")
        selectors = group.get("selectors", [])
        need(selectors and len(selectors) == len(set(selectors)), "session selector 为空或重复")
        count = 0
        for selector in selectors:
            values = expand(record, selector)
            sessions += values
            count += len(values)
        records.append({"path": str(rp), "sha256": file_sha(rp), "sessions": count})
    processes = []
    explicit_job_empty, legacy_job_empty = 0, 0
    for session in sessions:
        if "test_command_passed" in session:
            clean_execution(session)
            need(session.get("forced_cleanup", False) is False, "累计 session 强制清理")
            continue
        job_closed = any(row.get("kind") == "job" and row.get("returned") is True
                         for row in session.get("handle_close_results", []))
        job_empty = session["job_empty"] is True if "job_empty" in session else (
            session.get("active_before_cleanup") == 0 and job_closed)
        need(session.get("desktop") == "owned_never_activated" and session.get("activated") is False and
             session.get("forced_cleanup") is False and session.get("hard_timeout_triggered", False) is False and
             job_empty and type(session.get("active_before_cleanup")) is int and session["active_before_cleanup"] == 0 and
             session.get("input_desktop_unchanged") is True and session.get("desktop_handle_released") is True,
             "delivery session 非自然或 Job/Desktop 未释放")
        if "job_empty" in session:
            explicit_job_empty += 1
        else:
            legacy_job_empty += 1
        need(session.get("processes"), "delivery session 无原始进程")
        for process in session["processes"]:
            expected = process.get("expected_exit", 0)
            matched = (type(expected) is int and process.get("exit_code") == expected or
                       expected == "nonzero" and type(process.get("exit_code")) is int and
                       process["exit_code"] != 0 and process.get("exit_matched") is True)
            need(type(process.get("exit_code")) is int and matched and
                 process.get("natural_exit") is True and process.get("forced_cleanup", False) is False and
                 process.get("exit_matched", True) is True,
                 "delivery 子进程未自然退出或预期非零不符")
            processes.append(process)
    need(sessions, "未匹配原始 session")
    counts = delivery.get("counts", {})
    if "owned_desktop_sessions" in counts:
        need(counts["owned_desktop_sessions"] == len(sessions), "delivery session 数量不等于原始完整集合")
    if "registered_processes" in counts:
        need(counts["registered_processes"] == len(processes), "delivery 注册进程数量不完整")
    if "native_sessions" in delivery.get("checks", {}):
        need(delivery["checks"]["native_sessions"] == len(sessions), "delivery 原始 native sessions 不完整")
    return {"sessions": len(sessions), "processes": len(processes), "records": records,
            "explicit_job_empty_sessions": explicit_job_empty, "legacy_zero_and_job_closed_sessions": legacy_job_empty,
            "forced_cleanup": False, "natural_exit_expected": True}


def adaptation_target(value, member, spec):
    """只接受能解析为本 spec 三ZIP、公开回执或已绑定重建入口的精确目标。"""
    need(isinstance(value, str) and value and not any(c in value for c in "\\\r\n"), "链接适配目标无效")
    targets = {a["repository_path"] for a in spec["archives"]}
    targets.update(p["repository_path"] for p in spec.get("published_receipts", []))
    rebuild = spec.get("rebuild", {}).get("member")
    if rebuild and rebuild != "rebuild_source.py":
        targets.add(rebuild)
    parts = urlsplit(value)
    need(not parts.query and not parts.fragment and not parts.username and not parts.password, "链接不得携带查询或身份")
    if parts.scheme or parts.netloc:
        need(parts.scheme == "https" and parts.netloc in ("github.com", "raw.githubusercontent.com"), "链接域名越界")
        prefix = "/gypg/HarborDesk/"
        need(parts.path.startswith(prefix), "链接仓库越界")
        suffix = unquote(parts.path[len(prefix):])
        if parts.netloc == "github.com":
            need(suffix.startswith(("raw/", "blob/")), "链接必须为仓库blob/raw")
            suffix = suffix.split("/", 1)[1]
        refs = ("refs/heads/" + spec.get("branch", "feature/night9-edge-search"),
                spec.get("branch", "feature/night9-edge-search"))
        matched = [t for t in targets if any(suffix == ref + "/" + t for ref in refs) or
                   re.fullmatch(r"[0-9a-f]{40}/" + re.escape(t), suffix)]
    else:
        need(not value.startswith("/") and unquote(value) == value, "相对链接必须为精确仓库路径")
        target = posixpath.normpath(posixpath.join(posixpath.dirname(member), value))
        matched = [t for t in targets if target == t]
        # README 第六项为工具ZIP文件名本身，无路径；只可匹配本版tools精确档名。
        if not matched and member == f"tools/preview{spec['version']}/README.md":
            matched = [a["repository_path"] for a in spec["archives"] if a["role"] == "tools" and
                       value == posixpath.basename(a["repository_path"])]
    need(len(matched) == 1, "适配目标不等于本 spec 精确公开路径")
    safe_path(matched[0])
    return matched[0]


def check_cumulative_artifacts(e, spec, current, base, installer):
    """核验历史同target调用链与冻结副本；共享cache后续复用不改变旧产品身份。"""
    need(e.get("schema") == 1 and e.get("kind") == "cumulative_target_artifact_links" and
         e.get("version") == spec["version"] and e.get("verified_sha256") == spec["verified"]["sha256"] and
         e.get("manifest_sha256") == spec["manifest"]["sha256"] and e.get("source_tree") == current["tree"],
         "artifact links 身份不符")
    target = absolute(e["target_root"], exists=False)
    for product in (current, base):
        need(disjoint(target, Path(product["root"]) / "source"), "same-target 必须外置")
    roots = Path(current["root"]), Path(base["root"])
    expected = {"exe": ("HarborDock.exe", current["exe_sha256"]),
                "installer": ("harbor-update-installer.exe", installer)}
    copies = e.get("frozen_artifacts", {})
    need(set(copies) == set(expected), "冻结副本EXE/安装器绑定不全")
    for role, (leaf, digest) in expected.items():
        need(pin(copies[role], roots[0]) == roots[0] / leaf and copies[role]["sha256"] == digest,
             "冻结product实际副本字节不符")
    # 只接收完整累计中已有的原始receipt，不能用新写的passed摘要替代build。
    runs = e.get("build_runs", {})
    need(set(runs) == {"build", "update46-tools", "update46-native", "version"}, "累计原始build/native/version回执不全")
    raw_runs = {}
    for stage, row in runs.items():
        original = current["stages"][stage]
        rp = pin(row, roots[0])
        need(rp == Path(original["path"]) and row["sha256"] == original["sha256"], "artifact不是完整累计中的原始阶段")
        raw = load(rp)
        clean_execution(raw.get("execution"))
        need(raw.get("passed") is True and raw.get("stage") == stage and
             raw.get("tested_tree") == current["tree"] and raw.get("manifest_sha256") == spec["manifest"]["sha256"],
             "build原始累计输入不符")
        raw_runs[stage] = raw
    for stage, required in (("build", {"build", "--bin", "HarborDock", "harbor-dock-preview"}),
                            ("update46-tools", {"build", "harbor-update-panel", "harbor-update-installer", "--bins"})):
        command = raw_runs[stage].get("command", [])
        need(required <= set(command) and command[1:] == raw_runs[stage]["execution"]["command"][1:],
             "原build命令或实际执行命令不符")
    need(raw_runs["version"]["command"] == [str(roots[0] / "HarborDock.exe"), "--version"], "version不是冻结EXE")
    provenance = e.get("provenance", {})
    reference = load(Path(__file__).parent / "reference-audit.json")["execution_chain"]
    need(set(provenance) == set(reference), "缺少原构建器/共享runner脚本哈希链")
    for role, row in provenance.items():
        pin(row)
        need(row["sha256"] == reference[role]["sha256"], "原构建器/runner与已审查实现不同")
    script_rel = "tools/update46-qa/batch_check.py"
    script_path = pin(e["native_script"], roots[0] / "source")
    need(script_path == roots[0] / "source" / script_rel and
         e["native_script"]["sha256"] == current["inventory"].get(script_rel), "native脚本不是冻结源码")
    native_command = raw_runs["update46-native"]["command"]
    need(len(native_command) == 11 and Path(native_command[4]).resolve() == script_path and
         native_command[5:] == ["--exe", str(roots[0] / "HarborDock.exe"), "--old", str(roots[1] / "HarborDock.exe"),
                                 "--old-proof", str(roots[1] / "verified.json")], "原native调用产品/回退绑定不符")
    script = script_path.read_text("utf8")
    need("os.environ['CARGO_TARGET_DIR']" in script and "target / 'debug' / name" in script and
         "side_by_side_installer=str(packaged_helper)" in script, "native脚本的target/copy语义改变")
    if "cumulative_run" in e:
        row = e["cumulative_run"]
        record = load(pin(row))
        command = pointer(record, row["command_pointer"])
        need(isinstance(command, list) and all(isinstance(arg, str) for arg in command), "原run命令非字符串数组")
        for flag, path in (("--target-cache", target), ("--out", roots[0]), ("--manifest", Path(spec["manifest"]["path"]))):
            need(command.count(flag) == 1 and command.index(flag) + 1 < len(command) and
                 Path(command[command.index(flag)+1]).resolve() == path, "原run.json target/product/manifest断裂")
    native_path = pin(e["native"], current["root"])
    native = load(native_path)
    need(native_path.parent == Path(current["stages"]["update46-native"]["path"]).parent and
         native.get("passed") is True and native.get("exe_sha256") == current["exe_sha256"] and
         native.get("old_exe_sha256") == base["exe_sha256"] and native.get("installer_sha256") == installer and
         native.get("fixture_sha256", {}).get("harbor-update-installer.exe") == installer and
         Path(native["side_by_side_installer"]).resolve() == Path(current["root"]) / "harbor-update-installer.exe",
         "累计 native 实际产品和安装器绑定不符")
    processes = native.get("actual_processes", [])
    need(processes and native.get("direct_process_count") == len(processes), "native 原始进程不全")
    for process in processes:
        need(process.get("natural_exit") is True and process.get("forced_cleanup") is False and
             process.get("exit_code") == 0, "native 非自然退出")
    for label, binary in (("actual-install", "update-installer-qa.exe"), ("transfer", "update-download-qa.exe")):
        rows = [p for p in processes if p.get("label") == label]
        need(len(rows) == 1 and Path(rows[0]["command"][0]).resolve() == target / "debug" / binary,
             "native 使用不同 target 的 QA 输出")
    return {"kind": "historical_same_target_frozen_copy_binding", "target_root": str(target),
            "cache_read": False, "frozen_artifacts": copies, "build_runs": runs,
            "native_sha256": e["native"]["sha256"], "native_script_sha256": e["native_script"]["sha256"],
            "target_binding": "original cumulative run and native commands" if "cumulative_run" in e else
                              "audited builder/runner target flow and original native commands"}


def check_archive_bindings(spec, delivery, inventories):
    claims = spec.get("archive_claims", {})
    need(set(claims) == {"trial", "source", "tools"}, "三ZIP必须绑定真实 delivery 的逐个原始哈希字段")
    archives = {row["role"]: row for row in spec["archives"]}
    for role in ("trial", "source"):
        need(pointer(delivery, claims[role]) == archives[role]["sha256"], "trial/source ZIP 不同于已验收字节")
    if "archive_adaptation" not in spec:
        need(pointer(delivery, claims["tools"]) == archives["tools"]["sha256"], "tools ZIP 不是已验收或显式适配版本")
        return
    a = load(pin(spec["archive_adaptation"]))
    need(a.get("schema") == 1 and a.get("kind") == "exact_carrier_link_adaptation" and
         a.get("version") == spec["version"] and a.get("delivery_sha256") == spec["delivery"]["sha256"] and
         a.get("tools_sha256") == archives["tools"]["sha256"], "carrier 适配身份不符")
    old_path = pin(a["original_tools"])
    need(a["original_tools"]["sha256"] == pointer(delivery, claims["tools"]), "适配的原始tools不是已通过版本")
    old_inventory = zip_inventory(old_path.read_bytes())
    changed = [name for name in old_inventory if old_inventory.get(name) != inventories["tools"].get(name)]
    need(set(old_inventory) == set(inventories["tools"]), "适配只能替换成员字节，不能增删载体")
    edits = a.get("edits", [])
    unique_paths(e["member"] for e in edits)
    need(sorted(changed) == sorted(e["member"] for e in edits) and edits, "适配必须列全实际变化的成员")
    if spec["version"] == 48:
        leaves = {"trial": "HarborDock-preview48-47-trial-1.zip", "source": "HarborDock-preview48-development-source-1.zip",
                  "tools": "HarborDock-preview48-delivery-tools-2.zip"}
        need(all(archives[role]["repository_path"] == "docs/downloads/" + leaf for role, leaf in leaves.items()) and
             old_path.name == "HarborDock-preview48-delivery-tools-1.zip", ".48适配必须保留trial/source -1并只新增tools -2")
        required_members = {"docs/preview-48.md", "tools/preview48/README.md"}
        need({e["member"] for e in edits} == required_members, ".48适配必须精确改变两份说明文档")
        for edit in edits:
            doc = edit["member"].startswith("docs/")
            expected = [{"before": ("../downloads/" if doc else "../../downloads/") +
                         (leaf.replace("tools-2.zip", "tools-1.zip") if role == "tools" else leaf),
                         "after": ("downloads/" if doc else "../../docs/downloads/") + leaf,
                         "count": 1, "repository_path": "docs/downloads/" + leaf} for role, leaf in leaves.items()]
            need(edit["replacements"] == expected, ".48适配只接受精确六链接及每项一次的替换")
    with zipfile.ZipFile(old_path) as old, zipfile.ZipFile(archives["tools"]["path"]) as new:
        total = 0
        for edit in edits:
            name = safe_path(edit["member"])
            need(name == f"docs/preview-{spec['version']}.md" or name == f"tools/preview{spec['version']}/README.md",
                 "链接适配只允许该版精确说明文档")
            raw = old.read(name)
            need(sha(raw) == edit["before_sha256"], "适配原文档哈希不符")
            for replacement in edit["replacements"]:
                before = replacement["before"].encode("utf8")
                after = replacement["after"].encode("utf8")
                count = replacement["count"]
                need(type(count) is int and count > 0 and before != after and raw.count(before) == count,
                     "适配链接替换必须精确匹配次数")
                target = adaptation_target(replacement["after"], name, spec)
                if "repository_path" in replacement:
                    need(replacement["repository_path"] == target, "适配声明的公开目标不符")
                raw = raw.replace(before, after)
                total += count
            need(raw == new.read(name) and sha(raw) == edit["after_sha256"], "文档除精确链接外有其他变化")
    if spec["version"] == 46:
        need(total == 6, ".46 tools -2 必须精确替换6个下载链接")
    if spec["version"] == 48:
        need(total == 6, ".48 tools -2 必须精确替换6个下载链接")
