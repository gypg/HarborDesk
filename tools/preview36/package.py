"""Package the exact .36 countdown source and a byte-checked .36/.35 trial."""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

from build import BASE_VERSION, COUNTDOWN_CHECK, TASKBAR_CHECK, VERSION, VERSION_TEXT, inventory, require, sha, tree_digest, write_json
from pair import OLD_SHA

HERE = Path(__file__).resolve().parent
HOST_SPEC = importlib.util.spec_from_file_location("harbor_preview36_host_invocation", HERE.parent / "field-pair25/host_invocation.py")
HOST = importlib.util.module_from_spec(HOST_SPEC)
HOST_SPEC.loader.exec_module(HOST)
shell_args = HOST.shell_args
PS_COMMIT = "733530fee4fecd3f0eff84ba17fa283a5dfddfb1"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def runner(new_sha, old_sha):
    text = subprocess.check_output(["git", "show", PS_COMMIT + ":tools/field-pair25/Start-Trial.ps1"],
                                   cwd=HERE.parents[1]).decode("utf-8-sig")
    def once(old, new):
        nonlocal text
        require(text.count(old) == 1, "Unexpected launcher anchor: " + old)
        text = text.replace(old, new)
    once("[Parameter(Mandatory,Position=0)][string]$TrialDirectory", "[Parameter(Position=0)][string]$TrialDirectory=$PSScriptRoot")
    once("[Parameter(Mandatory,Position=1)][ValidateSet('24','25')][string]$Version,[switch]$VersionOnly)",
         "[Parameter(Position=1)][ValidateSet('35','36')][string]$Version='36',[switch]$VersionOnly,[switch]$TaskbarCheck,[switch]$Taskbar,[switch]$Countdown,[switch]$CountdownCheck)")
    once("'24'='c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1';'25'='f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773'",
         f"'35'='{old_sha}';'36'='{new_sha}'")
    once("$dirs=@{", "$identity=@{'35'='" + BASE_VERSION + "';'36'='" + VERSION_TEXT + "'}[$Version]\n"
         "if (([int]$VersionOnly.IsPresent + [int]$TaskbarCheck.IsPresent + [int]$Taskbar.IsPresent + [int]$Countdown.IsPresent + [int]$CountdownCheck.IsPresent) -gt 1) {throw 'conflicting_modes'}\n$dirs=@{")
    once("if ($VersionOnly) { $info.Arguments='--version';",
         "if ($VersionOnly -or $TaskbarCheck -or $CountdownCheck) { $info.Arguments=if($TaskbarCheck){'--taskbar-check'}elseif($CountdownCheck){'--countdown-days-check'}else{'--version'};")
    once("else { $info.Arguments='--windowed' }",
         "elseif($Taskbar) { $info.Arguments='--taskbar' } elseif($Countdown) { $info.Arguments='--countdown-days' } else { $info.Arguments='--windowed' }")
    once("if($VersionOnly) {", "if($VersionOnly -or $TaskbarCheck -or $CountdownCheck) {")
    once('if($stdout.GetAwaiter().GetResult().Trim() -cne "HarborDesk Dock 0.6.0-preview.$Version")',
         "$expected=if($TaskbarCheck){'" + TASKBAR_CHECK + "'}elseif($CountdownCheck){'" + COUNTDOWN_CHECK + "'}else{$identity}\n"
         "            if($stdout.GetAwaiter().GetResult().Trim() -cne $expected)")
    once('Write-Output "HarborDesk Dock 0.6.0-preview.$Version"', "Write-Output $expected")
    return text.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8-sig")


def command(args):
    return ("@echo off\r\nsetlocal DisableDelayedExpansion\r\nset \"HARBOR_TRIAL_START=%~dp0Start-Trial.ps1\"\r\n"
        'powershell.exe -NoLogo -NoProfile -Command "& ([Management.Automation.WildcardPattern]::Escape($env:HARBOR_TRIAL_START)) '
        '-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START)) ' + args + '"\r\nexit /b %ERRORLEVEL%\r\n').encode("ascii")


def write_zip(members, destination):
    with zipfile.ZipFile(destination, "x") as package:
        for name, data in sorted(members.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 12, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            package.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)


def members(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    require(proof["passed"] and proof["version"] == VERSION_TEXT, "Unverified .36 product")
    current, previous = (product / "HarborDock.exe").read_bytes(), old.read_bytes()
    require(digest(current) == proof["exe_sha256"] and digest(previous) == OLD_SHA, "Wrong paired executable bytes")
    notes = ("HarborDock .36 / .35 本机配对试用\r\n\r\n"
        "完整解压后双击 Start-36.cmd 打开 Dock；Countdown-36.cmd 直达倒数日。\r\n"
        "新增 8 项预设、农历节日、年度重复、正计时及百日里程碑。\r\n"
        "Countdown-Check-36.cmd 运行模型、存储和隐藏原生控件自检。\r\n"
        "Taskbar-36.cmd 打开任务栏只读面板，Check-36.cmd 运行隔离事务自检。\r\n"
        "关闭 Dock 和面板后用 Rollback-35.cmd 回退，再用 Start-36.cmd 返回。\r\n"
        "试用配置保存在解压目录 profile 中。旧公历事件继续使用 v1；首次使用新规则后写入独立 v2。\r\n"
        "回退 .35 读取保留的 v1，返回 .36 读取 v2。两个记录均保留；新预设不写入 .35 的 v1。\r\n"
        "日常候选保持 .25/.24；本批交付倒数日功能补全，P1-P7 按原计划继续验收。\r\n")
    evidence = {"version": VERSION, "source_tree": proof["tree"], "source_files": proof["files"],
        "product_verification_sha256": sha(product / "verified.json"), "workspace": proof["stages"]["workspace"],
        "doctests": proof["stages"]["doctests"], "rollback_version": BASE_VERSION, "rollback_sha256": OLD_SHA}
    result = {"36/HarborDock.exe": current, "35/HarborDock.exe": previous,
        "Start-36.cmd": command("-Version '36'"), "Rollback-35.cmd": command("-Version '35'"),
        "Taskbar-36.cmd": command("-Version '36' -Taskbar"), "Check-36.cmd": command("-Version '36' -TaskbarCheck"),
        "README.txt": notes.encode("utf-8-sig"),
        "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8"),
        **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")}}
    result["Start-Trial.ps1"] = runner(digest(current), OLD_SHA)
    result["Countdown-36.cmd"] = command("-Version '36' -Countdown")
    result["Countdown-Check-36.cmd"] = command("-Version '36' -CountdownCheck")
    result["SHA256SUMS"] = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(result.items())).encode("utf8")
    require(len(result) == 17, "Unexpected .36/.35 trial member count")
    return result


def source_archive(product, destination):
    proof = json.loads((product / "verified.json").read_bytes())
    source = product / "source"
    files = inventory(source)
    require(proof["passed"] and len(files) == proof["files"] == 885 and tree_digest(files) == proof["tree"], "Unverified .36 source tree")
    with zipfile.ZipFile(destination, "x") as package:
        for name in sorted(files):
            info = zipfile.ZipInfo("HarborDesk/" + name, (2026, 12, 12, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            package.writestr(info, (source / name).read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    with zipfile.ZipFile(destination) as package:
        require(len(package.namelist()) == len(files), "Source ZIP count mismatch")
        require({name.removeprefix("HarborDesk/"): digest(package.read(name)) for name in package.namelist()} == files,
                "Source ZIP bytes mismatch")
    require(inventory(source) == files, "Source changed while packing")
    return {"schema": 1, "kind": "complete36_source_archive", "version": VERSION,
        "files": len(files), "tree": tree_digest(files), "zip_sha256": sha(destination),
        "zip_bytes": destination.stat().st_size, "source_preserved": True}


def rebuild_script(source_receipt, destination):
    text = (HERE.parent / "preview35/rebuild_source.py").read_text("utf8")
    replacements = {
        "HarborDock .35": "HarborDock .36",
        "ZIP_BYTES = 4075132": f"ZIP_BYTES = {source_receipt['zip_bytes']}",
        "4ba3161b40c258566f1cdcb2278974f2b41565b4516d8712816c9e1413950f57": source_receipt["zip_sha256"],
        "420790197403a8a68d2fd4ad6eb292b3ab3bf164239c842a2fd1b4f1669cc8ea": source_receipt["tree"],
        "FILES = 882": "FILES = 885", "0.6.0-preview.35": VERSION,
        "TEST_THREADS = 2": "COUNTDOWN_CHECK = '" + COUNTDOWN_CHECK + "'\nTEST_THREADS = 2",
        "for flag, expected in [('version', VERSION), ('taskbar-check', CHECK)]":
            "for flag, expected in [('version', VERSION), ('countdown-days-check', COUNTDOWN_CHECK), ('taskbar-check', CHECK)]",
        "('harbor-dock-appearance', ['--lib'], 32)":
            "('harbor-countdown-days', ['--lib'], 22),\n                             ('harbor-dock-appearance', ['--lib'], 32)",
        "env.update(TMP=env['TEMP']":
            "rustc = Path(subprocess.check_output(['rustup', 'which', 'rustc'], text=True, timeout=30).strip())\n"
            "    linker = rustc.parent.parent / 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'\n"
            "    require(linker.is_file(), 'installed Rust Windows LLD linker is required')\n"
            "    env['CARGO_ENCODED_RUSTFLAGS'] = '\\x1f'.join(['-C', 'linker=' + str(linker), '-C', 'linker-flavor=lld-link'])\n"
            "    env.update(TMP=env['TEMP']",
    }
    for old, new in replacements.items():
        require(old in text, "Unexpected standalone rebuild template: " + old)
        text = text.replace(old, new)
    require(not destination.exists(), "Rebuild script already exists")
    destination.write_text(text, encoding="utf8", newline="\n")
    compile(text, str(destination), "exec")


def verify(archive, expected, out):
    out.mkdir(parents=True, exist_ok=False)
    rows = []
    for tag, executable in (("WindowsPowerShell51", "powershell.exe"), ("pwsh", "pwsh.exe")):
        host = shutil.which(executable)
        require(host, "Missing PowerShell host: " + executable)
        root = out / ("实际解压 [35-36] & " + tag)
        root.mkdir()
        with zipfile.ZipFile(archive) as package:
            require(len(package.namelist()) == len(expected) and set(package.namelist()) == set(expected), "Trial ZIP inventory mismatch")
            for name, data in expected.items():
                require(package.read(name) == data, "Trial ZIP member mismatch: " + name)
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
        script = root / "Start-Trial.ps1"
        checked = []
        for version, flag, want in (("36", "-VersionOnly", VERSION_TEXT), ("36", "-CountdownCheck", COUNTDOWN_CHECK),
                ("36", "-TaskbarCheck", TASKBAR_CHECK), ("35", "-VersionOnly", BASE_VERSION), ("36", "-VersionOnly", VERSION_TEXT)):
            args = shell_args(host, script, root, version, "-VersionOnly")
            args[-1] = args[-1].replace("-VersionOnly", flag)
            proc = subprocess.run(args, capture_output=True, timeout=50, creationflags=subprocess.CREATE_NO_WINDOW)
            require(proc.returncode == 0 and proc.stdout.decode("utf-8-sig").strip() == want,
                    tag + " " + flag + ": " + proc.stderr.decode(errors="replace")[-700:])
            checked.append(want)
        for cmd, want in (("Check-36.cmd", TASKBAR_CHECK), ("Countdown-Check-36.cmd", COUNTDOWN_CHECK)):
            proc = subprocess.run(["cmd.exe", "/d", "/c", cmd], cwd=root, capture_output=True,
                                  timeout=50, creationflags=subprocess.CREATE_NO_WINDOW)
            require(proc.returncode == 0 and proc.stdout.decode("utf-8-sig").strip() == want, "Packaged CMD failed: " + cmd)
        executable_copy = root / "36/HarborDock.exe"
        executable_copy.write_bytes(b"not the registered executable")
        try:
            commands = [(shell_args(host, script, root, "36", "-VersionOnly"), None),
                        (["cmd.exe", "/d", "/c", "Check-36.cmd"], root),
                        (["cmd.exe", "/d", "/c", "Countdown-Check-36.cmd"], root)]
            for args, cwd in commands:
                proc = subprocess.run(args, cwd=cwd, capture_output=True, timeout=25, creationflags=subprocess.CREATE_NO_WINDOW)
                require(proc.returncode != 0 and b"unexpected_trial_executable" in proc.stderr, "Tampered executable was not rejected")
        finally:
            executable_copy.write_bytes(expected["36/HarborDock.exe"])
        require({path.relative_to(root).as_posix(): path.read_bytes() for path in root.rglob("*") if path.is_file()} == expected,
                "Extracted trial member bytes changed")
        rows.append({"host": tag, "identity_and_checks": checked, "cmd_checks": 2,
                     "tamper_rejections": 3, "all_member_bytes_preserved": True})
    result = {"schema": 1, "kind": "preview36_35_extracted_trial", "passed": True,
        "version": VERSION, "rollback_version": BASE_VERSION, "zip_sha256": sha(archive),
        "zip_bytes": archive.stat().st_size, "members": len(expected), "hosts": rows}
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old35", "downloads", "new_qa"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    product, old = args.product.resolve(strict=True), args.old35.resolve(strict=True)
    downloads = args.downloads.resolve(strict=True)
    trial_zip = downloads / "HarborDock-preview36-35-trial-1.zip"
    source_zip = downloads / "HarborDock-preview36-development-source-1.zip"
    source = source_archive(product, source_zip)
    write_json(product / "source-archive.json", source)
    rebuild_script(source, HERE / "rebuild_source.py")
    expected = members(product, old)
    write_zip(expected, trial_zip)
    verify(trial_zip, expected, args.new_qa.resolve())
