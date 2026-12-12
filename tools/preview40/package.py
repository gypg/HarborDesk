"""生成 .40/.39 实际配对 ZIP；用双 PowerShell 宿主、真实 CMD 和 Job 验收。"""
import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import traceback
import zipfile

from config import (VERSION, VERSION_TEXT, BASE_VERSION, NEW_SHA, OLD_SHA, SOURCE_TREE, SOURCE_FILES,
                    CHECKS, COMMANDS, digest, sha, write_json, inventory, tree_digest, need, product_identity)

HERE = Path(__file__).resolve().parent
TRIAL_NAME = "HarborDock-preview40-39-trial-1.zip"
SOURCE_NAME = "HarborDock-preview40-development-source-1.zip"


def runner():
    text = (HERE / "Start-Trial.template.ps1").read_text("utf8")
    replacements = dict(OLD_SHA=OLD_SHA, NEW_SHA=NEW_SHA, BASE_VERSION=BASE_VERSION, VERSION_TEXT=VERSION_TEXT,
                        **{re.sub(r"(?<!^)(?=[A-Z])", "_", key).upper(): value for key, value in CHECKS.items()})
    for key, value in replacements.items():
        anchor = "@" + key + "@"
        need(text.count(anchor) == 1, "发布模板身份锚点不符：" + key)
        text = text.replace(anchor, value)
    need(not re.search(r"@[A-Z_]+@", text), "发布模板仍有未替换身份")
    return text.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8-sig")


def command(name, mode):
    version = "39" if name == "Rollback-39.cmd" else "40"
    arguments = "-Version '" + version + "'" + (" -" + mode if mode else "")
    if mode == "Organizer":
        arguments += " -CollectionsDirectory $env:HARBOR_TRIAL_COLLECTIONS_DIRECTORY"
    return ("@echo off\r\nsetlocal DisableDelayedExpansion\r\n"
            'set "HARBOR_TRIAL_START=%~dp0Start-Trial.ps1"\r\n'
            'powershell.exe -NoLogo -NoProfile -Command "& ([Management.Automation.WildcardPattern]::Escape($env:HARBOR_TRIAL_START)) '
            '-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START)) ' + arguments + '"\r\n'
            'exit /b %ERRORLEVEL%\r\n').encode("ascii")


def members(product, old):
    proof = product_identity(product, old)
    evidence = dict(version=VERSION, source_tree=proof["tree"], source_files=proof["files"],
                    current_sha256=NEW_SHA, rollback_version=BASE_VERSION, rollback_sha256=OLD_SHA,
                    product_verification_sha256=sha(product / "verified.json"),
                    workspace=proof["stages"]["workspace"], doctests=proof["stages"]["doctests"],
                    clock=proof["stages"]["clock"], verification_scope=proof["verification_scope"],
                    pending_qualifications=proof["pending_qualifications"],
                    functional_parity_remaining=proof["functional_parity_remaining"], release_qualification=False)
    notes = ("HarborDock .40 / .39 累计 Rust 配对试用\r\n\r\n"
             "完整解压后 Start-40.cmd 打开 Dock；Clock-40.cmd 直达时钟与倒计时。\r\n"
             "Lume 12 槽（3/4 退役）与 GlassBoard 13 样式、颜色/透明度、26 档缩放、字体与位置可保存。\r\n"
             "菜单可新建最多16个独立时钟，关闭本时钟保留其他实例；隐藏全部并退出后下次恢复。\r\n"
             "Clock-Check-40.cmd 执行真实隐藏原生检查。所有状态保存在本包 profile 下。\r\n"
             "Calendar/Capture/Countdown/Organizer/Taskbar 入口和对应检查继续保留。\r\n"
             "关闭所有窗口后 Rollback-39.cmd 回退，再用 Start-40.cmd 返回。旧版保持新增外观与实例记录。\r\n"
             "时钟使用 DWM 模糊与 GDI 回退；Lume 光学材质、真实高DPI/睡眠和独立Station资格继续登记。\r\n")
    result = {"40/HarborDock.exe": (product / "HarborDock.exe").read_bytes(), "39/HarborDock.exe": old.read_bytes(),
              "Start-Trial.ps1": runner(), "README.txt": notes.encode("utf-8-sig"),
              "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8"),
              **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")},
              **{name: command(name, mode) for name, mode in COMMANDS.items()}}
    result["SHA256SUMS"] = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(result.items())).encode()
    need(len(result) == 25, ".40 试用ZIP成员数不符")
    return result


def write_zip(files, destination, level=6):
    with zipfile.ZipFile(destination, "x") as archive:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 12, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=level)


def source_archive(product, destination, existing=False):
    proof = json.loads((product / "verified.json").read_bytes())
    source = product / "source"
    files = inventory(source)
    need(proof["passed"] and len(files) == proof["files"] == SOURCE_FILES
         and tree_digest(files) == proof["tree"] == SOURCE_TREE, "冻结源码树不符")
    if not existing:
        write_zip({"HarborDesk/" + name: (source / name).read_bytes() for name in files}, destination, 9)
    with zipfile.ZipFile(destination) as archive:
        need(len(archive.namelist()) == len(set(archive.namelist())) == SOURCE_FILES, "源码ZIP成员数不符")
        need({name.removeprefix("HarborDesk/"): digest(archive.read(name)) for name in archive.namelist()} == files,
             "源码ZIP逐成员字节不符")
    need(inventory(source) == files, "打包期间冻结源码变化")
    return dict(schema=1, kind="complete40_source_archive", version=VERSION, files=SOURCE_FILES,
                tree=SOURCE_TREE, zip_sha256=sha(destination), zip_bytes=destination.stat().st_size, source_preserved=True)


def extract(archive, root, expected):
    root.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        need(len(names) == len(set(name.casefold() for name in names)) == len(expected)
             and set(names) == set(expected), "试用ZIP成员集合不符")
        for item in package.infolist():
            name = PurePosixPath(item.filename)
            need(not name.is_absolute() and ".." not in name.parts and name.as_posix() == item.filename
                 and ":" not in item.filename and "\\" not in item.filename
                 and stat.S_ISREG(item.external_attr >> 16), "非法试用ZIP成员")
            data = package.read(item)
            need(data == expected[item.filename], "试用ZIP成员字节不符")
            path = root / item.filename
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as stream:
                stream.write(data)


def permitted_check_output(name):
    return name.startswith("profile/temp/organizer-") or bool(re.fullmatch(
        r"profile/common/Microsoft/Windows/Caches/(?:cversions\.2|\{[0-9a-f-]{36}\}\.2\.ver0x[0-9a-f]{16})\.db", name, re.I))


def preserved_members(root, expected, gui=False):
    actual = inventory(root)
    need(all(actual.get(name) == digest(data) for name, data in expected.items()), "试用原成员发生变化")
    extras = actual.keys() - expected.keys()
    need(all((name.startswith("profile/") if gui else permitted_check_output(name)) for name in extras),
         "试用产生未登记文件")
    return len(extras)


def quoted(value):
    return "'" + str(value).replace("'", "''") + "'"


def ps_args(script, root, version, mode):
    need(version in ("39", "40") and mode in ("VersionOnly", *CHECKS, *COMMANDS.values()), "未登记发布调用")
    # -File 按字面路径启动，WinPS/PS7 共用；不依赖两者不同的命令发现转义规则。
    return ["-NoLogo", "-NoProfile", "-NonInteractive", "-File", str(script),
            "-TrialDirectory", str(root), "-Version", version, *(["-"+mode] if mode else [])]


def cmd_args(name):
    need(name in COMMANDS, "未登记CMD调用")
    return ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; & $env:ComSpec /d /c "
            + name + "; exit $LASTEXITCODE"]


def isolate_host_cache(run):
    # Windows PowerShell 会在新用户环境生成分析缓存；固定到外部观察者 profile。
    cache = run.profile / "ps-cache" / "ModuleAnalysisCache"
    cache.parent.mkdir(exist_ok=False)
    run.env["PSModuleAnalysisCachePath"] = str(cache)
    run.receipt["powershell_module_analysis_cache"] = str(cache)


def verify(archive, expected, out, reuse_host_proof=None):
    from owned_controls import Run
    need(not out.exists(), "解压验收输出必须是新目录")
    out.mkdir()
    raw = dict(schema=1, passed=False, hosts=[])
    try:
        reuse = None
        if reuse_host_proof is not None:
            prior = json.loads(reuse_host_proof.read_bytes())
            need(prior["zip_sha256"] == sha(archive) and prior["members"] == len(expected)
                 and prior["current_sha256"] == NEW_SHA and prior["previous_sha256"] == OLD_SHA,
                 "复用宿主回执的ZIP/产品身份不符")
            candidates = [row for row in prior["hosts"] if row["host"] == "WindowsPowerShell51" and row.get("passed")]
            need(len(candidates) == 1, "缺少完整通过的原WinPS宿主回执")
            reuse = candidates[0]
            native = reuse["native"]
            need(len(reuse["checks"]) == 15 and len(reuse["cmd_checks"]) == 6 and len(reuse["tamper_rejections"]) == 42
                 and native["job_empty"] and not native["forced_cleanup"] and native["active_before_cleanup"] == 0
                 and native["input_desktop_unchanged"] and native["desktop_handle_released"]
                 and not native["hard_timeout_triggered"], "原宿主调用或退出记录不完整")
            preserved_members(Path(reuse["extraction_root"]), expected)
            raw["reused_host_proof"] = dict(path=str(reuse_host_proof), sha256=sha(reuse_host_proof), host=reuse["host"])
        for tag, binary in (("WindowsPowerShell51", "powershell.exe"), ("PowerShell7", "pwsh.exe")):
            if reuse is not None and tag == reuse["host"]:
                raw["hosts"].append(reuse)
                print("复用已完整通过的包装宿主：" + tag, flush=True)
                continue
            host = shutil.which(binary)
            need(host, "缺少PowerShell宿主：" + binary)
            # 保留中文、[]和&调用路径；给旧版自检的临时事务文件留出路径空间。
            root = out / ("中 [40] & " + ("w" if tag == "WindowsPowerShell51" else "p"))
            extract(archive, root, expected)
            row = dict(host=tag, extraction_root=str(root), product_temp=str(root / "profile/temp"),
                       product_temp_length=len(str(root / "profile/temp")),
                       checks=[], cmd_checks=[], tamper_rejections=[], native={})
            raw["hosts"].append(row)
            try:
                with Run(out / (tag + "-job"), out / (tag + "-observer-profile"), row["native"], hard_seconds=420) as run:
                    isolate_host_cache(run)
                    run.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(root)
                    script = root / "Start-Trial.ps1"
                    for version, identity in (("39", BASE_VERSION), ("40", VERSION_TEXT)):
                        for mode, want in (("VersionOnly", identity), *CHECKS.items()):
                            observed = run.capture(host, ps_args(script, root, version, mode))
                            need(observed == [want, ""], "实际宿主身份或自检输出不符：" + tag + "/" + version + "/" + mode)
                            row["checks"].append(dict(version=version, mode=mode, actual=observed[0]))
                    need(run.capture(host, ps_args(script, root, "40", "VersionOnly")) == [VERSION_TEXT, ""], "返回新版身份不符")
                    row["checks"].append(dict(version="40", mode="VersionOnly", actual=VERSION_TEXT))
                    for name, mode in COMMANDS.items():
                        if mode not in CHECKS:
                            continue
                        need(run.capture(host, cmd_args(name)) == [CHECKS[mode], ""], "实际CMD自检输出不符：" + name)
                        row["cmd_checks"].append(name)
                    for version in ("40", "39"):
                        executable = root / version / "HarborDock.exe"
                        executable.write_bytes(b"changed owned extracted trial executable\n")
                        try:
                            modes = ("VersionOnly", *CHECKS, "Clock", "Calendar", "Capture", "Countdown", "Organizer", "Taskbar", "")
                            for mode in modes:
                                output = run.capture(host, ps_args(script, root, version, mode), expected=None, timeout=30)
                                need("unexpected_trial_executable" in output[1], "篡改EXE被宿主接收")
                                row["tamper_rejections"].append(dict(route="host", version=version, mode=mode))
                            for name in COMMANDS:
                                if (name == "Rollback-39.cmd") != (version == "39"):
                                    continue
                                output = run.capture(host, cmd_args(name), expected=None, timeout=30)
                                need("unexpected_trial_executable" in output[1], "篡改EXE被CMD接收：" + name)
                                row["tamper_rejections"].append(dict(route="cmd", version=version, cmd=name))
                        finally:
                            executable.write_bytes(expected[version + "/HarborDock.exe"])
                    run.finish()
                row["extra_owned_files"] = preserved_members(root, expected)
                row["passed"] = True
                print("完成包装宿主：" + tag, flush=True)
            finally:
                write_json(out / (tag + "-native.json"), row["native"])
        raw["passed"] = True
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw.update(kind="preview40_39_extracted_trial", version=VERSION, rollback_version=BASE_VERSION,
               zip_sha256=sha(archive), zip_bytes=archive.stat().st_size, members=len(expected),
               current_sha256=NEW_SHA, previous_sha256=OLD_SHA)
    write_json(out / "verified.json", raw)
    print(json.dumps({k: v for k, v in raw.items() if k != "hosts"}, ensure_ascii=False), flush=True)
    return raw


def main(product, old, downloads, out, verify_only=False, reuse_host_proof=None):
    need(not out.exists() and out.parent.is_dir(), "包装回执要求新目录")
    out.mkdir()
    source = source_archive(product, downloads / SOURCE_NAME, existing=(downloads / SOURCE_NAME).exists())
    write_json(out / "source-archive.json", source)
    expected = members(product, old)
    trial = downloads / TRIAL_NAME
    if not verify_only:
        write_zip(expected, trial)
        rebuild = HERE / "rebuild_source.py"
        need(rebuild.is_file(), "独立重建工具缺失")
        text = rebuild.read_text("utf8")
        need(source["zip_sha256"] in text and source["tree"] in text, "独立重建工具未绑定实际源码ZIP")
        with (downloads / "rebuild_source.py").open("xb") as stream:
            stream.write(rebuild.read_bytes())
    need(reuse_host_proof is None or verify_only, "复用宿主回执仅用于同一ZIP的verify-only")
    result = verify(trial, expected, out / "extracted", reuse_host_proof)
    write_json(out / "verified.json", dict(result, source_archive=source))
    return result["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old39", "downloads", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--verify-only", action="store_true")
    parser.add_argument("--reuse-host-proof", type=Path, help="复用同一ZIP已完整通过的WinPS宿主回执，仅重跑PS7")
    args = parser.parse_args()
    raise SystemExit(0 if main(args.product.resolve(strict=True), args.old39.resolve(strict=True),
                              args.downloads.resolve(strict=True), args.out.resolve(), args.verify_only,
                              args.reuse_host_proof.resolve(strict=True) if args.reuse_host_proof else None) else 1)
