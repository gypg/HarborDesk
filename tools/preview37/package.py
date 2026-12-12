"""Package the verified preview37 Rust product/source with preview36 rollback."""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import zipfile

from config import BASE_VERSION, VERSION, VERSION_TEXT, OLD_SHA, CAPTURE_CHECK, COUNTDOWN_CHECK, TASKBAR_CHECK, sha, write_json

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor37_source_inventory", HERE.parent / "preview36/build.py")
SOURCE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SOURCE)
inventory = SOURCE.inventory
tree_digest = SOURCE.tree_digest
require = SOURCE.require
HOST_SPEC = importlib.util.spec_from_file_location("harbor37_host", HERE.parent / "field-pair25/host_invocation.py")
HOST = importlib.util.module_from_spec(HOST_SPEC)
HOST_SPEC.loader.exec_module(HOST)
PS_COMMIT = "733530fee4fecd3f0eff84ba17fa283a5dfddfb1"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def command(args):
    return ("@echo off\r\nsetlocal DisableDelayedExpansion\r\nset \"HARBOR_TRIAL_START=%~dp0Start-Trial.ps1\"\r\n"
        'powershell.exe -NoLogo -NoProfile -Command "& ([Management.Automation.WildcardPattern]::Escape($env:HARBOR_TRIAL_START)) '
        '-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START)) ' + args + '"\r\nexit /b %ERRORLEVEL%\r\n').encode("ascii")


def runner(new_sha):
    text = subprocess.check_output(["git", "show", PS_COMMIT + ":tools/field-pair25/Start-Trial.ps1"],
                                   cwd=HERE.parents[1]).decode("utf-8-sig")
    def once(old, new):
        nonlocal text
        require(text.count(old) == 1, "Unexpected launcher template anchor: " + old)
        text = text.replace(old, new)
    once("[Parameter(Mandatory,Position=0)][string]$TrialDirectory", "[Parameter(Position=0)][string]$TrialDirectory=$PSScriptRoot")
    once("[Parameter(Mandatory,Position=1)][ValidateSet('24','25')][string]$Version,[switch]$VersionOnly)",
        "[Parameter(Position=1)][ValidateSet('36','37')][string]$Version='37',[switch]$VersionOnly,"
        "[switch]$TaskbarCheck,[switch]$Taskbar,[switch]$Countdown,[switch]$CountdownCheck,[switch]$Capture,[switch]$CaptureCheck)")
    once("'24'='c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1';'25'='f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773'",
        "'36'='" + OLD_SHA + "';'37'='" + new_sha + "'")
    once("$dirs=@{", "$identity=@{'36'='" + BASE_VERSION + "';'37'='" + VERSION_TEXT + "'}[$Version]\n"
        "if (([int]$VersionOnly.IsPresent + [int]$TaskbarCheck.IsPresent + [int]$Taskbar.IsPresent + "
        "[int]$Countdown.IsPresent + [int]$CountdownCheck.IsPresent + [int]$Capture.IsPresent + "
        "[int]$CaptureCheck.IsPresent) -gt 1) {throw 'conflicting_modes'}\n$dirs=@{")
    once("if ($VersionOnly) { $info.Arguments='--version';",
        "if ($VersionOnly -or $TaskbarCheck -or $CountdownCheck -or $CaptureCheck) { "
        "$info.Arguments=if($TaskbarCheck){'--taskbar-check'}elseif($CountdownCheck){'--countdown-days-check'}"
        "elseif($CaptureCheck){'--capture-check'}else{'--version'};")
    once("else { $info.Arguments='--windowed' }", "elseif($Taskbar) { $info.Arguments='--taskbar' } "
        "elseif($Countdown) { $info.Arguments='--countdown-days' } elseif($Capture) { $info.Arguments='--capture' } "
        "else { $info.Arguments='--windowed' }")
    once("if($VersionOnly) {", "if($VersionOnly -or $TaskbarCheck -or $CountdownCheck -or $CaptureCheck) {")
    once('if($stdout.GetAwaiter().GetResult().Trim() -cne "HarborDesk Dock 0.6.0-preview.$Version")',
        "$expected=if($TaskbarCheck){'" + TASKBAR_CHECK + "'}elseif($CountdownCheck){'" + COUNTDOWN_CHECK +
        "'}elseif($CaptureCheck){'" + CAPTURE_CHECK + "'}else{$identity}\n"
        "            if($stdout.GetAwaiter().GetResult().Trim() -cne $expected)")
    once('Write-Output "HarborDesk Dock 0.6.0-preview.$Version"', "Write-Output $expected")
    return text.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8-sig")


def members(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    current, previous = (product / "HarborDock.exe").read_bytes(), old.read_bytes()
    require(proof["passed"] and proof["version"] == VERSION_TEXT and digest(current) == proof["exe_sha256"]
            and digest(previous) == OLD_SHA, "Verified paired product bytes required")
    notes = ("HarborDock .37 / .36 本机配对试用\r\n\r\n"
        "完整解压后双击 Start-37.cmd 打开 Dock；Capture-37.cmd 直达截图编辑器。\r\n"
        "新增画笔、荧光笔、马赛克、Unicode文字、橡皮和图像复制；打开面板时不捕获图像。\r\n"
        "点击捕获按钮后编辑；文字框 Ctrl+C 复制选中文本，Ctrl+S 提交文字后另存。\r\n"
        "Capture-Check-37.cmd 使用生成图像与隐藏原生控件自检。\r\n"
        "独立 Window Station 的原生剪贴板资格因本机创建返回错误5待测；区域/混合DPI实机验收继续登记。\r\n"
        "Countdown-37.cmd 保留 .36 的倒数日规则，Countdown-Check-37.cmd 执行其自检。\r\n"
        "Taskbar-37.cmd 为只读任务栏入口，Check-37.cmd 执行隔离事务自检。\r\n"
        "关闭面板和 Dock 后运行 Rollback-36.cmd 回退，再用 Start-37.cmd 返回。\r\n"
        "配置保存在 profile 中；日常候选 .25/.24 和原 .36/.35、.35/.33 包保留。\r\n")
    evidence = dict(version=VERSION, source_tree=proof["tree"], source_files=proof["files"],
        product_verification_sha256=sha(product / "verified.json"), workspace=proof["stages"]["workspace"],
        doctests=proof["stages"]["doctests"], rollback_version=BASE_VERSION, rollback_sha256=OLD_SHA,
        verification_scope=proof.get("verification_scope", "core_development"),
        pending_qualifications=proof.get("pending_qualifications", []), release_qualification=False)
    result = {"37/HarborDock.exe": current, "36/HarborDock.exe": previous, "README.txt": notes.encode("utf-8-sig"),
        "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8"),
        "Start-Trial.ps1": runner(digest(current)),
        **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")}}
    commands = {"Start-37.cmd": "-Version '37'", "Rollback-36.cmd": "-Version '36'",
        "Taskbar-37.cmd": "-Version '37' -Taskbar", "Check-37.cmd": "-Version '37' -TaskbarCheck",
        "Capture-37.cmd": "-Version '37' -Capture", "Capture-Check-37.cmd": "-Version '37' -CaptureCheck",
        "Countdown-37.cmd": "-Version '37' -Countdown", "Countdown-Check-37.cmd": "-Version '37' -CountdownCheck"}
    result.update({name: command(args) for name, args in commands.items()})
    result["SHA256SUMS"] = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(result.items())).encode("utf8")
    require(len(result) == 19, "Wrong preview37 trial member count")
    return result


def write_zip(members, destination, level):
    with zipfile.ZipFile(destination, "x") as package:
        for name, data in sorted(members.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 12, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            package.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=level)


def source_archive(product, destination, existing=False):
    proof = json.loads((product / "verified.json").read_bytes())
    source = product / "source"
    files = inventory(source)
    require(proof["passed"] and len(files) == proof["files"] and tree_digest(files) == proof["tree"],
            "Verified source tree required")
    if not existing:
        write_zip({"HarborDesk/" + name: (source / name).read_bytes() for name in files}, destination, 9)
    with zipfile.ZipFile(destination) as package:
        require(len(package.namelist()) == len(files), "Source ZIP count mismatch")
        require({name.removeprefix("HarborDesk/"): digest(package.read(name)) for name in package.namelist()} == files,
                "Source ZIP member bytes mismatch")
    require(inventory(source) == files, "Source changed during packaging")
    return dict(schema=1, kind="complete37_source_archive", version=VERSION, files=len(files),
                tree=tree_digest(files), zip_sha256=sha(destination), zip_bytes=destination.stat().st_size,
                source_preserved=True)


def rebuild_script(source_receipt, product, destination):
    proof = json.loads((product / "verified.json").read_bytes())
    text = (HERE.parent / "preview36/rebuild_source.py").read_text("utf8")
    replacements = {
        "HarborDock .36": "HarborDock .37", "ZIP_BYTES = 4086657": "ZIP_BYTES = " + str(source_receipt["zip_bytes"]),
        "2ab0247a6e94310b56763dee0318d4b72e34e3d613cd7cda9012f39d4ea233b3": source_receipt["zip_sha256"],
        "e0a16c9fdc6a5a7fc75985d6d51f0273d8028419977a55015d210d82ef1597a0": source_receipt["tree"],
        "FILES = 885": "FILES = " + str(source_receipt["files"]), "0.6.0-preview.36": VERSION,
        "for flag, expected in [('version', VERSION), ('countdown-days-check', COUNTDOWN_CHECK), ('taskbar-check', CHECK)]":
            "for flag, expected in [('version', VERSION), ('countdown-days-check', COUNTDOWN_CHECK), "
            "('capture-check', '" + CAPTURE_CHECK + "'), ('taskbar-check', CHECK)]",
        "('harbor-dock-appearance', ['--lib'], 32)":
            "('harbor-capture-editor', ['--all-targets'], " + str(proof["component_tests"]["harbor-capture-editor"]) + "),\n"
            "                             ('harbor-capture-panel', ['--all-targets'], " +
            str(proof["component_tests"]["harbor-capture-panel"]) + "),\n"
            "                             ('harbor-dock-appearance', ['--lib'], 32)",
    }
    for old, new in replacements.items():
        require(old in text, "Unexpected standalone rebuild anchor: " + old)
        text = text.replace(old, new)
    require(not destination.exists(), "Retain the existing standalone rebuild script")
    compile(text, str(destination), "exec")
    with destination.open("x", encoding="utf8", newline="\n") as stream:
        stream.write(text)


def verify(archive, expected, out):
    require(not out.exists(), "New trial extraction output required")
    out.mkdir(parents=True)
    rows = []
    for tag, host in (("WindowsPowerShell51", "powershell.exe"), ("pwsh", "pwsh.exe")):
        import shutil
        host = shutil.which(host)
        require(host, "Required PowerShell host missing")
        root = out / ("实际解压 [36-37] & " + tag)
        root.mkdir()
        with zipfile.ZipFile(archive) as package:
            require(len(package.namelist()) == len(expected) and set(package.namelist()) == set(expected),
                    "Trial ZIP member set mismatch")
            for name, data in expected.items():
                require(package.read(name) == data, "Trial ZIP member mismatch: " + name)
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as stream:
                    stream.write(data)
        script = root / "Start-Trial.ps1"
        checks = []
        for version, flag, want in (("37", "-VersionOnly", VERSION_TEXT), ("37", "-CaptureCheck", CAPTURE_CHECK),
                ("37", "-CountdownCheck", COUNTDOWN_CHECK), ("37", "-TaskbarCheck", TASKBAR_CHECK),
                ("36", "-VersionOnly", BASE_VERSION), ("37", "-VersionOnly", VERSION_TEXT)):
            args = HOST.shell_args(host, script, root, version, "-VersionOnly")
            args[-1] = args[-1].replace("-VersionOnly", flag)
            proc = subprocess.run(args, capture_output=True, timeout=70, creationflags=subprocess.CREATE_NO_WINDOW)
            require(proc.returncode == 0 and proc.stdout.decode("utf-8-sig").strip() == want,
                    tag + " " + flag + ": " + proc.stderr.decode(errors="replace")[-900:])
            checks.append(want)
        commands = (("Check-37.cmd", TASKBAR_CHECK), ("Capture-Check-37.cmd", CAPTURE_CHECK),
                    ("Countdown-Check-37.cmd", COUNTDOWN_CHECK))
        for name, want in commands:
            proc = subprocess.run(["cmd.exe", "/d", "/c", name], cwd=root, capture_output=True,
                                  timeout=70, creationflags=subprocess.CREATE_NO_WINDOW)
            require(proc.returncode == 0 and proc.stdout.decode("utf-8-sig").strip() == want, "Packaged CMD failed: " + name)
        executable = root / "37/HarborDock.exe"
        executable.write_bytes(b"not the registered preview37 executable")
        try:
            attempted = [(HOST.shell_args(host, script, root, "37", "-VersionOnly"), None)] + [
                (["cmd.exe", "/d", "/c", name], root) for name, _ in commands]
            for args, directory in attempted:
                proc = subprocess.run(args, cwd=directory, capture_output=True, timeout=30,
                                      creationflags=subprocess.CREATE_NO_WINDOW)
                require(proc.returncode != 0 and b"unexpected_trial_executable" in proc.stderr,
                        "Altered trial executable was accepted")
        finally:
            executable.write_bytes(expected["37/HarborDock.exe"])
        require({path.relative_to(root).as_posix(): path.read_bytes() for path in root.rglob("*") if path.is_file()} == expected,
                "Extracted trial bytes changed")
        rows.append(dict(host=tag, identity_and_checks=checks, cmd_checks=len(commands), tamper_rejections=4,
                         all_member_bytes_preserved=True))
    result = dict(schema=1, kind="preview37_36_extracted_trial", passed=True, version=VERSION,
        rollback_version=BASE_VERSION, zip_sha256=sha(archive), zip_bytes=archive.stat().st_size,
        members=len(expected), hosts=rows)
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old36", "downloads", "new_qa"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--verify-only", action="store_true", help="Retain existing ZIPs and verify them in a fresh directory")
    options = parser.parse_args()
    product, old, downloads = (path.resolve(strict=True) for path in (options.product, options.old36, options.downloads))
    trial = downloads / "HarborDock-preview37-36-trial-1.zip"
    archive = downloads / "HarborDock-preview37-development-source-1.zip"
    source_receipt = source_archive(product, archive, options.verify_only)
    expected = members(product, old)
    if not options.verify_only:
        write_json(product / "source-archive.json", source_receipt)
        rebuild_script(source_receipt, product, HERE / "rebuild_source.py")
        write_zip(expected, trial, 6)
    verify(trial, expected, options.new_qa.resolve())
