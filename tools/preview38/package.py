"""Package the actual Rust preview38 calendar product with preview37 rollback."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import zipfile

from config import BASE_VERSION, VERSION, VERSION_TEXT, OLD_SHA, CALENDAR_CHECK, CAPTURE_CHECK, COUNTDOWN_CHECK, TASKBAR_CHECK, sha, write_json

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("preview38_package_shared", HERE.parent / "preview37/package.py")
SHARED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SHARED)
inventory, tree_digest, require = SHARED.inventory, SHARED.tree_digest, SHARED.require
HOST = SHARED.HOST
digest, write_zip = SHARED.digest, SHARED.write_zip


def runner(new_sha):
    text = SHARED.runner(new_sha).decode("utf-8-sig")
    text = text.replace("'36'", "'__PREVIOUS__'").replace("'37'", "'38'").replace("'__PREVIOUS__'", "'37'")
    anchors = {
        "[switch]$Capture,[switch]$CaptureCheck)": "[switch]$Capture,[switch]$CaptureCheck,[switch]$Calendar,[switch]$CalendarCheck)",
        "[int]$CaptureCheck.IsPresent)": "[int]$CaptureCheck.IsPresent + [int]$Calendar.IsPresent + [int]$CalendarCheck.IsPresent)",
        "$TaskbarCheck -or $CountdownCheck -or $CaptureCheck": "$TaskbarCheck -or $CountdownCheck -or $CaptureCheck -or $CalendarCheck",
        "elseif($CaptureCheck){'--capture-check'}": "elseif($CaptureCheck){'--capture-check'}elseif($CalendarCheck){'--calendar-check'}",
        "elseif($Capture) { $info.Arguments='--capture' }": "elseif($Capture) { $info.Arguments='--capture' } elseif($Calendar) { $info.Arguments='--calendar' }",
        "elseif($CaptureCheck){'" + CAPTURE_CHECK + "'}": "elseif($CaptureCheck){'" + CAPTURE_CHECK + "'}elseif($CalendarCheck){'" + CALENDAR_CHECK + "'}",
    }
    for old, new in anchors.items():
        require(old in text, "Calendar launcher anchor missing: " + old)
        text = text.replace(old, new)
    require("[ValidateSet('37','38')]" in text and "$Version='38'" in text, "Calendar trial identity mismatch")
    return text.encode("utf-8-sig")


def members(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    current, previous = (product / "HarborDock.exe").read_bytes(), old.read_bytes()
    require(proof["passed"] and proof["version"] == VERSION_TEXT and digest(current) == proof["exe_sha256"]
            and digest(previous) == OLD_SHA, "Verified .38/.37 product bytes required")
    notes = ("HarborDock .38 / .37 累计开发配对试用\r\n\r\n"
        "完整解压后 Start-38.cmd 打开 Dock；Calendar-38.cmd 直达八主题日历与日期任务看板。\r\n"
        "Calendar-Check-38.cmd 验证模型、偏好与隐藏原生控件。\r\n"
        "Capture-38.cmd 保留 .37 截图编辑；Countdown-38.cmd 保留倒数日规则。\r\n"
        "四看板按现有任务日期过滤；带起止时间的日程时间轴及All近期两周呈现继续对齐。\r\n"
        "独立Station原生剪贴板资格因本机创建错误5待测。\r\n"
        "关闭面板和 Dock 后运行 Rollback-37.cmd 回退，再用 Start-38.cmd 返回。\r\n"
        "原 .37/.36、.36/.35、.35/.33 与日常 .25/.24 包保持。\r\n")
    evidence = dict(version=VERSION, source_tree=proof["tree"], source_files=proof["files"],
        product_verification_sha256=sha(product / "verified.json"), workspace=proof["stages"]["workspace"],
        doctests=proof["stages"]["doctests"], rollback_version=BASE_VERSION, rollback_sha256=OLD_SHA,
        pending_qualifications=proof["pending_qualifications"], functional_parity_remaining=proof["functional_parity_remaining"],
        verification_scope=proof["verification_scope"], release_qualification=False)
    result = {"38/HarborDock.exe": current, "37/HarborDock.exe": previous, "README.txt": notes.encode("utf-8-sig"),
        "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf8"),
        "Start-Trial.ps1": runner(digest(current)),
        **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")}}
    commands = {"Start-38.cmd": "-Version '38'", "Rollback-37.cmd": "-Version '37'",
        "Calendar-38.cmd": "-Version '38' -Calendar", "Calendar-Check-38.cmd": "-Version '38' -CalendarCheck",
        "Capture-38.cmd": "-Version '38' -Capture", "Capture-Check-38.cmd": "-Version '38' -CaptureCheck",
        "Countdown-38.cmd": "-Version '38' -Countdown", "Countdown-Check-38.cmd": "-Version '38' -CountdownCheck",
        "Taskbar-38.cmd": "-Version '38' -Taskbar", "Check-38.cmd": "-Version '38' -TaskbarCheck"}
    result.update({name: SHARED.command(args) for name, args in commands.items()})
    result["SHA256SUMS"] = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(result.items())).encode("utf8")
    require(len(result) == 21, "Wrong calendar trial inventory")
    return result


def source_archive(product, destination, existing=False):
    result = SHARED.source_archive(product, destination, existing)
    result["kind"] = "complete38_source_archive"
    return result


def rebuild_script(source, product, destination):
    text = (HERE.parent / "preview37/rebuild_source.py").read_text("utf8")
    proof = json.loads((product / "verified.json").read_bytes())
    replacements = {
        "HarborDock .37": "HarborDock .38", "ZIP_BYTES = 4116288": "ZIP_BYTES = " + str(source["zip_bytes"]),
        "474066fbf7fa17cc53c4853614659a050a42b6085022a9995b9196dadfc83e31": source["zip_sha256"],
        "4bcd999411b3a795254a8dafd5d8abdf01736cbeabaf3bbad647d7cf11881aca": source["tree"],
        "FILES = 891": "FILES = " + str(source["files"]), "0.6.0-preview.37": VERSION,
        "('capture-check', '" + CAPTURE_CHECK + "'), ('taskbar-check', CHECK)":
            "('capture-check', '" + CAPTURE_CHECK + "'), ('calendar-check', '" + CALENDAR_CHECK + "'), ('taskbar-check', CHECK)",
        "('harbor-dock-appearance', ['--lib'], 32)":
            "('harbor-calendar-widget', ['--all-targets'], " + str(proof["component_tests"]["harbor-calendar-widget"]) + "),\n"
            "                             ('harbor-dock-appearance', ['--lib'], 32)",
    }
    for old, new in replacements.items():
        require(old in text, "Standalone calendar rebuild anchor missing: " + old)
        text = text.replace(old, new)
    compile(text, str(destination), "exec")
    with destination.open("x", encoding="utf8", newline="\n") as stream:
        stream.write(text)


def verify(archive, expected, out):
    require(not out.exists(), "Fresh calendar trial extraction output required")
    out.mkdir(parents=True)
    rows = []
    for tag, name in (("WindowsPowerShell51", "powershell.exe"), ("pwsh", "pwsh.exe")):
        host = shutil.which(name)
        require(host, "PowerShell host missing")
        root = out / ("实际解压 [37-38] & " + tag)
        root.mkdir()
        with zipfile.ZipFile(archive) as package:
            require(set(package.namelist()) == set(expected) and len(package.namelist()) == len(expected), "Calendar ZIP inventory mismatch")
            for name, data in expected.items():
                require(package.read(name) == data, "Calendar ZIP member mismatch")
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as stream:
                    stream.write(data)
        script = root / "Start-Trial.ps1"
        checks = []
        for version, flag, want in (("38", "-VersionOnly", VERSION_TEXT), ("38", "-CalendarCheck", CALENDAR_CHECK),
                ("38", "-CaptureCheck", CAPTURE_CHECK), ("38", "-CountdownCheck", COUNTDOWN_CHECK),
                ("38", "-TaskbarCheck", TASKBAR_CHECK), ("37", "-VersionOnly", BASE_VERSION), ("38", "-VersionOnly", VERSION_TEXT)):
            args = HOST.shell_args(host, script, root, version, "-VersionOnly")
            args[-1] = args[-1].replace("-VersionOnly", flag)
            process = subprocess.run(args, capture_output=True, timeout=70, creationflags=subprocess.CREATE_NO_WINDOW)
            require(process.returncode == 0 and process.stdout.decode("utf-8-sig").strip() == want,
                    tag + " " + flag + ": " + process.stderr.decode(errors="replace")[-1000:])
            checks.append(want)
        commands = (("Calendar-Check-38.cmd", CALENDAR_CHECK), ("Capture-Check-38.cmd", CAPTURE_CHECK),
                    ("Countdown-Check-38.cmd", COUNTDOWN_CHECK), ("Check-38.cmd", TASKBAR_CHECK))
        for name, want in commands:
            process = subprocess.run(["cmd.exe", "/d", "/c", name], cwd=root, capture_output=True, timeout=70,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
            require(process.returncode == 0 and process.stdout.decode("utf-8-sig").strip() == want, "Calendar packaged CMD failed: " + name)
        executable = root / "38/HarborDock.exe"
        executable.write_bytes(b"changed owned trial executable")
        try:
            attempts = [(HOST.shell_args(host, script, root, "38", "-VersionOnly"), None)] + [
                (["cmd.exe", "/d", "/c", name], root) for name, _ in commands]
            for args, directory in attempts:
                process = subprocess.run(args, cwd=directory, capture_output=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
                require(process.returncode != 0 and b"unexpected_trial_executable" in process.stderr, "Altered calendar EXE accepted")
        finally:
            executable.write_bytes(expected["38/HarborDock.exe"])
        require({path.relative_to(root).as_posix(): path.read_bytes() for path in root.rglob("*") if path.is_file()} == expected,
                "Actual calendar trial member bytes changed")
        rows.append(dict(host=tag, identity_and_checks=checks, cmd_checks=4, tamper_rejections=5, all_member_bytes_preserved=True))
    result = dict(schema=1, kind="preview38_37_extracted_trial", passed=True, version=VERSION, rollback_version=BASE_VERSION,
                  zip_sha256=sha(archive), zip_bytes=archive.stat().st_size, members=len(expected), hosts=rows)
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old37", "downloads", "new_qa"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--verify-only", action="store_true")
    options = parser.parse_args()
    product, old, downloads = (path.resolve(strict=True) for path in (options.product, options.old37, options.downloads))
    trial = downloads / "HarborDock-preview38-37-trial-1.zip"
    archive = downloads / "HarborDock-preview38-development-source-1.zip"
    source = source_archive(product, archive, options.verify_only)
    expected = members(product, old)
    if not options.verify_only:
        write_json(product / "source-archive.json", source)
        rebuild_script(source, product, HERE / "rebuild_source.py")
        write_zip(expected, trial, 6)
    verify(trial, expected, options.new_qa.resolve())
