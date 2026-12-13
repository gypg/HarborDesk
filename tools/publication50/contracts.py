"""HarborDock .45–.48 的显式输入、冻结树、回执和 ZIP 契约。仅使用标准库。"""
from __future__ import annotations

import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import zipfile

VERSIONS = (45, 46, 47, 48, 49, 50)
BRANCH = "feature/night9-edge-search"
SLUG = "gypg/HarborDesk"
REMOTE = "https://github.com/" + SLUG + ".git"
RAW = "https://raw.githubusercontent.com/" + SLUG
HEX256 = re.compile(r"[0-9a-f]{64}\Z")
HEX40 = re.compile(r"[0-9a-f]{40}\Z")
PRODUCT_ONLY = {"Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
                "crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs"}
PREFIXES = {
    45: ("crates/icon-collections/", "tools/icon-collections45-qa/"),
    46: ("crates/update-installer/", "crates/update-panel/", "tools/update46-qa/"),
    47: ("crates/online-music/", "crates/music-lyrics/", "crates/music-panel/",
         "tools/media47-qa/"),
    48: ("crates/calendar-widget/", "crates/shared-widgets/", "tools/calendar48-qa/"),
    49: ("crates/desktop-icon-visibility/", "crates/taskbar34-live/", "crates/taskbar-preview/", "tools/desktop49-qa/"),
    50: ("crates/online-music/", "crates/music-library/", "crates/music-lyrics/", "crates/music-lyrics-window/",
         "crates/music-panel/", "crates/music-playback/", "crates/music-transport/", "crates/music-visuals/",
         "tools/music50-qa/", "tools/group1-path-qa/", "tools/preview50/"),
}
EXTRA46 = {"crates/settings-panel/src/tests.rs", "crates/widget-layout/src/store.rs",
           "crates/widget-layout/src/store/tests.rs"}
EXTRA47 = {"crates/dock-appearance/src/lib.rs", "crates/dock-appearance/src/storage.rs",
           "crates/dock-appearance/src/tests.rs", "crates/update-installer/src/bin/qa.rs",
           "crates/update-panel/src/loopback_qa.rs", "tools/update46-qa/batch_check.py",
           "tools/update46-qa/helper_native.py", "tools/update46-qa/test_batch_check.py"}
EXTRA48 = {"crates/update-installer/src/bin/qa.rs", "crates/update-panel/src/loopback_qa.rs",
           "tools/update46-qa/batch_check.py", "tools/update46-qa/helper_native.py", "tools/update46-qa/test_batch_check.py"}
EXTRA50 = frozenset(('crates/desktop-icon-visibility/src/qa_native.rs', 'crates/app-preferences/src/store.rs', 'crates/app-preferences/src/tests.rs', 'crates/clock-widget/src/persistence.rs', 'crates/clock-widget/src/persistence/tests.rs', 'crates/update-installer/src/bin/qa.rs', 'crates/update-panel/src/loopback_qa.rs', 'crates/widget-layout/src/store.rs', 'crates/widget-layout/src/store/tests.rs', 'tools/update46-qa/batch_check.py', 'tools/update46-qa/helper_native.py', 'tools/update46-qa/test_batch_check.py'))
COMMON_STAGES = {"workspace", "doctests", "build", "fixture-build", "version", "settings",
                 "account", "widget-style", "performance", "account-native", "settings-native",
                 "widget-style-native", "performance-check", "performance-native", "clock-check",
                 "organizer-model", "organizer-native",
                 "calendar-check", "capture-check", "countdown-check", "taskbar-check"}
MAX_FILE = 512 * 1024 * 1024
MAX_UNPACKED = 2 * 1024 * 1024 * 1024


class Error(RuntimeError):
    pass


def need(ok, message):
    if not ok:
        raise Error(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    h = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def blob_sha(data):
    return hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()


def load(path):
    try:
        return json.loads(Path(path).read_bytes())
    except (OSError, ValueError) as exc:
        raise Error(f"JSON 读取失败：{path}: {exc}") from exc


def save_new(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as stream:
        stream.write((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf8"))


def safe_path(name):
    need(isinstance(name, str) and name, "路径必须为非空字符串")
    need(not any(c in name for c in "\\:*?[]\"<>|\0") and all(ord(c) >= 32 for c in name),
         f"路径含非法字符：{name!r}")
    path = PurePosixPath(name)
    need(not path.is_absolute() and path.as_posix() == name and
         all(p not in (".", "..", "") and not p.endswith((".", " ")) for p in path.parts),
         f"路径必须是规范相对路径：{name}")
    need(all(p.casefold() != ".git" and p.split(".")[0].upper() not in
             {"CON", "PRN", "AUX", "NUL", *[f"COM{i}" for i in range(10)],
              *[f"LPT{i}" for i in range(10)]} for p in path.parts), f"保留路径：{name}")
    return name


def unique_paths(names):
    names = list(names)
    for name in names:
        safe_path(name)
    lowered = [n.casefold() for n in names]
    need(len(lowered) == len(set(lowered)), "路径重复或大小写碰撞")
    all_names = set(lowered)
    for name in lowered:
        need(not any(str(p) in all_names for p in PurePosixPath(name).parents if str(p) != "."),
             f"文件与父目录碰撞：{name}")
    return names


def no_links(path):
    path = Path(path).absolute()
    for item in (path, *path.parents):
        if item.exists():
            meta = item.lstat()
            need(not item.is_symlink() and not getattr(meta, "st_file_attributes", 0) & 0x400,
                 f"输入含链接或重解析点：{item}")


def absolute(value, exists=True):
    need(isinstance(value, str) and Path(value).is_absolute(), f"要求绝对路径：{value!r}")
    path = Path(value)
    no_links(path)
    return path.resolve(strict=exists)


def disjoint(a, b):
    a, b = Path(a).resolve(), Path(b).resolve()
    return not (a == b or a.is_relative_to(b) or b.is_relative_to(a))


def pin(row, within=None):
    need(isinstance(row, dict), "要求 path/sha256 输入绑定")
    path = absolute(row.get("path"))
    need(path.is_file(), f"输入文件不存在：{path}")
    if within is not None:
        need(path.is_relative_to(within), f"输入超出指定根：{path}")
    need(HEX256.fullmatch(str(row.get("sha256", ""))), f"无效 SHA256：{path}")
    need(file_sha(path) == row["sha256"], f"输入哈希变化：{path}")
    if "bytes" in row:
        need(type(row["bytes"]) is int and path.stat().st_size == row["bytes"], f"输入长度变化：{path}")
    return path


def inventory(root):
    root = absolute(str(root))
    need(root.is_dir(), f"源码根不存在：{root}")
    rows = {}
    for folder, dirs, files in os.walk(root, followlinks=False):
        for leaf in dirs + files:
            p = Path(folder) / leaf
            no_links(p)
        for leaf in files:
            p = Path(folder) / leaf
            rows[p.relative_to(root).as_posix()] = file_sha(p)
    unique_paths(rows)
    need(rows, "源码树为空")
    return rows


def tree_digest(rows):
    return sha(json.dumps(sorted(rows.items()), ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def pointer(value, selector):
    need(isinstance(selector, str) and selector.startswith("/"), "JSON pointer 必须以 / 开始")
    try:
        for part in selector[1:].split("/"):
            part = part.replace("~1", "/").replace("~0", "~")
            value = value[int(part)] if isinstance(value, list) else value[part]
        return value
    except (KeyError, IndexError, ValueError, TypeError) as exc:
        raise Error(f"回执缺少字段：{selector}") from exc


def clean_execution(execution):
    need(isinstance(execution, dict), "缺少原始 execution")
    required = ("test_command_passed", "natural_exit", "job_empty_before_close",
                "job_empty_after_cleanup", "isolation_checks_passed", "assigned_before_resume",
                "input_desktop_never_activated", "input_desktop_unchanged")
    need(all(execution.get(k) is True for k in required), "阶段未自然退出或隔离/Job不完整")
    need(execution.get("exit_code") == 0 and execution.get("timed_out") is False and
         not execution.get("termination_reason") and not execution.get("error_type") and
         not execution.get("cleanup_errors"), "阶段退出码、超时或清理状态失败")


def check_product(root, verified_pin, source_pin, number, manifest=None):
    root = absolute(str(root))
    verified_path, source_path = pin(verified_pin, root), pin(source_pin, root)
    need(verified_path == root / "verified.json" and source_path == root / "source.json",
         "累计身份必须绑定本 product 的 verified.json/source.json")
    verified, meta = load(verified_path), load(source_path)
    if number == 50 and root.name == "product50-5":
        verified = complete50_counts(root, verified)
    version = f"0.6.0-preview.{number}"
    need(verified.get("schema") == 1 and verified.get("kind") == "hash_pinned_cumulative_rust_batch" and
         verified.get("version") == "HarborDesk Dock " + version and verified.get("passed") is True and
         verified.get("source_preserved") is True and verified.get("release_qualification") is False,
         "累计 verified 身份或资格不符")
    need(meta.get("version") == version and meta.get("baseline_preserved") is True and
         meta.get("outside_allowed") == [], "冻结 source 元数据不符")
    rows = inventory(root / "source")
    need(len(rows) == meta.get("files") == verified.get("files") and
         tree_digest(rows) == meta.get("tree") == verified.get("tree"), "完整 source inventory/tree 不符")
    exe = root / "HarborDock.exe"
    no_links(exe)
    need(exe.is_file() and file_sha(exe) == verified.get("exe_sha256"), "累计 EXE 哈希不符")
    stages = verified.get("stages")
    need(isinstance(stages, dict) and COMMON_STAGES <= set(stages), "累计阶段缺失")
    if number >= 45:
        need({"organizer45", "organizer45-native"} <= set(stages), "累计缺少收纳 .45 阶段")
    if number >= 46:
        need({"update46", "update46-tools", "update46-native"} <= set(stages), "累计缺少更新安装阶段")
    if number >= 47:
        need({"media47-tools", "media47-native"} <= set(stages), "累计缺少媒体 .47 阶段")
    if number >= 48:
        need({"calendar48", "calendar48-tools", "calendar48-native", "calendar48-material-contracts"} <= set(stages),
             "累计缺少日历 .48 阶段")
    definitions = {}
    if manifest is not None:
        definitions = {r["name"]: r for r in manifest["stages"]}
        need(len(definitions) == len(manifest["stages"]) and set(stages) == set(definitions),
             "verified 阶段必须精确等于 manifest 全部阶段")
    checked = {}
    for name, summary in stages.items():
        safe_path(name)
        need("/" not in name and summary.get("passed") is True and summary.get("natural_exit") is True,
             f"累计阶段失败：{name}")
        rel = safe_path(summary.get("receipt", name + "/receipt.json"))
        raw_path = pin({"path": str(root / rel), "sha256": summary.get("receipt_sha256")}, root)
        raw = load(raw_path)
        need(raw.get("passed") is True and raw.get("stage") == name and
             raw.get("version") == verified["version"] and raw.get("tested_tree_preserved") is True and
             raw.get("tested_tree") == verified["tree"] and raw.get("tested_files") == len(rows) and
             raw.get("manifest_sha256") == verified.get("manifest_sha256"), f"阶段输入身份不符：{name}")
        execution = raw.get("execution")
        clean_execution(execution)
        for leaf, digest in raw.get("logs", {}).items():
            safe_path(leaf)
            pin({"path": str(raw_path.parent / leaf), "sha256": digest}, root)
        need({"stdout.log", "stderr.log"} <= set(raw.get("logs", {})), f"缺少原始日志：{name}")
        if name in definitions:
            definition = definitions[name]
            need(execution.get("timeout_seconds") == definition["timeout_seconds"], f"原总时限变化：{name}")
            if "idle_timeout_seconds" in definition:
                need(execution.get("idle_timeout_seconds") == definition["idle_timeout_seconds"], f"闲置时限变化：{name}")
            if "tests" in definition:
                counts = summary.get("counts", {})
                need(counts.get("failed") == 0 and counts.get("passed") == definition["tests"]["passed"] and
                     counts.get("ignored") == definition["tests"].get("ignored", 0) and
                     summary.get("targets") == definition["tests"]["targets"], f"计数不符：{name}")
                audit = raw.get("audit", {})
                need(audit.get("top_level_summary") == counts and
                     audit.get("top_level_completed_targets") == summary["targets"], f"原始计数不符：{name}")
        if number == 50 and name in ("workspace", "doctests") and manifest is not None:
            config = definitions[name]
            audit = raw.get("audit") or recount50_receipt(raw_path.parent, raw)
            need(summary["counts"] == audit["top_level_summary"] and summary["targets"] == audit["top_level_completed_targets"],
                 "原完整当前计数与两路日志不符")
            need(audit["top_level_summary"]["ignored"] == config["expected_ignored"] and
                 audit["top_level_summary"]["passed"] >= config["minimum_passed"] and
                 audit["top_level_completed_targets"] >= config["minimum_targets"], "当前计数未达到原manifest门")
        checked[name] = {"path": str(raw_path), "sha256": file_sha(raw_path)}
    need(verified.get("stages", {}).get("workspace", {}).get("counts", {}).get("failed") == 0,
         "workspace 未完整通过")
    return {"root": str(root), "verified": verified, "source_meta": meta, "inventory": rows,
            "tree": tree_digest(rows), "exe_sha256": file_sha(exe), "stages": checked}


def zip_inventory(data):
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as package:
            infos = package.infolist()
            unique_paths(i.filename.rstrip("/") for i in infos)
            need(sum(i.file_size for i in infos) <= MAX_UNPACKED, "ZIP 解压总长越界")
            need(package.testzip() is None, "ZIP 实际 CRC 失败")
            rows = {}
            for info in infos:
                mode = info.external_attr >> 16
                need(not stat.S_ISLNK(mode) and (not stat.S_IFMT(mode) or
                     stat.S_ISREG(mode) or stat.S_ISDIR(mode)), "ZIP 含链接/特殊文件")
                need(not info.flag_bits & 1, "ZIP 含加密成员")
                if info.is_dir():
                    continue
                need(info.file_size <= MAX_FILE, "ZIP 成员越界")
                rows[info.filename] = sha(package.read(info))
            return rows
    except (zipfile.BadZipFile, RuntimeError, OSError) as exc:
        if isinstance(exc, Error):
            raise
        raise Error(f"ZIP 无效：{exc}") from exc


def paired_installer_declaration(archive, current_sha, base_sha, installer_sha):
    """只解释 .48 原包的显式两版本声明；读回阶段不访问历史本地文件。"""
    declaration = archive.get("paired_installers48")
    need(archive.get("role") == "trial" and
         archive.get("repository_path") == "docs/downloads/HarborDock-preview48-47-trial-1.zip",
         "双安装器只接受 .48 精确 trial 发布路径")
    need(isinstance(declaration, dict) and set(declaration) == {"schema", "version", "members", "base_publication"} and
         declaration["schema"] == 1 and type(declaration["version"]) is int and declaration["version"] == 48,
         "双安装器声明仅接受 schema1/version48")
    members = declaration["members"]
    need(isinstance(members, list) and len(members) == 2, "必须显式声明恰好47/48两个安装器")
    for row, number in zip(members, (47, 48)):
        need(isinstance(row, dict) and set(row) == {"version", "member", "frozen_root", "artifact", "verified", "native_stage", "native"},
             "双安装器成员字段不完整或含额外字段")
        need(type(row["version"]) is int and row["version"] == number and
             row["member"] == f"{number}/harbor-update-installer.exe", "双安装器版本/member不符")
        root = absolute(row["frozen_root"], exists=False)
        for key, relative in (("artifact", "harbor-update-installer.exe"), ("verified", "verified.json"),
                              ("native_stage", "update46-native/receipt.json"),
                              ("native", "update46-native/update46-product-verified.json")):
            binding = row[key]
            need(isinstance(binding, dict) and set(binding) == {"path", "sha256", "bytes"} and
                 HEX256.fullmatch(str(binding["sha256"])) and type(binding["bytes"]) is int and binding["bytes"] > 0 and
                 absolute(binding["path"], exists=False) == root / relative,
                 "双安装器必须逐版pin冻结根/verified/原同批native及真实长度")
    need(members[1]["artifact"]["sha256"] == installer_sha and
         members[0]["artifact"]["sha256"] != installer_sha and current_sha != base_sha,
         "双安装器当前身份或前后版本唯一性不符")
    public = declaration["base_publication"]
    need(isinstance(public, dict) and set(public) == {"commit", "proof"} and
         HEX40.fullmatch(str(public["commit"])), "双安装器缺少精确前版公开证明")
    proof = public["proof"]
    need(isinstance(proof, dict) and set(proof) == {"path", "sha256", "bytes"} and
         HEX256.fullmatch(str(proof["sha256"])) and type(proof["bytes"]) is int and proof["bytes"] > 0,
         "前版proof必须显式pin真实哈希和长度")
    absolute(proof["path"], exists=False)
    return members


def check_paired_installers48(spec, archive, current, base, installer_sha):
    """将声明逐项绑定已审累计、冻结副本和原始native，不读取复用cache。"""
    need(spec["version"] == 48, "双安装器声明仅可用于 .48")
    members = paired_installer_declaration(archive, current["exe_sha256"], base["exe_sha256"], installer_sha)
    for row, product, verified_key in ((members[0], base, "base_verified"), (members[1], current, "verified")):
        root = Path(product["root"])
        need(absolute(row["frozen_root"]) == root and row["verified"] == spec[verified_key], "双安装器与spec冻结产品身份不符")
        pin(row["artifact"], root)
        pin(row["verified"], root)
        stage_path = pin(row["native_stage"], root)
        stage = product["stages"]["update46-native"]
        need(stage_path == Path(stage["path"]) and row["native_stage"]["sha256"] == stage["sha256"],
             "双安装器native阶段不是同一个已通过累计")
        native = load(pin(row["native"], root))
        digest = row["artifact"]["sha256"]
        need(native.get("kind") == "actual_cumulative_update46_product" and native.get("passed") is True and
             native.get("exe_sha256") == product["exe_sha256"] and native.get("installer_sha256") == digest and
             native.get("fixture_sha256", {}).get("harbor-update-installer.exe") == digest and
             absolute(native["side_by_side_installer"], exists=False) == root / "harbor-update-installer.exe",
             "双安装器原同批native detail绑定不符")
        processes = native.get("actual_processes", [])
        need(processes and native.get("direct_process_count") == len(processes) and
             all(p.get("natural_exit") is True and p.get("forced_cleanup") is False and p.get("exit_code") == 0 for p in processes),
             "双安装器原native未自然退出")
        launches = [p for p in processes if p.get("label") == "native"]
        need(len(launches) == 1 and launches[0].get("command") == [str(root / "HarborDock.exe"), "--updates-check"],
             "双安装器原native调用不属于冻结产品")
    public = archive["paired_installers48"]["base_publication"]
    proof = load(pin(public["proof"]))
    need(public["commit"] == spec["expected_head"] == proof.get("commit") and proof.get("version") == 47 and
         proof.get("kind") == "harbordock_fixed_publication45_48" and proof.get("repository") == REMOTE and
         proof.get("branch") == BRANCH and proof.get("product_sha256") == base["exe_sha256"] and
         proof.get("installer_sha256") == members[0]["artifact"]["sha256"] and proof.get("release_qualification") is False,
         "前版公开proof与47冻结安装器或48父提交不符")


def verify_zip(data, archive, source, current_sha, base_sha, installer_sha=None):
    rows = zip_inventory(data)
    role = archive["role"]
    need("paired_installers48" not in archive or role == "trial", "双安装器声明只能放trial archive row")
    if role == "source":
        with zipfile.ZipFile(io.BytesIO(data)) as package:
            need(not any(i.is_dir() for i in package.infolist()), "source ZIP 所有成员必须精确为冻结源码文件")
        prefix = archive["source_prefix"]
        need(prefix.endswith("/") and safe_path(prefix[:-1]), "源码前缀不符")
        need(rows == {prefix + n: h for n, h in source.items()}, "源码 ZIP 成员/字节不等于冻结 source")
    elif role == "trial":
        exes = {n: h for n, h in rows.items() if PurePosixPath(n).name.casefold() == "harbordock.exe"}
        need(len(exes) == 2 and current_sha != base_sha and
             sorted(exes.values()) == sorted([current_sha, base_sha]), "试用 ZIP 必须恰有两个唯一累计 EXE")
        installers = {n: h for n, h in rows.items() if PurePosixPath(n).name.casefold() == "harbor-update-installer.exe"}
        if "paired_installers48" in archive:
            members = paired_installer_declaration(archive, current_sha, base_sha, installer_sha)
            need(exes == {"47/HarborDock.exe": base_sha, "48/HarborDock.exe": current_sha}, "双安装器trial的47/48 EXE路径不符")
            need(installers == {r["member"]: r["artifact"]["sha256"] for r in members}, "双安装器trial成员/哈希不符")
            need({n for n in rows if PurePosixPath(n).suffix.casefold() == ".exe"} == set(exes) | set(installers),
                 "双安装器trial含额外EXE")
            with zipfile.ZipFile(io.BytesIO(data)) as package:
                for row in members:
                    need(package.getinfo(row["member"]).file_size == row["artifact"]["bytes"], "双安装器trial成员长度不符")
        elif installer_sha is not None:
            need(len(installers) == 1 and list(installers.values()) == [installer_sha], "试用 ZIP 安装器身份不符")
    else:
        need(role == "tools" and rows, "必须为非空 tools ZIP")
    return rows


def select_feature_paths(number, manifest, source_meta, rows):
    overlay = manifest.get("overlay")
    need(isinstance(overlay, list) and overlay, "manifest 缺少精确 overlay")
    unique_paths(r["path"] for r in overlay)
    changes = {r["path"]: r for r in source_meta["changes"]}
    unique_paths(r["path"] for r in source_meta["changes"])
    prefixes = PREFIXES[number]
    selected = set()
    for row in overlay:
        name = row["path"]
        if name in PRODUCT_ONLY or name in manifest.get("product_only_paths", []):
            continue
        need(rows.get(name) == row.get("after_sha256"), f"overlay 字节不符：{name}")
        need(name.startswith(prefixes) or number == 46 and name in EXTRA46 or
             number == 47 and name in EXTRA47 or number in (48, 49) and name in EXTRA48 or
             number == 50 and name in EXTRA50, f"该版 overlay 越界：{name}")
        if row.get("before_sha256") != row.get("after_sha256"):
            need(changes.get(name) == row, f"overlay 与 source.json changes 不符：{name}")
        selected.add(name)
    return sorted(selected)


def check_integration(binding, root, number, selected, source):
    if binding is None:
        need(number not in (45, 46), ".45/.46 必须显式绑定 product/integration.json 功能路径")
        return {}
    path = pin(binding, root)
    need(path == root / "integration.json", "integration 必须来自同一个完整 product")
    record = load(path)
    names = unique_paths(record.get("files", []))
    hashes = record.get("file_hashes", {})
    need(record.get("schema") == 1 and record.get("version") == f"0.6.0-preview.{number}" and
         record.get("outside_allowed") == [] and record.get("index_preserved") is True and
         set(names) == set(hashes) == set(selected), "integration 与精确功能发布集合不符")
    need(all(name not in PRODUCT_ONLY and hashes[name] == source.get(name) for name in names),
         "integration 的 source/current hashes 不符或含 product-only")
    if number in (45, 46):
        need(len(names) == {45: 20, 46: 32}[number], ".45/.46 实际集成功能路径数不符")
    return hashes


def check_standalone_rebuild(spec, member_bytes):
    """仅为 .47/.48 接受一个显式下载入口，逐字节绑定真实 tools ZIP 成员。"""
    downloads = [row for row in spec.get("release_files", [])
                 if safe_path(row["path"]).casefold().startswith("docs/downloads/") and
                 PurePosixPath(row["path"]).suffix.casefold() == ".py"]
    if "standalone_rebuild" not in spec:
        need(not downloads, "下载 Python 入口缺少显式 standalone_rebuild 声明")
        return None
    row = spec["standalone_rebuild"]
    need(isinstance(row, dict) and set(row) == {"origin", "repository_path", "sha256", "bytes"},
         "standalone_rebuild 必须精确声明 origin/repository_path/sha256/bytes")
    number = spec.get("version")
    need(type(number) is int and number in (47, 48, 49, 50), "standalone_rebuild 仅接受 .47/.48")
    name = safe_path(row["repository_path"])
    need(name == f"docs/downloads/rebuild_source{number}.py", "standalone_rebuild 版本或下载路径不符")
    need(type(row["bytes"]) is int and row["bytes"] >= 0, "standalone_rebuild 必须绑定真实长度")
    origin = pin({"path": row["origin"], "sha256": row["sha256"], "bytes": row["bytes"]})
    rebuild = spec["rebuild"]
    member = safe_path(rebuild["member"])
    need(member in ("rebuild_source.py", f"tools/preview{number}/rebuild_source.py") and
         sha(member_bytes) == rebuild["sha256"], "standalone_rebuild 的 tools ZIP member 绑定不符")
    need(len(member_bytes) == row["bytes"] and sha(member_bytes) == row["sha256"] and
         origin.read_bytes() == member_bytes, "standalone_rebuild 与真实 tools ZIP 成员完整字节/长度/哈希不同")
    expected = {"path": name, "origin": row["origin"], "sha256": row["sha256"], "bytes": row["bytes"]}
    need(downloads == [expected], "standalone_rebuild 必须作为唯一下载 Python 入口在 release_files 精确绑定")
    return {**row, "member": member, "full_bytes_equal": True}


def check_published_receipt(row, releases):
    """公开回执 pin 必须与唯一显式发布文件完全相同，不能由目标路径授权其他字节。"""
    need(isinstance(row, dict) and set(row) == {"path", "repository_path", "sha256", "bytes"},
         "published_receipts 必须精确声明 path/repository_path/sha256/bytes")
    path = pin(row)
    need(path.suffix == ".json" and type(row["bytes"]) is int and row["bytes"] >= 0,
         "published_receipts 必须为真实 JSON 回执并绑定长度")
    need(isinstance(load(path), dict), "published_receipts 必须绑定真实 JSON 对象")
    name = safe_path(row["repository_path"])
    matching = [r for r in releases if r["path"] == name]
    need(len(matching) == 1, "公开回执必须在 release_files 唯一路径发布：" + name)
    published = matching[0]
    source = pin({"path": published["origin"], "sha256": published["sha256"], "bytes": published.get("bytes")})
    need(path == source and row["sha256"] == published["sha256"] and row["bytes"] == published["bytes"],
         "公开回执与 release_files 源路径/字节/长度/哈希不符：" + name)
    return path


def check_spec(spec_path):
    spec_path = absolute(str(spec_path))
    s = load(spec_path)
    n = s.get("version")
    need(s.get("schema") == 1 and type(n) is int and n in VERSIONS, "只接受 schema1 和整数版本45..48")
    need(s.get("repository") == REMOTE and s.get("branch") == BRANCH and
         HEX40.fullmatch(str(s.get("expected_head", ""))), "仓库、分支或精确父提交不符")
    root, base = absolute(s["product_root"]), absolute(s["base_root"])
    need(root.name == {45: "product45-2", 46: "product46-8"}.get(n, root.name), ".45/.46 冻结 product 身份不符")
    need(disjoint(root, base), "累计与回退 product 根必须分离")
    manifest_path = pin(s["manifest"])
    manifest = load(manifest_path)
    current = check_product(root, s["verified"], s["source"], n, manifest)
    previous = check_product(base, s["base_verified"], s["base_source"], n - 1)
    need(manifest.get("version") == f"0.6.0-preview.{n}" and manifest.get("base_version") == f"0.6.0-preview.{n-1}",
         "manifest 累计/回退版本不符")
    for obj in (manifest, current["verified"], current["source_meta"]):
        need(obj.get("base_tree_sha256") == previous["tree"], "base 完整 source tree 绑定不符")
    need(manifest.get("base_files") == len(previous["inventory"]), "manifest base 文件数不符")
    need(current["verified"].get("base_version") == manifest["base_version"] and
         current["source_meta"].get("base_version") == manifest["base_version"], "累计 base 版本断裂")
    for obj in (current["verified"], current["source_meta"]):
        need(obj.get("manifest_sha256") == s["manifest"]["sha256"], "manifest SHA 不符")
    before, after = previous["inventory"], current["inventory"]
    changes = [{"path": p, "before_sha256": before.get(p), "after_sha256": after.get(p)}
               for p in sorted(before.keys() | after.keys()) if before.get(p) != after.get(p)]
    need(changes == current["source_meta"].get("changes"), "source.json changes 不等于实际累计差异")
    pending = current["verified"].get("pending_qualifications")
    need(isinstance(pending, list) and pending == manifest.get("pending_qualifications"), "pending 条件必须原样继承")
    need(all(item in pending for item in previous["verified"].get("pending_qualifications", [])), "回退版 pending 被消除")
    delivery_path = pin(s["delivery"])
    delivery = load(delivery_path)
    need(delivery.get("passed") is True and delivery.get("release_qualification") is False,
         "真实 delivery 尚未通过或资格被放宽")
    expected = {"product_sha256": current["exe_sha256"], "base_sha256": previous["exe_sha256"],
                "source_tree": current["tree"], "source_files": len(after),
                "verified_sha256": s["verified"]["sha256"], "pending_qualifications": pending,
                "jobs_empty": True}
    claims = s.get("delivery_claims", {})
    need(set(expected) <= set(claims) <= set(expected) | {"forced_cleanup", "natural_exit"},
         "delivery_claims 必须绑定产品/回退/冻结树/verified/pending/自然退出/Job")
    if "forced_cleanup" in claims:
        expected["forced_cleanup"] = False
    if "natural_exit" in claims:
        expected["natural_exit"] = True
    for key, value in expected.items():
        actual = pointer(delivery, claims[key])
        need(type(actual) is type(value) and actual == value, f"delivery 绑定不符：{key}")
    from evidence import check_delivery_sessions, check_archive_bindings
    session_audit = check_delivery_sessions(s, delivery)
    selected = select_feature_paths(n, manifest, current["source_meta"], after)
    support = s.get("support_source_paths", [])
    unique_paths(support)
    for name in support:
        need(name not in PRODUCT_ONLY and name.startswith(PREFIXES[n]) and name in after and name not in selected,
             f"支持源码超出同 prefix 或重复：{name}")
        selected.append(name)
    integration_hashes = check_integration(s.get("integration"), root, n,
                                         [p for p in selected if p not in support] if n in (49, 50) else selected, after)
    artifacts = s.get("artifacts", {})
    need(set(artifacts) == ({"exe", "installer"} if n >= 46 else {"exe"}), "显式产品 artifacts 不完整")
    need(pin(artifacts["exe"], root) == root / "HarborDock.exe" and
         artifacts["exe"]["sha256"] == current["exe_sha256"], "产品 EXE artifact 不符")
    installer, artifact_audit = None, None
    if n >= 46:
        need(pin(artifacts["installer"], root) == root / "harbor-update-installer.exe", "安装器必须在该 product 根")
        installer = artifacts["installer"]["sha256"]
        evidence_path = pin(s["artifact_evidence"])
        evidence = load(evidence_path)
        if evidence.get("kind") == "cumulative_target_artifact_links":
            from evidence import check_cumulative_artifacts
            artifact_audit = check_cumulative_artifacts(evidence, s, current, previous, installer)
            evidence = None
        if evidence is not None:
            check_pointer_artifacts(evidence, s, current, base, root, n, installer, artifacts)
    archives = s.get("archives")
    need(isinstance(archives, list) and len(archives) == 3 and
         {a.get("role") for a in archives} == {"trial", "source", "tools"}, "必须精确提供三种 archive")
    zip_rows = {}
    for a in archives:
        path = pin(a)
        safe_path(a["repository_path"])
        need(a["repository_path"].startswith("docs/downloads/") and a["repository_path"].endswith(".zip"), "ZIP 发布路径越界")
        if "paired_installers48" in a:
            check_paired_installers48(s, a, current, previous, installer)
        zip_rows[a["role"]] = verify_zip(path.read_bytes(), a, after, current["exe_sha256"], previous["exe_sha256"], installer)
    check_archive_bindings(s, delivery, zip_rows)
    rebuild = s["rebuild"]
    member = safe_path(rebuild["member"])
    need(PurePosixPath(member).name == "rebuild_source.py" and zip_rows["tools"].get(member) == rebuild["sha256"],
         "tools ZIP 重建入口不存在或哈希不符")
    need(rebuild["args"] in (["{source_zip}", "{output}", "--source-only"], ["{source_zip}", "{output}"]) and
         type(rebuild.get("timeout_seconds")) is int and 0 < rebuild["timeout_seconds"] <= 1800,
         "要求可复现的 source-only 位置参数和原总时限")
    safe_path(rebuild["source_subdir"])
    tools_archive = next(a for a in archives if a["role"] == "tools")
    with zipfile.ZipFile(tools_archive["path"]) as package:
        standalone = check_standalone_rebuild(s, package.read(member))
    payloads = {p: {"path": p, "origin": str(root / "source" / p), "sha256": after[p],
                    "bytes": (root / "source" / p).stat().st_size, "kind": "feature"} for p in sorted(selected)}
    releases = s.get("release_files")
    need(isinstance(releases, list) and releases, "release_files 必须显式填写")
    unique_paths(r["path"] for r in releases)
    published_pins = {}
    unique_paths(row["repository_path"] for row in s.get("published_receipts", []))
    for row in s.get("published_receipts", []):
        check_published_receipt(row, releases)
        published_pins[row["repository_path"]] = row
    required_pins = [s[k] for k in ("manifest", "verified", "source", "base_verified", "base_source", "delivery")]
    if s.get("integration"):
        required_pins.append(s["integration"])
    if n >= 46:
        required_pins.append(s["artifact_evidence"])
    if s.get("archive_adaptation"):
        required_pins.append(s["archive_adaptation"])
    if n in (49, 50):
        need("support_integration" in s,"该版缺支持集成pin")
        required_pins.append(s["support_integration"])
    extras = s.get("extra_input_tools", [])
    unique_paths(r["path"] for r in extras)
    extra_by_name = {}
    for row in extras:
        name = safe_path(row["path"])
        need(name.startswith("tools/") and name not in PRODUCT_ONLY, "额外输入工具必须为精确 tools 路径")
        pin({**row, "path": row["origin"]})
        extra_by_name[name] = row
    for row in required_pins:
        need(any(p["path"] == row["path"] and p["sha256"] == row["sha256"] for p in published_pins.values()),
             "必需冻结回执必须在 published_receipts/release_files 发布")
    for row in releases:
        name = safe_path(row["path"])
        need(name not in PRODUCT_ONLY and name not in ("README.md", ".gitattributes"),
             f"release_files 碰撞或 product-only 越界：{name}")
        path = pin({**row, "path": row["origin"]})
        need(type(row.get("bytes")) is int, "release_files 必须绑定长度")
        if name in payloads:
            need(row["sha256"] == after[name] and row["bytes"] == payloads[name]["bytes"], "显式功能源与冻结 source 不符")
            payloads[name]["origin"] = str(path)
            continue
        need(name == f"docs/preview-{n}.md" or name.startswith(f"tools/preview{n}/") or
             name.startswith("tools/publication45-48/") or name in published_pins or name in extra_by_name or
             standalone is not None and name == standalone["repository_path"] or
             name in {a["repository_path"] for a in archives}, f"release_files 超出本版发布载体：{name}")
        if name in extra_by_name:
            need(row == extra_by_name[name], "额外输入工具未匹配显式批准的逐文件绑定")
        payloads[name] = {**row, "origin": str(path), "kind": "release"}
    need(set(extra_by_name) <= set(payloads), "额外精确工具缺少 release_files")
    # tools ZIP 内每个 carrier 成员也必须按精确字节发布，避免只更新 ZIP 遗漏对应源码/文档。
    for name, digest in zip_rows["tools"].items():
        if name == member == "rebuild_source.py":
            continue  # ZIP 根的已实例化 source-only helper 由 rebuild.sha256 绑定，不覆盖仓库根。
        need(payloads.get(name, {}).get("sha256") == digest, "tools ZIP carrier 成员未在 release_files 精确绑定：" + name)
    readme = pin(s["readme_block"])
    text = readme.read_text("utf8")
    need(text.startswith("<!-- cumulative-release -->") and text.rstrip().endswith("<!-- /cumulative-release -->") and
         f"0.6.0-preview.{n}" in text, "README 显式累计块缺少本版标记/版本")
    for a in archives:
        row = payloads.get(a["repository_path"], {})
        need(row.get("sha256") == a["sha256"] and row.get("origin") == str(Path(a["path"]).resolve()), "archive 不在显式发布列表")
    for name, p in published_pins.items():
        row = payloads.get(name, {})
        need(row.get("origin") == str(Path(p["path"]).resolve()) and row.get("sha256") == p["sha256"] and
             row.get("bytes") == p["bytes"], "公开回执不在发布列表")
    unique_paths(payloads)
    need(s.get("release_qualification") is False, "spec 必须保留 release_qualification=false")
    return {"spec": s, "spec_sha256": file_sha(spec_path), "version": n, "product": current, "base": previous,
            "payloads": payloads, "archives": archives, "zip_inventories": zip_rows,
            "integration_hashes": integration_hashes, "delivery_sessions": session_audit,
            "artifact_copy_binding": artifact_audit,
            "standalone_rebuild": standalone,
            "installer_sha256": installer, "pending_qualifications": pending,
            "pending_conditions": delivery.get("pending_conditions", []),
            "functional_parity_remaining": delivery.get("functional_parity_remaining", []), "release_qualification": False}


def check_pointer_artifacts(evidence, s, current, base, root, n, installer, artifacts):
        target = absolute(evidence.get("target_root"))
        need(disjoint(target, root / "source") and disjoint(target, base / "source"), "target 必须外置")
        need(evidence.get("schema") == 1 and evidence.get("kind") == "same_target_product_artifacts" and
             evidence.get("passed") is True and evidence.get("version") == n and
             evidence.get("manifest_sha256") == s["manifest"]["sha256"] and
             evidence.get("source_tree") == current["tree"] and
             evidence.get("verified_sha256") == s["verified"]["sha256"] and
             evidence.get("exe_sha256") == current["exe_sha256"] and
             evidence.get("installer_sha256") == installer, "same-target artifact 证据不符")
        for role in ("exe", "installer"):
            target_file = pin(evidence["target_artifacts"][role], target)
            need(file_sha(target_file) == artifacts[role]["sha256"], "same-target 输出字节不符")
        need(set(evidence.get("receipts", {})) == {"build", "native"}, "缺少 same-target build/native 原始回执")
        for role, row in evidence["receipts"].items():
            rp = pin(row)
            record = load(rp)
            need(record.get("passed") is True and record.get("tested_tree") == current["tree"] and
                 record.get("manifest_sha256") == s["manifest"]["sha256"], "artifact 原始输入不符")
            clean_execution(record.get("execution"))
            need(str(target).casefold() == str(pointer(record, row["target_pointer"])).casefold(), "artifact target 断裂")
            for key in ("exe_sha256", "installer_sha256"):
                need(pointer(record, row[key + "_pointer"]) == evidence[key], "artifact 回执未绑定实际 EXE/安装器")
            for leaf, digest in record.get("logs", {}).items():
                safe_path(leaf)
                pin({"path": str(rp.parent / leaf), "sha256": digest})


def paired_installer_declaration49(archive, current_sha, base_sha, installer_sha):
    """只解释 .48 原包的显式两版本声明；读回阶段不访问历史本地文件。"""
    declaration = archive.get("paired_installers49")
    need(archive.get("role") == "trial" and
         archive.get("repository_path") == "docs/downloads/HarborDock-preview49-48-trial-1.zip",
         "双安装器只接受 .48 精确 trial 发布路径")
    need(isinstance(declaration, dict) and set(declaration) == {"schema", "version", "members", "base_publication"} and
         declaration["schema"] == 1 and type(declaration["version"]) is int and declaration["version"] == 49,
         "双安装器声明仅接受 schema1/version48")
    members = declaration["members"]
    need(isinstance(members, list) and len(members) == 2, "必须显式声明恰好47/48两个安装器")
    for row, number in zip(members, (48, 49)):
        need(isinstance(row, dict) and set(row) == {"version", "member", "frozen_root", "artifact", "verified", "native_stage", "native"},
             "双安装器成员字段不完整或含额外字段")
        need(type(row["version"]) is int and row["version"] == number and
             row["member"] == f"{number}/harbor-update-installer.exe", "双安装器版本/member不符")
        root = absolute(row["frozen_root"], exists=False)
        for key, relative in (("artifact", "harbor-update-installer.exe"), ("verified", "verified.json"),
                              ("native_stage", "update46-native/receipt.json"),
                              ("native", "update46-native/update46-product-verified.json")):
            binding = row[key]
            need(isinstance(binding, dict) and set(binding) == {"path", "sha256", "bytes"} and
                 HEX256.fullmatch(str(binding["sha256"])) and type(binding["bytes"]) is int and binding["bytes"] > 0 and
                 absolute(binding["path"], exists=False) == root / relative,
                 "双安装器必须逐版pin冻结根/verified/原同批native及真实长度")
    need(members[1]["artifact"]["sha256"] == installer_sha and
         current_sha != base_sha,
         "双安装器当前身份或前后版本唯一性不符")
    public = declaration["base_publication"]
    need(isinstance(public, dict) and set(public) == {"commit", "proof"} and
         HEX40.fullmatch(str(public["commit"])), "双安装器缺少精确前版公开证明")
    proof = public["proof"]
    need(isinstance(proof, dict) and set(proof) == {"path", "sha256", "bytes"} and
         HEX256.fullmatch(str(proof["sha256"])) and type(proof["bytes"]) is int and proof["bytes"] > 0,
         "前版proof必须显式pin真实哈希和长度")
    absolute(proof["path"], exists=False)
    return members

def check_paired_installers49(spec, archive, current, base, installer_sha):
    """将声明逐项绑定已审累计、冻结副本和原始native，不读取复用cache。"""
    need(spec["version"] == 49, "双安装器声明仅可用于 .48")
    members = paired_installer_declaration49(archive, current["exe_sha256"], base["exe_sha256"], installer_sha)
    for row, product, verified_key in ((members[0], base, "base_verified"), (members[1], current, "verified")):
        root = Path(product["root"])
        need(absolute(row["frozen_root"]) == root and row["verified"] == spec[verified_key], "双安装器与spec冻结产品身份不符")
        pin(row["artifact"], root)
        pin(row["verified"], root)
        stage_path = pin(row["native_stage"], root)
        stage = product["stages"]["update46-native"]
        need(stage_path == Path(stage["path"]) and row["native_stage"]["sha256"] == stage["sha256"],
             "双安装器native阶段不是同一个已通过累计")
        native = load(pin(row["native"], root))
        digest = row["artifact"]["sha256"]
        need(native.get("kind") == "actual_cumulative_update46_product" and native.get("passed") is True and
             native.get("exe_sha256") == product["exe_sha256"] and native.get("installer_sha256") == digest and
             native.get("fixture_sha256", {}).get("harbor-update-installer.exe") == digest and
             absolute(native["side_by_side_installer"], exists=False) == root / "harbor-update-installer.exe",
             "双安装器原同批native detail绑定不符")
        processes = native.get("actual_processes", [])
        need(processes and native.get("direct_process_count") == len(processes) and
             all(p.get("natural_exit") is True and p.get("forced_cleanup") is False and p.get("exit_code") == 0 for p in processes),
             "双安装器原native未自然退出")
        launches = [p for p in processes if p.get("label") == "native"]
        need(len(launches) == 1 and launches[0].get("command") == [str(root / "HarborDock.exe"), "--updates-check"],
             "双安装器原native调用不属于冻结产品")
    public = archive["paired_installers49"]["base_publication"]
    proof = load(pin(public["proof"]))
    need(public["commit"] == spec["expected_head"] == proof.get("commit") and proof.get("version") == 48 and
         proof.get("kind") == "harbordock_fixed_publication45_48" and proof.get("repository") == REMOTE and
         proof.get("branch") == BRANCH and proof.get("product_sha256") == base["exe_sha256"] and
         proof.get("installer_sha256") == members[0]["artifact"]["sha256"] and proof.get("release_qualification") is False,
         "前版公开proof与47冻结安装器或48父提交不符")

# 此文件由prepare_c7.py追加到新C7的contracts.py；旧C6不改。
NATIVE49_NAMES = {"desktop-icons-manager.exe", "desktop49-taskbar.exe"}
PAYLOAD49_PREFIX = "crates/taskbar34-live/payload/2026.1/"


def auxiliary49_declaration(archive, source):
    declaration = archive.get("auxiliary49")
    need(archive.get("role") == "trial" and archive.get("repository_path") ==
         "docs/downloads/HarborDock-preview49-48-trial-1.zip", "49辅助资产只接受精确trial路径")
    need(isinstance(declaration, dict) and set(declaration) ==
         {"schema", "version", "members", "native_stage", "native", "source", "verified"} and
         declaration["schema"] == 1 and type(declaration["version"]) is int and declaration["version"] == 49,
         "49辅助资产声明不完整")
    members = declaration["members"]
    need(isinstance(members, list) and members, "缺少49辅助资产")
    unique_paths(row["member"] for row in members)
    expected = {"49/" + n for n in NATIVE49_NAMES} | {
        "49/taskbar-core/2026.1/" + n[len(PAYLOAD49_PREFIX):] for n in source if n.startswith(PAYLOAD49_PREFIX)}
    need({r["member"] for r in members} == expected, "49辅助资产必须精确等于两个原生助手和冻结payload全集")
    for row in members:
        kind = row.get("kind")
        required = {"kind", "member", "artifact", "native_binary_sha256"} if kind == "native-helper" else {
            "kind", "member", "artifact", "source_relative"}
        need(set(row) == required and kind in ("native-helper", "taskbar-payload"), "49辅助资产成员字段错误")
        artifact = row["artifact"]
        need(isinstance(artifact,dict) and set(artifact) == {"path","sha256","bytes"} and
             HEX256.fullmatch(str(artifact["sha256"])) and type(artifact["bytes"]) is int and artifact["bytes"] > 0,
             "49辅助资产必须绑定真实哈希/长度")
        safe_path(row["member"]); absolute(artifact["path"],exists=False)
        if kind == "native-helper":
            need(row["member"] in {"49/"+n for n in NATIVE49_NAMES} and
                 row["native_binary_sha256"] == artifact["sha256"], "49原生助手与当前编译字节不符")
        else:
            name = row["source_relative"]
            need(name.startswith(PAYLOAD49_PREFIX) and source.get(name) == artifact["sha256"] and
                 row["member"] == "49/taskbar-core/2026.1/" + name[len(PAYLOAD49_PREFIX):],
                 "49payload不是声明的冻结source字节")
    return members


_verify_zip45_48 = verify_zip


def verify_zip(data, archive, source, current_sha, base_sha, installer_sha=None):
    need("paired_installers49" not in archive and "auxiliary49" not in archive or archive["role"] == "trial",
         "49双安装器/辅助资产只能放trial")
    if "paired_installers49" not in archive and "auxiliary49" not in archive:
        return _verify_zip45_48(data,archive,source,current_sha,base_sha,installer_sha)
    installers = paired_installer_declaration49(archive,current_sha,base_sha,installer_sha)
    auxiliary = auxiliary49_declaration(archive,source)
    rows = zip_inventory(data)
    exes = {n:h for n,h in rows.items() if PurePosixPath(n).name.casefold() == "harbordock.exe"}
    need(exes == {"48/HarborDock.exe":base_sha,"49/HarborDock.exe":current_sha}, "49/48主EXE路径或字节错误")
    expected = {r["member"]:r["artifact"]["sha256"] for r in installers+auxiliary}
    need(all(rows.get(n) == h for n,h in expected.items()), "49辅助资产/双安装器成员或字节错误")
    binary_members = {n for n in rows if PurePosixPath(n).suffix.casefold() in (".exe",".dll",".appx")}
    need(binary_members == {n for n in set(exes)|set(expected) if PurePosixPath(n).suffix.casefold() in (".exe",".dll",".appx")},
         "49trial含未声明可执行资产")
    with zipfile.ZipFile(io.BytesIO(data)) as package:
        for row in installers+auxiliary:
            need(package.getinfo(row["member"]).file_size == row["artifact"]["bytes"], "49trial资产长度错误")
    return rows


_check_spec45_48 = check_spec


def check_spec(path):
    full = _check_spec45_48(path)
    if full["version"] != 49:
        return full
    spec,current,base = full["spec"],full["product"],full["base"]
    trial = next(a for a in spec["archives"] if a["role"] == "trial")
    check_paired_installers49(spec,trial,current,base,spec["artifacts"]["installer"]["sha256"])
    auxiliary = auxiliary49_declaration(trial,current["inventory"])
    declaration = trial["auxiliary49"]
    root=Path(current["root"])
    need(declaration["source"] == spec["source"] and declaration["verified"] == spec["verified"],
         "49资产不属于当前冻结产品")
    native_path=pin(declaration["native"],root)
    stage_path=pin(declaration["native_stage"],root)
    need(native_path == root/"desktop49-native/desktop49-current-verified.json" and
         stage_path == Path(current["stages"]["desktop49-native"]["path"]), "49资产未绑定当前原生阶段")
    native=load(native_path)
    need(native.get("passed") is True and native.get("product_sha256") == current["exe_sha256"] and
         native.get("source") == str(root/"source"), "49当前原生证据身份错误")
    native_hashes={r["name"]:r["sha256"] for r in native["binaries"]}
    need(set(native_hashes) == NATIVE49_NAMES and sorted(r["assertions"] for r in native["binaries"]) == [5,11],
         "49原生断言不完整")
    for row in auxiliary:
        need(pin(row["artifact"],root) == root/row["member"].removeprefix("49/"), "49资产不在当前产品部署位置")
        if row["kind"] == "native-helper":
            need(native_hashes[PurePosixPath(row["member"]).name] == row["artifact"]["sha256"], "49助手不是当前原生验证字节")
    required={"desktop49-module","desktop49-tools","desktop49-native","desktop49-native-contracts"} | {
        "policy49-"+str(i) for i in range(1,7)}
    need(required <= set(current["stages"]), "49完整累计缺原问题/模块/工具/原生阶段")
    for i in range(1,7):
        row=current["verified"]["stages"]["policy49-"+str(i)]
        need(row["counts"]["passed"] == 1 and row["counts"]["failed"] == 0 and row["targets"] == 1,
             "49原问题未逐名实际执行")
    need(spec.get("integration") is not None, "49必须显式绑定精确集成")
    full["auxiliary49"]={"members":len(auxiliary),"native_sha256":file_sha(native_path)}
    return full


SUPPORT49 = frozenset(('crates/desktop-icon-visibility/src/fixture.rs', 'crates/desktop-icon-visibility/tests/transactions.rs', 'crates/taskbar-preview/Cargo.toml', 'crates/taskbar-preview/src/core.rs', 'crates/taskbar-preview/src/isolated.rs', 'crates/taskbar-preview/src/journal.rs', 'crates/taskbar-preview/src/lib.rs', 'crates/taskbar-preview/src/native.rs', 'crates/taskbar-preview/src/system_read.rs', 'crates/taskbar-preview/tests/transactions.rs', 'crates/taskbar34-live/src/context.rs', 'crates/taskbar34-live/src/core.rs', 'crates/taskbar34-live/src/guarded.rs', 'crates/taskbar34-live/src/journal.rs', 'crates/taskbar34-live/src/native.rs', 'crates/taskbar34-live/src/paths.rs', 'crates/taskbar34-live/tests/transactions.rs'))


def check_support49(spec,current):
    names=spec.get("support_source_paths",[])
    need(names==sorted(SUPPORT49),"49必须显式包含17个原同字节模块支持文件")
    declaration=spec.get("support_integration")
    need(isinstance(declaration,dict),"49支持文件必须有独立原始集成回执")
    record=load(pin(declaration))
    need(record.get("schema")==1 and record.get("version")==49 and record.get("passed") is True
         and record.get("files")==names and record.get("file_hashes")=={n:current["inventory"][n] for n in names},
         "49支持集成文件/字节不符")
    need(record.get("source")==spec["source"] and record.get("verified")==spec["verified"]
         and record.get("original_integration")==spec["integration"]
         and record.get("manifest_sha256")==spec["manifest"]["sha256"]
         and record.get("parent_commit")==spec["expected_head"],"49支持集成不是当前同输入及公开父提交")
    need(record.get("root_changes")==0 and record.get("index_empty") is True and record.get("outside_allowed")==[]
         and record.get("protected_preserved") is True and record.get("source_preserved") is True
         and record.get("parent_preserved") is True,"49支持集成保护条件不符")
    before,after=(load(pin(record[key])) for key in ("before","after"))
    need(set(before)==set(after) and set(names)<=set(before),"49支持集成快照不完整")
    protected=set(before)-set(names)
    need(record["protected_paths"]==len(protected) and all(before[n]==after[n] for n in protected),
         "49支持集成改动了无关路径")
    for n in names:
        need(before[n].get("kind") in ("missing","file") and before[n].get("sha256") in (None,current["inventory"][n])
             and after[n].get("kind")=="file" and after[n].get("sha256")==current["inventory"][n],
             "49支持集成原字节/实际读回不符："+n)
    return {"files":len(names),"receipt_sha256":declaration["sha256"],"protected_paths":len(protected),
            "separate_from_original71_integration":True}


_check_spec49_before_support=check_spec


def check_spec(path):
    full=_check_spec49_before_support(path)
    if full["version"]==49:
        need(all(full["product"]["inventory"][n]==full["base"]["inventory"][n] for n in SUPPORT49),
             "49支持文件必须保持公开父输入字节")
        full["support49"]=check_support49(full["spec"],full["product"])
    return full


SUPPORT50 = frozenset(('crates/music-library/Cargo.toml', 'crates/music-library/README.md', 'crates/music-library/schema/music-queue-v1.schema.json', 'crates/music-library/tests/process_races.rs', 'crates/music-library/tools/test-isolated.ps1', 'crates/music-lyrics-window/Cargo.toml', 'crates/music-lyrics-window/README.md', 'crates/music-lyrics-window/src/lib.rs', 'crates/music-lyrics-window/src/test_thread.rs', 'crates/music-lyrics-window/src/win32.rs', 'crates/music-lyrics/Cargo.toml', 'crates/music-lyrics/README.md', 'crates/music-lyrics/schema/timed-v1.schema.json', 'crates/music-lyrics/src/lib.rs', 'crates/music-lyrics/src/parse.rs', 'crates/music-lyrics/src/qrc.rs', 'crates/music-lyrics/src/tests.rs', 'crates/music-lyrics/src/timed.rs', 'crates/music-lyrics/tests/fixtures/owned.krc', 'crates/music-lyrics/tests/fixtures/owned.qrc.enc', 'crates/music-panel/src/bin/harbor-media47.rs', 'crates/music-panel/src/lyrics.rs', 'crates/music-panel/src/smtc.rs', 'crates/music-panel/src/test_thread.rs', 'crates/music-playback/README.md', 'crates/music-playback/src/tests.rs', 'crates/music-playback/tests/windows_self_check.rs', 'crates/music-playback/tools/test-isolated.ps1', 'crates/music-transport/Cargo.toml', 'crates/music-transport/README.md', 'crates/music-transport/examples/smtc_probe.rs', 'crates/music-transport/src/lib.rs', 'crates/music-transport/src/wake.rs', 'crates/music-transport/src/windows_backend.rs', 'crates/music-transport/tools/test-isolated.ps1', 'crates/online-music/src/bin/media47-probe.rs'))

def paired_installer_declaration50(archive, current_sha, base_sha, installer_sha):
    """只解释 .48 原包的显式两版本声明；读回阶段不访问历史本地文件。"""
    declaration = archive.get("paired_installers50")
    need(archive.get("role") == "trial" and
         revision50_trial_path(archive),
         "双安装器只接受 .48 精确 trial 发布路径")
    need(isinstance(declaration, dict) and set(declaration) == {"schema", "version", "members", "base_publication"} and
         declaration["schema"] == 1 and type(declaration["version"]) is int and declaration["version"] == 50,
         "双安装器声明仅接受 schema1/version48")
    members = declaration["members"]
    need(isinstance(members, list) and len(members) == 2, "必须显式声明恰好47/48两个安装器")
    for row, number in zip(members, (49, 50)):
        need(isinstance(row, dict) and set(row) == {"version", "member", "frozen_root", "artifact", "verified", "native_stage", "native"},
             "双安装器成员字段不完整或含额外字段")
        need(type(row["version"]) is int and row["version"] == number and
             row["member"] == f"{number}/harbor-update-installer.exe", "双安装器版本/member不符")
        root = absolute(row["frozen_root"], exists=False)
        for key, relative in (("artifact", "harbor-update-installer.exe"), ("verified", "verified.json"),
                              ("native_stage", "update46-native/receipt.json"),
                              ("native", "update46-native/update46-product-verified.json")):
            binding = row[key]
            need(isinstance(binding, dict) and set(binding) == {"path", "sha256", "bytes"} and
                 HEX256.fullmatch(str(binding["sha256"])) and type(binding["bytes"]) is int and binding["bytes"] > 0 and
                 absolute(binding["path"], exists=False) == root / relative,
                 "双安装器必须逐版pin冻结根/verified/原同批native及真实长度")
    need(members[1]["artifact"]["sha256"] == installer_sha and
         current_sha != base_sha,
         "双安装器当前身份或前后版本唯一性不符")
    public = declaration["base_publication"]
    need(isinstance(public, dict) and set(public) == {"commit", "proof"} and
         HEX40.fullmatch(str(public["commit"])), "双安装器缺少精确前版公开证明")
    proof = public["proof"]
    need(isinstance(proof, dict) and set(proof) == {"path", "sha256", "bytes"} and
         HEX256.fullmatch(str(proof["sha256"])) and type(proof["bytes"]) is int and proof["bytes"] > 0,
         "前版proof必须显式pin真实哈希和长度")
    absolute(proof["path"], exists=False)
    return members

def check_paired_installers50(spec, archive, current, base, installer_sha):
    """将声明逐项绑定已审累计、冻结副本和原始native，不读取复用cache。"""
    need(spec["version"] == 50, "双安装器声明仅可用于 .48")
    members = paired_installer_declaration50(archive, current["exe_sha256"], base["exe_sha256"], installer_sha)
    for row, product, verified_key in ((members[0], base, "base_verified"), (members[1], current, "verified")):
        root = Path(product["root"])
        need(absolute(row["frozen_root"]) == root and row["verified"] == spec[verified_key], "双安装器与spec冻结产品身份不符")
        pin(row["artifact"], root)
        pin(row["verified"], root)
        stage_path = pin(row["native_stage"], root)
        stage = product["stages"]["update46-native"]
        need(stage_path == Path(stage["path"]) and row["native_stage"]["sha256"] == stage["sha256"],
             "双安装器native阶段不是同一个已通过累计")
        native = load(pin(row["native"], root))
        digest = row["artifact"]["sha256"]
        need(native.get("kind") == "actual_cumulative_update46_product" and native.get("passed") is True and
             native.get("exe_sha256") == product["exe_sha256"] and native.get("installer_sha256") == digest and
             native.get("fixture_sha256", {}).get("harbor-update-installer.exe") == digest and
             absolute(native["side_by_side_installer"], exists=False) == root / "harbor-update-installer.exe",
             "双安装器原同批native detail绑定不符")
        processes = native.get("actual_processes", [])
        need(processes and native.get("direct_process_count") == len(processes) and
             all(p.get("natural_exit") is True and p.get("forced_cleanup") is False and p.get("exit_code") == 0 for p in processes),
             "双安装器原native未自然退出")
        launches = [p for p in processes if p.get("label") == "native"]
        need(len(launches) == 1 and launches[0].get("command") == [str(root / "HarborDock.exe"), "--updates-check"],
             "双安装器原native调用不属于冻结产品")
    public = archive["paired_installers50"]["base_publication"]
    proof = load(pin(public["proof"]))
    revision50_parent(spec, base, members, public, proof)

# Appended only to the new C11 carrier. All45–49 gates remain unchanged.
NATIVE50_NAMES = {"desktop-icons-manager.exe", "desktop49-taskbar.exe"}
PAYLOAD50_PREFIX = "crates/taskbar34-live/payload/2026.1/"


def auxiliary50_declaration(archive, source):
    need(archive.get("role") == "trial" and revision50_trial_path(archive), "50辅助资产只接受精确修订/档名")
    declaration = archive.get("auxiliary50")
    need(isinstance(declaration, dict) and set(declaration) == {"schema", "version", "members", "products"}
         and declaration["schema"] == 1 and type(declaration["version"]) is int and declaration["version"] == 50,
         "50辅助资产声明不完整")
    products = declaration["products"]
    need(isinstance(products,list) and len(products) == 2, "必须绑定两个冻结桌面部署")
    for row, number in zip(products, (49,50)):
        need(set(row) == {"version","frozen_root","source","verified","native_stage","native"}
             and type(row["version"]) is int and row["version"] == number, "50辅助资产两版声明顺序/字段错误")
        root = absolute(row["frozen_root"],exists=False)
        for key, relative in (("source","source.json"),("verified","verified.json"),
                              ("native_stage","desktop49-native/receipt.json"),
                              ("native","desktop49-native/desktop49-current-verified.json")):
            binding = row[key]
            need(isinstance(binding,dict) and set(binding) == {"path","sha256","bytes"}
                 and HEX256.fullmatch(str(binding["sha256"])) and type(binding["bytes"]) is int and binding["bytes"] > 0
                 and absolute(binding["path"],exists=False) == root/relative, "50辅助资产必须逐版绑定原累计/native身份")
    members = declaration["members"]
    need(isinstance(members,list) and members,"缺少50/49辅助资产")
    unique_paths(row["member"] for row in members)
    expected = {f"{number}/"+name for number in (49,50) for name in NATIVE50_NAMES}
    expected |= {f"{number}/taskbar-core/2026.1/"+name[len(PAYLOAD50_PREFIX):]
                 for number in (49,50) for name in source if name.startswith(PAYLOAD50_PREFIX)}
    need({r["member"] for r in members} == expected,"50/49辅助资产必须覆盖两助手及两份完整冻结payload")
    for row in members:
        kind = row.get("kind")
        required = {"kind","member","artifact","native_binary_sha256"} if kind == "native-helper" else {
            "kind","member","artifact","source_relative"}
        need(kind in ("native-helper","taskbar-payload") and set(row) == required,"50辅助资产成员字段不符")
        name = safe_path(row["member"])
        number, relative = name.split("/",1)
        need(number in ("49","50"),"辅助资产版本错误")
        artifact = row["artifact"]
        need(isinstance(artifact,dict) and set(artifact) == {"path","sha256","bytes"}
             and HEX256.fullmatch(str(artifact["sha256"])) and type(artifact["bytes"]) is int and artifact["bytes"] > 0,
             "50资产缺完整哈希/长度pin")
        root = absolute(products[0 if number == "49" else 1]["frozen_root"],exists=False)
        need(absolute(artifact["path"],exists=False) == revision50_auxiliary_path(archive,row,root,relative),
             "辅助资产必须来自声明冻结产品的精确部署/原生副本/源码载荷位置")
        if kind == "native-helper":
            need(relative in NATIVE50_NAMES and row["native_binary_sha256"] == artifact["sha256"],"助手不是同批原生字节")
        else:
            source_name = row["source_relative"]
            need(source_name.startswith(PAYLOAD50_PREFIX) and source.get(source_name) == artifact["sha256"]
                 and relative == "taskbar-core/2026.1/"+source_name[len(PAYLOAD50_PREFIX):],"50/49payload冻结字节不符")
    return members


_verify_zip45_49 = verify_zip


def verify_zip(data, archive, source, current_sha, base_sha, installer_sha=None):
    keys = {"paired_installers50","auxiliary50"} & set(archive)
    if not keys:
        return _verify_zip45_49(data,archive,source,current_sha,base_sha,installer_sha)
    need(keys == {"paired_installers50","auxiliary50"} and archive["role"] == "trial",
         "50trial必须同时声明两版安装器及辅助资产")
    need(not {"paired_installers48","paired_installers49","auxiliary49"} & set(archive),"不同版本资产声明不可混用")
    installers = paired_installer_declaration50(archive,current_sha,base_sha,installer_sha)
    auxiliary = auxiliary50_declaration(archive,source)
    rows = zip_inventory(data)
    exes = {name:h for name,h in rows.items() if PurePosixPath(name).name.casefold() == "harbordock.exe"}
    need(exes == {"49/HarborDock.exe":base_sha,"50/HarborDock.exe":current_sha},"50/49主EXE路径/字节错误")
    expected = {r["member"]:r["artifact"]["sha256"] for r in installers+auxiliary}
    need(all(rows.get(name) == h for name,h in expected.items()),"50/49安装器/辅助资产成员缺失或字节错误")
    binaries = {name for name in rows if PurePosixPath(name).suffix.casefold() in (".exe",".dll",".appx")}
    need(binaries == {name for name in set(exes)|set(expected) if PurePosixPath(name).suffix.casefold() in (".exe",".dll",".appx")},
         "50trial含未声明可执行资产")
    with zipfile.ZipFile(io.BytesIO(data)) as package:
        for row in installers+auxiliary:
            need(package.getinfo(row["member"]).file_size == row["artifact"]["bytes"],"50trial资产长度错误")
    return rows


def check_auxiliary50(spec, trial, current, base):
    members = auxiliary50_declaration(trial,current["inventory"])
    need(len(members) == 80,"当前真实部署必须精确80项")
    for declaration, product, source_key, verified_key in zip(trial["auxiliary50"]["products"],(base,current),
                                                             ("base_source","source"),("base_verified","verified")):
        root = Path(product["root"])
        need(absolute(declaration["frozen_root"]) == root and declaration["source"] == spec[source_key]
             and declaration["verified"] == spec[verified_key],"50辅助资产两版冻结源/verified不符")
        stage = product["stages"]["desktop49-native"]
        need(pin(declaration["native_stage"],root) == Path(stage["path"])
             and declaration["native_stage"]["sha256"] == stage["sha256"],"50辅助资产不是同一原生累计阶段")
        native_path = pin(declaration["native"],root)
        need(native_path == root/"desktop49-native/desktop49-current-verified.json","50辅助原生详情路径错误")
        native = load(native_path)
        need(native.get("passed") is True and native.get("product_sha256") == product["exe_sha256"]
             and native.get("source") == str(root/"source") and sorted(r["assertions"] for r in native["binaries"]) == [5,11],
             "50辅助原生两助手/16断言不完整")
        hashes = {r["name"]:r["sha256"] for r in native["binaries"]}
        need(set(hashes) == NATIVE50_NAMES,"50助手名集合错误")
        for row in members:
            number,relative = row["member"].split("/",1)
            if int(number) != declaration["version"]:
                continue
            need(pin(row["artifact"],root) == revision50_auxiliary_path(trial,row,root,relative),"50辅助部署pin错误")
            if row["kind"] == "native-helper":
                need(hashes[relative] == row["artifact"]["sha256"],"50/49助手非同一实际编译/原生字节")
            else:
                need(product["inventory"].get(row["source_relative"]) == row["artifact"]["sha256"],"50/49载荷不是对应冻结源")
    return {"members":len(members),"current_and_rollback_native_assertions":32}


def check_support50(spec,current,base):
    names = spec.get("support_source_paths",[])
    need(names == sorted(SUPPORT50) and len(names) == 36,"50必须精确声明36个原同字节支持文件")
    need(all(current["inventory"][n] == base["inventory"][n] for n in names),"50支持字节偏离真实合格49父源")
    record = load(pin(spec["support_integration"]))
    need(record.get("schema") == 1 and record.get("version") == 50 and record.get("passed") is True
         and record.get("files") == names and record.get("file_hashes") == {n:current["inventory"][n] for n in names}
         and record.get("source") == str(Path(current["root"])/"source")
         and record.get("all_parent_bytes_preserved") is True,"50支持集成回执/冻结字节不符")
    return {"files":len(names),"receipt_sha256":spec["support_integration"]["sha256"],"parent_bytes_preserved":True}


_check_spec45_49 = check_spec


def check_spec(path):
    revision50_archives(load(path))
    full = _check_spec45_49(path)
    if full["version"] != 50:
        return full
    spec,current,base = full["spec"],full["product"],full["base"]
    need(len(current["inventory"]) == 1915 and len(current["stages"]) == 60,"50必须为完整1915文件/60阶段同输入")
    revision = spec.get("revision")
    expected_features = 809 if revision == 2 else 808
    need(len(full["integration_hashes"]) == expected_features and spec.get("integration") is not None,
         "50修订必须完整精确集成809功能；原50保持808")
    need((REVISION50_QA_PATH in full["integration_hashes"]) == (revision == 2), "QA增量仅属于显式50 revision2")
    workspace = current["verified"]["stages"]["workspace"]
    raw = load(current["stages"]["workspace"]["path"])
    audit = raw.get("audit") or recount50_receipt(Path(current["stages"]["workspace"]["path"]).parent,raw)
    need(workspace["counts"]["failed"] == 0 and workspace["counts"]["ignored"] == 5
         and audit["top_level_summary"] == workspace["counts"]
         and audit["top_level_completed_targets"] == audit["cargo_reported_targets"] == workspace["targets"]
         and audit["all_reported_targets_completed"] and not audit["failed_tests"] and not audit["pending_suites"],
         "50完整当前workspace审计未闭合")
    required = {"group1-contracts","clock50-longpath","layout50-longpath","music50-module","music50-tools","group1-path-native"}
    required |= {"music50-"+kind+"-native" for kind in ("provider","cache","media47","ui","product-ui","visual")}
    need(required <= set(current["stages"]),"50缺少本组原问题或音乐累计阶段")
    trial = next(a for a in spec["archives"] if a["role"] == "trial")
    check_paired_installers50(spec,trial,current,base,spec["artifacts"]["installer"]["sha256"])
    full["auxiliary50"] = check_auxiliary50(spec,trial,current,base)
    full["support50"] = check_support50(spec,current,base)
    root = Path(current["root"])
    path = root/"group1-path-cases-1/path-boundary-result.json"
    cases = load(path)
    need(cases.get("passed") is True and cases.get("product_sha256") == current["exe_sha256"]
         and cases.get("product_preserved") is True and len(cases["cases"]) == 5
         and all(r["passed"] for r in cases["cases"])
         and [r.get("profile_length",r.get("extraction_root_length")) for r in cases["cases"]] == [202,202,104,109,96],
         "50原202/109/96路径矩阵未闭合")
    details = [("group1-path-native.json",path)]
    for kind,count in (("provider",48),("cache",40),("media47",50),("ui",13),("product-ui",13),("visual",15)):
        path = root/("music50-"+kind+"-native/music50-current-verified.json")
        row = load(path)
        need(row.get("passed") is True and row.get("records") == count and row.get("product_sha256") == current["exe_sha256"]
             and row.get("source") == str(root/"source"),"50音乐原问题/当前EXE绑定不完整："+kind)
        details.append(("music50-"+kind+".json",path))
    pins = {r["repository_path"]:r for r in spec["published_receipts"]}
    for name,path in details:
        pin_row = pins.get("tools/preview50/receipts/"+name)
        need(pin_row is not None and pin_row["path"] == str(path) and pin_row["sha256"] == file_sha(path)
             and pin_row["bytes"] == path.stat().st_size,"50本组原始验证详情必须逐字节发布："+name)
    full["group1"] = {"items":["D02","D03","D04"],"same_complete_input":True,"original_path_cases":5,"music_native_groups":6}
    return full


# 仅供 prepare_carrier13.py 拼入完整 contracts.py；不独立导入。
REVISION50_QA_PATH = "crates/desktop-icon-visibility/src/qa_native.rs"
REVISION50_ARCHIVES = {
    "trial": "docs/downloads/HarborDock-preview50-49-trial-2.zip",
    "source": "docs/downloads/HarborDock-preview50-development-source-2.zip",
    "tools": "docs/downloads/HarborDock-preview50-delivery-tools-2.zip",
}


def revision50_archives(spec):
    revision = spec.get("revision")
    if revision is None:
        need("revision_parent_publication" not in spec, "旧版不得混入修订父提交")
        need(all("revision" not in a for a in spec["archives"]), "旧输入不得声明修订档名")
        return
    need(type(revision) is int and revision == 2 and type(spec["version"]) is int and spec["version"] == 50,
         "修订入口仅接受整数version50/revision2")
    archives = spec["archives"]
    need(len(archives) == 3 and {a["role"] for a in archives} == set(REVISION50_ARCHIVES), "修订必须精确三ZIP")
    for archive in archives:
        need(type(archive.get("revision")) is int and archive["revision"] == 2 and
             archive["repository_path"] == REVISION50_ARCHIVES[archive["role"]], "修订只接受三份精确-2档名")


def revision50_trial_path(archive):
    revision = archive.get("revision")
    if revision is None:
        return archive.get("repository_path") == "docs/downloads/HarborDock-preview50-49-trial-1.zip"
    return (type(revision) is int and revision == 2 and archive.get("repository_path") == REVISION50_ARCHIVES["trial"])


def revision50_parent(spec, base, installers, public, proof):
    need(public["commit"] == proof.get("commit") and proof.get("version") == 49 and
         proof.get("kind") == "harbordock_fixed_publication45_48" and proof.get("repository") == REMOTE and
         proof.get("branch") == BRANCH and proof.get("product_sha256") == base["exe_sha256"] and
         proof.get("installer_sha256") == installers[0]["artifact"]["sha256"] and
         proof.get("release_qualification") is False, "产品配对父仍须为真实合格49公开proof")
    if spec.get("revision") is None:
        need(public["commit"] == spec["expected_head"], "原50发布父提交必须等于49配对父")
        return
    parent = spec.get("revision_parent_publication")
    need(type(spec["revision"]) is int and spec["revision"] == 2 and spec["version"] == 50 and
         isinstance(parent, dict) and set(parent) == {"commit", "proof"} and
         parent["commit"] == spec["expected_head"] and HEX40.fullmatch(str(parent["commit"])) and
         isinstance(parent["proof"], dict) and set(parent["proof"]) == {"path", "sha256", "bytes"},
         "修订必须显式绑定旧50发布父提交")
    previous = load(pin(parent["proof"]))
    need(previous.get("commit") == parent["commit"] and previous.get("version") == 50 and
         previous.get("kind") == "harbordock_fixed_publication45_48" and previous.get("repository") == REMOTE and
         previous.get("branch") == BRANCH and previous.get("base_sha256") == base["exe_sha256"] and
         previous.get("release_qualification") is False, "修订Git父必须是已公开旧50且使用同一49配对父")
    published = {r["repository_path"]: r for r in spec["published_receipts"]}
    row = published.get("tools/publication50/receipts/revision-parent50-proof.json")
    need(row is not None and {k: row[k] for k in ("path", "sha256", "bytes")} == parent["proof"],
         "旧50固定proof必须逐字节进入公开白名单")



def revision50_auxiliary_path(archive, row, root, relative):
    if archive.get("revision") == 2 and row["member"].startswith("50/"):
        if row["kind"] == "native-helper":
            return root / "desktop49-native/bin49" / relative
        return root / "source" / row["source_relative"]
    return root / relative


# 由修订载体读取原始日志；不改写verified/receipt/source。
def complete50_counts(root, verified):
    import copy
    result = copy.deepcopy(verified)
    for name in ("workspace", "doctests"):
        summary = result["stages"][name]
        if "counts" in summary and "targets" in summary:
            continue
        receipt_path = pin({"path": str(root / summary["receipt"]), "sha256": summary["receipt_sha256"]}, root)
        receipt = load(receipt_path)
        audit = recount50_receipt(receipt_path.parent, receipt)
        summary.update(counts=audit["top_level_summary"], targets=audit["top_level_completed_targets"])
    return result


def recount50_receipt(folder, receipt):
    import audit_counts as original_parser
    for leaf in ("stdout.log", "stderr.log"):
        pin({"path": str(folder / leaf), "sha256": receipt["logs"][leaf]})
    audit = original_parser.summarize(folder)
    need(audit["top_level_summary"]["failed"] == 0 and audit["all_reported_targets_completed"] and
         audit["top_level_completed_targets"] == audit["cargo_reported_targets"] > 0 and
         not audit["pending_suites"] and not audit["failed_tests"], "原日志计数/target不完整")
    clean_execution(receipt["execution"])
    return audit
