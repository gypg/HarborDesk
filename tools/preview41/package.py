"""Build .41/.40 actual trial and exact 943-member source ZIP; verify both hosts."""
import argparse
import base64
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import traceback
import zipfile
from config import *


def write_zip(files, destination):
    with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 12, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data, compresslevel=6)


def runner():
    text = (HERE / "Start-Trial.template.ps1").read_text("utf-8")
    values = dict(NEW_SHA=NEW_SHA, OLD_SHA=OLD_SHA, VERSION_TEXT=VERSION_TEXT, BASE_VERSION=BASE_VERSION,
                  OLD_PERFORMANCE_CHECK=OLD_PERFORMANCE_CHECK)
    values.update({name.upper() + "_CHECK": check[1] for name, check in CHECKS.items()})
    for key, value in values.items():
        need(text.count("@" + key + "@") == 1, "runner_token_count:" + key)
        text = text.replace("@" + key + "@", value.replace("'", "''"))
    need(not re.search(r"@[A-Z_]+@", text), "unresolved_runner_token")
    return text.replace("\n", "\r\n").encode("utf-8-sig")


def commands():
    result = {"Start-41.cmd": ("41", ""), "Rollback-40.cmd": ("40", "")}
    for version in ("40", "41"):
        result["Version-" + version + ".cmd"] = (version, "VersionOnly")
        for name in CHECKS:
            result[name + "-" + version + ".cmd"] = (version, name)
            result[name + "-Check-" + version + ".cmd"] = (version, name + "Check")
    return result


def command(version, mode):
    extra = (" -" + mode) if mode else ""
    if mode == "Organizer":
        extra += " -CollectionsDirectory $env:HARBOR_TRIAL_COLLECTIONS_DIRECTORY"
    script = ("$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);"
              "try { $path=Join-Path $env:HARBOR_TRIAL_DIRECTORY 'Start-Trial.ps1';"
              "$invoke=if($PSVersionTable.PSVersion.Major -ge 7){$path}else{[Management.Automation.WildcardPattern]::Escape($path)};"
              '& $invoke -TrialDirectory $env:HARBOR_TRIAL_DIRECTORY '
              "-Version '" + version + "'" + extra + '; exit 0 } catch { [Console]::Error.WriteLine($_.ToString()); exit 1 }')
    encoded = base64.b64encode(script.encode('utf-16le')).decode('ascii')
    text = ('@echo off\r\nsetlocal DisableDelayedExpansion\r\nset "HARBOR_TRIAL_DIRECTORY=%~dp0"\r\n'
            'set "HARBOR_TRIAL_PS=powershell.exe"\r\n'
            'if /i "%HARBOR_TRIAL_HOST%"=="pwsh" set "HARBOR_TRIAL_PS=pwsh.exe"\r\n'
            '"%HARBOR_TRIAL_PS%" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand '
            + encoded + '\r\nexit /b %errorlevel%\r\n')
    return text.encode("ascii")


def members(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    need(proof["passed"] and proof["version"] == VERSION_TEXT and proof["tree"] == TREE and proof["files"] == 943, "verified_product41_required")
    need(sha(product / "HarborDock.exe") == proof["exe_sha256"] == NEW_SHA and sha(old) == OLD_SHA, "pinned41_40_executables_required")
    notes = ("HarborDock .41 GPU / 网络性能累计试用\r\n\r\n"
             "完整解压后 Start-41.cmd 打开 Dock；Performance-41.cmd 打开性能面板。\r\n"
             "CPU、物理内存、GPU最忙物理引擎、物理网卡上传/下载速率均来自Windows计数器。\r\n"
             "隐藏/最小化停采，恢复时重建基线。后端错误和不可用会显示明确状态。\r\n"
             "Performance-Check-41.cmd 执行隐藏控件/共享采样/暂停恢复检查。\r\n"
             "Clock、Organizer、Calendar、Capture、Countdown、Taskbar入口及自检保留。\r\n"
             "关闭面板和Dock后 Rollback-40.cmd 回退；Start-41.cmd 返回。\r\n"
             "试用配置保存在本解压目录profile；收纳状态位于明确选择的目录。\r\n"
             "默认使用Windows PowerShell 5.1；HARBOR_TRIAL_HOST=pwsh可选PowerShell 7。\r\n"
             "共享源为进程内；灵动岛/频谱生产消费者、真实高DPI/睡眠资格继续单列。\r\n")
    evidence = dict(version=VERSION, source_tree=TREE, source_files=943, exe_sha256=NEW_SHA,
                    product_verification_sha256=sha(product / "verified.json"), rollback_sha256=OLD_SHA,
                    workspace=proof["stages"]["workspace"], doctests=proof["stages"]["doctests"],
                    pending_qualifications=proof["pending_qualifications"], functional_parity_remaining=proof["functional_parity_remaining"],
                    verification_scope="core_development", release_qualification=False)
    files = {"41/HarborDock.exe": (product / "HarborDock.exe").read_bytes(), "40/HarborDock.exe": old.read_bytes(),
             "Start-Trial.ps1": runner(), "README.txt": notes.encode("utf-8-sig"),
             "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode(),
             **{"profile/" + name + "/.keep": b"" for name in ("local", "roaming", "common", "temp", "home")}}
    files.update({name: command(*value) for name, value in commands().items()})
    files["SHA256SUMS"] = "".join(digest(data) + "  " + name + "\n" for name, data in sorted(files.items())).encode()
    return files


def extract(archive, expected, root):
    root.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(archive) as z:
        need(len(z.namelist()) == len(set(z.namelist())) == len(expected) and set(z.namelist()) == set(expected), "trial_inventory_mismatch")
        for name, data in expected.items():
            path = PurePosixPath(name)
            need(not path.is_absolute() and ".." not in path.parts and not any(c in name for c in ("\\", ":")), "trial_member_invalid")
            need(z.read(name) == data, "trial_member_bytes_mismatch")
            dest = root / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            with dest.open("xb") as f:
                f.write(data)


def encoded_args(host, script):
    script = "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);" + script
    return [str(host), "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", base64.b64encode(script.encode("utf-16le")).decode("ascii")]


def shell_args(host, root, version, flag):
    # Root travels as a UTF-16 command argument via environment, never shell code.
    return encoded_args(host, "try { $path=Join-Path $env:HARBOR_TRIAL_QA_DIRECTORY 'Start-Trial.ps1';$invoke=if($PSVersionTable.PSVersion.Major -ge 7){$path}else{[Management.Automation.WildcardPattern]::Escape($path)};& $invoke -TrialDirectory $env:HARBOR_TRIAL_QA_DIRECTORY -Version '" + version + "'" + (" -" + flag if flag else "") + "; exit 0 } catch { [Console]::Error.WriteLine($_.ToString()); exit 1 }")


def cmd_args(host, launcher):
    need(launcher in commands(), 'unknown_CMD_route')
    return encoded_args(host, 'Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; & $env:ComSpec /d /c ' + launcher + '; exit $LASTEXITCODE')[1:]


def permitted_check_output(name):
    return (name == 'Microsoft/Windows/PowerShell/ModuleAnalysisCache'
            or name.startswith("profile/temp/o")
            or bool(re.fullmatch(r"profile/common/Microsoft/Windows/Caches/(?:cversions\.2|\{[0-9a-f-]{36}\}\.2\.ver0x[0-9a-f]{16})\.db", name, re.I)))


def preserved_members(root, expected):
    actual = {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob("*") if p.is_file()}
    need(all(actual.get(n) == data for n, data in expected.items()), "original_trial_bytes_changed")
    need(all(permitted_check_output(n) for n in actual.keys() - expected.keys()), "unexpected_trial_check_output")
    return len(actual) - len(expected)


def verify(archive, expected, out, host_tags=('PS51', 'PS7')):
    from owned_controls import Run, session_ok
    out.mkdir(parents=True, exist_ok=False)
    result = dict(schema=1, kind="preview41_40_two_host_trial", passed=False, hosts=[])
    try:
        for number, (tag, command_name, major) in enumerate((("PS51", "powershell.exe", 5), ("PS7", "pwsh.exe", 7))):
            if tag not in host_tags:
                continue
            host = Path(shutil.which(command_name) or "missing")
            need(host.is_file(), "powershell_host_missing")
            root = out / ("中[]&" + str(number))  # Keep legacy Calendar self-check paths short.
            extract(archive, expected, root)
            native = {}
            row = dict(host=tag, host_path=str(host), direct_checks=[], cmd_checks=[], tamper_rejections=[], native=native)
            result["hosts"].append(row)
            with Run(out / ("n" + str(number)), out / ("p" + str(number)), native) as run:
                run.env.update(HARBOR_TRIAL_QA_DIRECTORY=str(root), HARBOR_TRIAL_HOST="pwsh" if major == 7 else "powershell")
                rec, output = run.capture(host, ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); @{major=$PSVersionTable.PSVersion.Major;version=$PSVersionTable.PSVersion.ToString();exe=[Diagnostics.Process]::GetCurrentProcess().MainModule.FileName}|ConvertTo-Json -Compress"])
                identity = json.loads(output[0])
                need(identity["major"] == major and Path(identity["exe"]).samefile(host), "actual_shell_identity_mismatch")
                row["actual_host_identity"] = identity
                for version in ("40", "41"):
                    for name in ("Version", *CHECKS):
                        flag = "VersionOnly" if name == "Version" else name + "Check"
                        want = BASE_VERSION if name == "Version" and version == "40" else VERSION_TEXT if name == "Version" else expected_check(name, version)
                        rec, output = run.capture(host, shell_args(host, root, version, flag)[1:])
                        need(output[0].strip() == want and not output[1].strip(), "actual_host_check_mismatch:" + tag + version + name)
                        row["direct_checks"].append(dict(version=version, mode=flag, exit_code=rec["exit_code"], natural_exit=rec["natural_exit"]))
                    for launcher, (selected, mode) in commands().items():
                        if selected != version or not (mode.endswith("Check") or mode == "VersionOnly"):
                            continue
                        rec, output = run.capture(host, cmd_args(host, launcher))
                        name = "Version" if mode == "VersionOnly" else mode[:-5]
                        want = (BASE_VERSION if version == "40" else VERSION_TEXT) if name == "Version" else expected_check(name, version)
                        need(output[0].strip() == want and not output[1].strip(), "actual_cmd_check_mismatch:" + launcher)
                        row["cmd_checks"].append(dict(cmd=launcher, selected_host=tag, exit_code=rec["exit_code"], natural_exit=True))
                for version in ("40", "41"):
                    executable = root / version / "HarborDock.exe"
                    executable.write_bytes(b"owned tamper fixture; must reject before process start")
                    try:
                        modes = ("VersionOnly", "", *ROUTES, *(name + "Check" for name in CHECKS))
                        for mode in modes:
                            args = shell_args(host, root, version, mode)
                            rec, output = run.capture(host, args[1:], 35, (1,))
                            need("unexpected_trial_executable" in output[1], "altered_selected_exe_accepted")
                            row["tamper_rejections"].append(dict(version=version, entry="PS:" + (mode or "Dock"), natural_exit=True))
                        for launcher, (selected, _) in commands().items():
                            if selected != version:
                                continue
                            rec, output = run.capture(host, cmd_args(host, launcher), 35, (1,))
                            need("unexpected_trial_executable" in output[1], "altered_cmd_selected_exe_accepted")
                            row["tamper_rejections"].append(dict(version=version, entry=launcher, natural_exit=True))
                    finally:
                        executable.write_bytes(expected[version + "/HarborDock.exe"])
                run.finish()
            row.update(native=native, additional_check_files=preserved_members(root, expected), all_package_bytes_preserved=True)
            need(session_ok(native), "package_host_not_naturally_clean")
        result.update(passed=True, zip_sha256=sha(archive), zip_bytes=archive.stat().st_size, members=len(expected),
                      direct_checks=sum(len(h["direct_checks"]) for h in result["hosts"]),
                      cmd_checks=sum(len(h["cmd_checks"]) for h in result["hosts"]),
                      tamper_rejections=sum(len(h["tamper_rejections"]) for h in result["hosts"]), all_jobs_empty=True)
    except Exception as error:
        result.update(error=str(error), error_type=type(error).__name__)
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    write_json(out / "verified.json", result)
    need(result["passed"], "package_verification_failed; inspect preserved failure.local.txt")
    print(json.dumps({k: v for k, v in result.items() if k != "hosts"}, ensure_ascii=False), flush=True)
    return result


def build(product, old, out):
    out.mkdir(parents=True, exist_ok=False)
    source_files = inventory(product / "source")
    need(len(source_files) == 943 and tree_digest(source_files) == TREE, "exact_frozen41_source_required")
    source_zip = out / "HarborDock-preview41-development-source.zip"
    write_zip({"HarborDesk/" + name: (product / "source" / name).read_bytes() for name in source_files}, source_zip)
    source = dict(schema=1, kind="complete41_source_archive", files=943, tree=TREE, zip_sha256=sha(source_zip), zip_bytes=source_zip.stat().st_size)
    write_json(out / "source-archive.json", source)
    text = (HERE / "rebuild_source.py").read_text("utf-8")
    for name, value in (("ZIP_SHA", repr(source["zip_sha256"])), ("ZIP_BYTES", str(source["zip_bytes"]))):
        text, count = re.subn(r"^" + name + r" = .*$", name + " = " + value, text, flags=re.M)
        need(count == 1, "rebuild_constant_missing")
    target = HERE / "rebuild_source.py"
    temp = target.with_suffix(".tmp")
    temp.write_text(text, encoding="utf-8", newline="\n")
    temp.replace(target)
    shutil.copyfile(target, out / "rebuild-preview41.py")
    trial = out / "HarborDock-preview41-40-trial.zip"
    expected = members(product, old)
    write_zip(expected, trial)
    write_json(out / "package.json", dict(passed=True, source=source, trial=dict(path=str(trial), sha256=sha(trial), bytes=trial.stat().st_size, members=len(expected)), runner_sha256=digest(expected["Start-Trial.ps1"])))
    verify(trial, expected, out / "v")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old40", "new_output"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    build(a.product.resolve(strict=True), a.old40.resolve(strict=True), a.new_output.resolve())
