"""Package actual cumulative Rust preview39 source/product and preview38 rollback."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

from config import (VERSION, VERSION_TEXT, BASE_VERSION, OLD_SHA, CALENDAR_CHECK, CAPTURE_CHECK,
                    COUNTDOWN_CHECK, TASKBAR_CHECK, ORGANIZER_CHECK, sha, write_json)

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor39_shared_package", HERE.parent / "preview37/package.py")
SHARED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SHARED)
inventory, tree_digest, require = SHARED.inventory, SHARED.tree_digest, SHARED.require
HOST, digest, write_zip = SHARED.HOST, SHARED.digest, SHARED.write_zip


def once(text, old, new):
    require(text.count(old) == 1, "Unexpected organizer package anchor: " + old)
    return text.replace(old, new)


def runner(new_sha):
    # The .37 template supplies the audited process/environment/hash handling;
    # constants are imported from this batch's config and routes are explicit.
    text = SHARED.runner(new_sha).decode("utf-8-sig").replace("\r\n", "\n")
    text = once(text, "$ErrorActionPreference = 'Stop'",
                "$ErrorActionPreference = 'Stop'\n[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)")
    text = text.replace("'36'", "'__ROLLBACK__'").replace("'37'", "'39'").replace("'__ROLLBACK__'", "'38'")
    text = once(text, "[switch]$Capture,[switch]$CaptureCheck)",
                "[switch]$Capture,[switch]$CaptureCheck,[switch]$Calendar,[switch]$CalendarCheck,"
                "[switch]$Organizer,[switch]$OrganizerCheck,[string]$CollectionsDirectory)")
    text = once(text, "[int]$CaptureCheck.IsPresent)",
                "[int]$CaptureCheck.IsPresent + [int]$Calendar.IsPresent + [int]$CalendarCheck.IsPresent + "
                "[int]$Organizer.IsPresent + [int]$OrganizerCheck.IsPresent)")
    # Two readback branches intentionally share the same check-mode predicate.
    require(text.count("$TaskbarCheck -or $CountdownCheck -or $CaptureCheck") == 2, "Check-mode branch count changed")
    text = text.replace("$TaskbarCheck -or $CountdownCheck -or $CaptureCheck",
                        "$TaskbarCheck -or $CountdownCheck -or $CaptureCheck -or $CalendarCheck -or $OrganizerCheck")
    text = once(text, "$dirs=@{", "if($CollectionsDirectory -and !$Organizer){throw 'collections_directory_requires_organizer'}\n$dirs=@{")
    text = once(text, "elseif($CaptureCheck){'--capture-check'}else{'--version'};",
                "elseif($CaptureCheck){'--capture-check'}elseif($CalendarCheck){'--calendar-check'}"
                "elseif($OrganizerCheck){'--icon-collections-check \"' + "
                "(Join-Path $root ('profile/temp/organizer-' + [guid]::NewGuid().ToString('N'))) + '\"'}else{'--version'};")
    text = once(text, "elseif($Capture) { $info.Arguments='--capture' } else { $info.Arguments='--windowed' }",
                "elseif($Capture) { $info.Arguments='--capture' } elseif($Calendar) { $info.Arguments='--calendar' } "
                "elseif($Organizer) { $info.Arguments='--icon-collections'; "
                "if($CollectionsDirectory){$chosen=(Get-Item -LiteralPath $CollectionsDirectory -Force).FullName.TrimEnd('\\'); "
                "if($chosen.Contains('\"')){throw 'invalid_collections_directory'}; $info.Arguments+=' \"'+$chosen+'\"'} } "
                "else { $info.Arguments='--windowed' }")
    text = once(text, "elseif($CaptureCheck){'" + CAPTURE_CHECK + "'}else{$identity}",
                "elseif($CaptureCheck){'" + CAPTURE_CHECK + "'}elseif($CalendarCheck){'" + CALENDAR_CHECK + "'}"
                "elseif($OrganizerCheck){'" + ORGANIZER_CHECK + "'}else{$identity}")
    text = once(text, "if(!$p.WaitForExit(10000))", "if(!$p.WaitForExit($(if($OrganizerCheck){90000}else{10000})))")
    text = once(text, "$info.RedirectStandardOutput=$true", "$info.RedirectStandardOutput=$true; "
                "$info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)")
    require("[ValidateSet('38','39')]" in text and "$Version='39'" in text, "Trial identity mismatch")
    return text.replace("\n", "\r\n").encode("utf-8-sig")


def members(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    current, previous = (product / "HarborDock.exe").read_bytes(), old.read_bytes()
    require(proof["passed"] and proof["version"] == VERSION_TEXT and digest(current) == proof["exe_sha256"]
            and digest(previous) == OLD_SHA, "Verified .39/.38 product bytes required")
    notes = ("HarborDock .39 / .38 累计 Rust 配对试用\r\n\r\n"
             "完整解压后 Start-39.cmd 打开 Dock；Organizer-39.cmd 选择本地目录进入图标收纳。\r\n"
             "菜单177提供同一入口；集合、标签页、引用整理、归档/还原、文件改名和.lnk创建已接入。\r\n"
             "Organizer-Check-39.cmd 执行50项模型、实际文件、存储、崩溃恢复和隐藏原生检查。\r\n"
             "当前使用单面板切换宿主；多窗口/跨窗拖动、系统桌面自动维护及原版材质继续对齐。\r\n"
             "Calendar-39.cmd、Capture-39.cmd、Countdown-39.cmd 保留前批功能。\r\n"
             "关闭面板和Dock后 Rollback-38.cmd 回退，再用 Start-39.cmd 返回。\r\n"
             "集合状态保存在所选目录.HarborDock39；旧版不会修改这个新记录。\r\n"
             "日常 .25/.24、.38/.37、.37/.36、.36/.35、.35/.33 包保持。\r\n")
    evidence = dict(version=VERSION, source_tree=proof["tree"], source_files=proof["files"],
                    product_verification_sha256=sha(product / "verified.json"), workspace=proof["stages"]["workspace"],
                    doctests=proof["stages"]["doctests"], rollback_version=BASE_VERSION, rollback_sha256=OLD_SHA,
                    pending_qualifications=proof["pending_qualifications"],
                    functional_parity_remaining=proof["functional_parity_remaining"],
                    verification_scope=proof["verification_scope"], release_qualification=False)
    result = {"39/HarborDock.exe": current, "38/HarborDock.exe": previous, "README.txt": notes.encode("utf-8-sig"),
              "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8"),
              "Start-Trial.ps1": runner(digest(current)),
              **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")}}
    commands = {"Start-39.cmd": "-Version '39'", "Rollback-38.cmd": "-Version '38'",
                "Organizer-39.cmd": "-Version '39' -Organizer -CollectionsDirectory $env:HARBOR_TRIAL_COLLECTIONS_DIRECTORY",
                "Organizer-Check-39.cmd": "-Version '39' -OrganizerCheck",
                "Calendar-39.cmd": "-Version '39' -Calendar", "Calendar-Check-39.cmd": "-Version '39' -CalendarCheck",
                "Capture-39.cmd": "-Version '39' -Capture", "Capture-Check-39.cmd": "-Version '39' -CaptureCheck",
                "Countdown-39.cmd": "-Version '39' -Countdown", "Countdown-Check-39.cmd": "-Version '39' -CountdownCheck",
                "Taskbar-39.cmd": "-Version '39' -Taskbar", "Check-39.cmd": "-Version '39' -TaskbarCheck"}
    result.update({name: SHARED.command(args) for name, args in commands.items()})
    result["SHA256SUMS"] = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(result.items())).encode("utf8")
    require(len(result) == 23, "Wrong organizer trial inventory")
    return result


def source_archive(product, destination, existing=False):
    result = SHARED.source_archive(product, destination, existing)
    result["kind"] = "complete39_source_archive"
    return result


def rebuild_script(source, product, destination):
    text = (HERE.parent / "preview38/rebuild_source.py").read_text("utf8")
    text = once(text, "HarborDock .38", "HarborDock .39")
    for name, value in (("ZIP_BYTES", str(source["zip_bytes"])), ("FILES", str(source["files"])),
                        ("ZIP_SHA", repr(source["zip_sha256"])), ("TREE_SHA", repr(source["tree"]))):
        text, count = re.subn(r"^" + name + r" = .*$", name + " = " + value, text, flags=re.M)
        require(count == 1, "Missing rebuild identity: " + name)
    text = text.replace("0.6.0-preview.38", VERSION)
    text = once(text, "('harbor-calendar-widget', ['--all-targets'], 92),",
                "('harbor-calendar-widget', ['--all-targets'], 92),\n"
                "                             ('harbor-icon-collections', ['--all-targets'], 21),")
    text = once(text, "    components = {}", "    require(run('organizer-native', [str(binary), '--icon-collections-check', "
                "str(out / 'owned-organizer-qa')], 120).splitlines() == [" + repr(ORGANIZER_CHECK) + "], "
                "'organizer native/file check mismatch')\n    components = {}")
    compile(text, str(destination), "exec")
    with destination.open("x", encoding="utf8", newline="\n") as stream:
        stream.write(text)


def preserved_members(root, expected):
    actual = {path.relative_to(root).as_posix(): path.read_bytes() for path in root.rglob("*") if path.is_file()}
    require(all(actual.get(name) == data for name, data in expected.items()), "Original trial bytes changed")
    require(all(permitted_check_output(name) for name in actual.keys() - expected.keys()),
            "Unexpected trial check output")
    return len(actual) - len(expected)


def permitted_check_output(name):
    return name.startswith("profile/temp/organizer-") or bool(re.fullmatch(
        r"profile/common/Microsoft/Windows/Caches/(?:cversions\.2|\{[0-9a-f-]{36}\}\.2\.ver0x[0-9a-f]{16})\.db",
        name, flags=re.I))


def verify(archive, expected, out):
    require(not out.exists(), "Fresh organizer extraction output required")
    out.mkdir(parents=True)
    rows = []
    for tag, name in (("WindowsPowerShell51", "powershell.exe"), ("pwsh", "pwsh.exe")):
        host = shutil.which(name)
        require(host, "PowerShell host missing")
        root = out / ("实际解压 [38-39] & " + tag)
        root.mkdir()
        with zipfile.ZipFile(archive) as package:
            require(set(package.namelist()) == set(expected) and len(package.namelist()) == len(expected),
                    "Organizer ZIP inventory mismatch")
            for name, data in expected.items():
                require(package.read(name) == data, "ZIP member mismatch")
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as stream:
                    stream.write(data)
        script = root / "Start-Trial.ps1"
        checks = []
        for version, flag, want in (("39", "-VersionOnly", VERSION_TEXT), ("39", "-OrganizerCheck", ORGANIZER_CHECK),
                ("39", "-CalendarCheck", CALENDAR_CHECK), ("39", "-CaptureCheck", CAPTURE_CHECK),
                ("39", "-CountdownCheck", COUNTDOWN_CHECK), ("39", "-TaskbarCheck", TASKBAR_CHECK),
                ("38", "-VersionOnly", BASE_VERSION), ("39", "-VersionOnly", VERSION_TEXT)):
            args = HOST.shell_args(host, script, root, version, "-VersionOnly")
            args[-1] = args[-1].replace("-VersionOnly", flag)
            process = subprocess.run(args, capture_output=True, timeout=130, creationflags=subprocess.CREATE_NO_WINDOW)
            require(process.returncode == 0 and process.stdout.decode("utf-8-sig").strip() == want,
                    tag + " " + flag + ": " + process.stderr.decode(errors="replace")[-1000:])
            checks.append(want)
        commands = (("Organizer-Check-39.cmd", ORGANIZER_CHECK), ("Calendar-Check-39.cmd", CALENDAR_CHECK),
                    ("Capture-Check-39.cmd", CAPTURE_CHECK), ("Countdown-Check-39.cmd", COUNTDOWN_CHECK),
                    ("Check-39.cmd", TASKBAR_CHECK))
        for name, want in commands:
            process = subprocess.run(["cmd.exe", "/d", "/c", name], cwd=root, capture_output=True, timeout=130,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
            require(process.returncode == 0 and process.stdout.decode("utf-8-sig").strip() == want,
                    "Packaged CMD failed: " + name + ": " + process.stderr.decode(errors="replace")[-1000:])
        executable = root / "39/HarborDock.exe"
        executable.write_bytes(b"changed owned trial executable")
        try:
            attempts = [(HOST.shell_args(host, script, root, "39", "-VersionOnly"), None)] + [
                (["cmd.exe", "/d", "/c", name], root) for name, _ in commands]
            for args, directory in attempts:
                process = subprocess.run(args, cwd=directory, capture_output=True, timeout=30,
                                         creationflags=subprocess.CREATE_NO_WINDOW)
                require(process.returncode != 0 and b"unexpected_trial_executable" in process.stderr,
                        "Altered organizer EXE accepted")
        finally:
            executable.write_bytes(expected["39/HarborDock.exe"])
        additional = preserved_members(root, expected)
        caches = sum(path.is_file() for path in (root / "profile/common/Microsoft/Windows/Caches").rglob("*.db"))
        rows.append(dict(host=tag, identity_and_checks=checks, cmd_checks=5, tamper_rejections=6,
                         all_member_bytes_preserved=True, owned_native_qa_files=additional - caches,
                         owned_profile_windows_shell_cache_files=caches))
    result = dict(schema=1, kind="preview39_38_extracted_trial", passed=True, version=VERSION,
                  rollback_version=BASE_VERSION, zip_sha256=sha(archive), zip_bytes=archive.stat().st_size,
                  members=len(expected), hosts=rows)
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old38", "downloads", "new_qa"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--verify-only", action="store_true")
    options = parser.parse_args()
    product, old, downloads = (path.resolve(strict=True) for path in (options.product, options.old38, options.downloads))
    trial = downloads / "HarborDock-preview39-38-trial-2.zip"
    archive = downloads / "HarborDock-preview39-development-source-2.zip"
    source = source_archive(product, archive, options.verify_only)
    expected = members(product, old)
    if not options.verify_only:
        write_json(product / "source-archive.json", source)
        rebuild_script(source, product, HERE / "rebuild_source_2.py")
        write_zip(expected, trial, 6)
    verify(trial, expected, options.new_qa.resolve())
