"""Build .43/.42 actual trial and exact 979-member source ZIP; verify both hosts."""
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

SOURCE_ARCHIVE_KIND = "frozen_preview43_source_archive"


def coverage_counts():
    versions = 2
    checks_per_version = 1 + len(CHECKS)  # version plus every existing product check
    direct = versions * checks_per_version
    cmd = versions * checks_per_version
    tamper_per_version = 2 + len(ROUTES) + len(CHECKS)
    tamper = versions * 2 * tamper_per_version  # direct and CMD, expected exit code 1
    return dict(direct=direct, cmd=cmd, tamper_rejections=tamper,
                processes=1 + direct + cmd + tamper)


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
                  OLD_SETTINGS_CHECK=OLD_SETTINGS_CHECK)
    values.update({name.upper() + "_CHECK": check[1] for name, check in CHECKS.items()})
    for key, value in values.items():
        need(text.count("@" + key + "@") == 1, "runner_token_count:" + key)
        text = text.replace("@" + key + "@", value.replace("'", "''"))
    need(not re.search(r"@[A-Z_]+@", text), "unresolved_runner_token")
    return text.replace("\n", "\r\n").encode("utf-8-sig")


def commands():
    result = {"Start-43.cmd": ("43", ""), "Rollback-42.cmd": ("42", "")}
    for version in ("42", "43"):
        result["Version-" + version + ".cmd"] = (version, "VersionOnly")
        for name in CHECKS:
            if name in ROUTES:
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
    need(proof["passed"] and proof["version"] == VERSION_TEXT and proof["tree"] == TREE and proof["files"] == 979, "verified_product43_required")
    need(sha(product / "HarborDock.exe") == proof["exe_sha256"] == NEW_SHA and sha(old) == OLD_SHA, "pinned43_40_executables_required")
    notes = ("HarborDock .43 统一设置累计试用\r\n\r\n"
             "完整解压后 Start-43.cmd 打开 Dock；Settings-43.cmd 打开统一设置。\r\n"
             "统一设置下方“通用设置”打开语言、主题、缩放、登录启动及偏好。\r\n"
             "明确保存会写偏好；启动项只有在该保存动作需要变更时写入HKCU Run。\r\n"
             "取消放弃草稿，刷新读回保存值；失败回载实际状态，保留原数据。\r\n"
             "语言、主题和缩放由两个设置窗口实际消费；其余模块消费进度见 evidence.json。\r\n"
             "均衡/游戏/自动游戏/程序列表、目录迁移、更新提醒在本版本主要保存意图，等待生产消费者接入。\r\n"
             "Settings-Check-43.cmd 在自有临时HKCU子键跑13个原生场景，保持邻接值并清理。\r\n"
             "WidgetStyle-Check-43.cmd 保留 .42 材质矩阵检查；所有既有组件入口和检查保留。\r\n"
             "关闭窗口后 Rollback-42.cmd 回退；Start-43.cmd 返回。\r\n"
             "试用配置位于解压目录profile；收纳状态位于明确选择的目录。\r\n"
             "默认Windows PowerShell 5.1；HARBOR_TRIAL_HOST=pwsh可选PowerShell 7。\r\n")
    evidence = dict(version=VERSION, source_tree=TREE, source_files=979, exe_sha256=NEW_SHA,
                    product_verification_sha256=sha(product / "verified.json"), rollback_sha256=OLD_SHA,
                    workspace=proof["stages"]["workspace"], doctests=proof["stages"]["doctests"],
                    pending_qualifications=proof["pending_qualifications"], functional_parity_remaining=proof["functional_parity_remaining"],
                    verification_scope="core_development", release_qualification=False)
    files = {"43/HarborDock.exe": (product / "HarborDock.exe").read_bytes(), "42/HarborDock.exe": old.read_bytes(),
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
    result = dict(schema=1, kind="preview43_40_two_host_trial", passed=False, hosts=[])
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
                for version in ("42", "43"):
                    for name in ("Version", *CHECKS):
                        flag = "VersionOnly" if name == "Version" else name + "Check"
                        want = BASE_VERSION if name == "Version" and version == "42" else VERSION_TEXT if name == "Version" else expected_check(name, version)
                        rec, output = run.capture(host, shell_args(host, root, version, flag)[1:], 565 if name == "WidgetStyle" else 325)
                        need(not output[1].strip(), "actual_host_stderr:" + tag + version + name)
                        if name == "Version":
                            need(output[0].strip() == want, "version_output_mismatch:" + tag + version)
                        else:
                            check_output(name, version, output[0])
                        print(tag + " direct " + version + " " + name + " PASS", flush=True)
                        row["direct_checks"].append(dict(version=version, mode=flag,
                            exit_code=rec["exit_code"], natural_exit=rec["natural_exit"]))
                    for launcher, (selected, mode) in commands().items():
                        if selected != version or not (mode.endswith("Check") or mode == "VersionOnly"):
                            continue
                        rec, output = run.capture(host, cmd_args(host, launcher), 565 if mode == "WidgetStyleCheck" else 325)
                        name = "Version" if mode == "VersionOnly" else mode[:-5]
                        want = (BASE_VERSION if version == "42" else VERSION_TEXT) if name == "Version" else expected_check(name, version)
                        need(not output[1].strip(), "actual_cmd_stderr:" + launcher)
                        if name == "Version":
                            need(output[0].strip() == want, "CMD_version_output_mismatch:" + launcher)
                        else:
                            check_output(name, version, output[0])
                        print(tag + " CMD " + launcher + " PASS", flush=True)
                        row["cmd_checks"].append(dict(cmd=launcher, selected_host=tag,
                            exit_code=rec["exit_code"], natural_exit=rec["natural_exit"]))
                for version in ("42", "43"):
                    executable = root / version / "HarborDock.exe"
                    executable.write_bytes(b"owned tamper fixture; must reject before process start")
                    try:
                        modes = ("VersionOnly", "", *ROUTES, *(name + "Check" for name in CHECKS))
                        for mode in modes:
                            args = shell_args(host, root, version, mode)
                            rec, output = run.capture(host, args[1:], 35, (1,))
                            need(rec["natural_exit"] and rec["exit_code"] == 1
                                 and "unexpected_trial_executable" in output[1], "altered_selected_exe_accepted")
                            row["tamper_rejections"].append(dict(version=version,
                                entry="PS:" + (mode or "Dock"), exit_code=rec["exit_code"], natural_exit=rec["natural_exit"]))
                        for launcher, (selected, _) in commands().items():
                            if selected != version:
                                continue
                            rec, output = run.capture(host, cmd_args(host, launcher), 35, (1,))
                            need(rec["natural_exit"] and rec["exit_code"] == 1
                                 and "unexpected_trial_executable" in output[1], "altered_cmd_selected_exe_accepted")
                            row["tamper_rejections"].append(dict(version=version, entry=launcher,
                                exit_code=rec["exit_code"], natural_exit=rec["natural_exit"]))
                    finally:
                        executable.write_bytes(expected[version + "/HarborDock.exe"])
                run.finish()
            row.update(native=native, additional_check_files=preserved_members(root, expected), all_package_bytes_preserved=True)
            need(session_ok(native), "package_host_not_naturally_clean")
        counts = coverage_counts()
        need(all(len(h["direct_checks"]) == counts["direct"]
                 and len(h["cmd_checks"]) == counts["cmd"]
                 and len(h["tamper_rejections"]) == counts["tamper_rejections"]
                 and len(h["native"]["processes"]) == counts["processes"]
                 and all(p["natural_exit"] and p["exit_code"] == 0 for p in h["native"]["processes"][:1 + counts["direct"] + counts["cmd"]])
                 and all(p["natural_exit"] and p["exit_code"] == 1 for p in h["native"]["processes"][1 + counts["direct"] + counts["cmd"]:])
                 for h in result["hosts"]), "package_process_or_exit_count_mismatch")
        result.update(passed=True, zip_sha256=sha(archive), zip_bytes=archive.stat().st_size, members=len(expected),
                      direct_checks=sum(len(h["direct_checks"]) for h in result["hosts"]),
                      cmd_checks=sum(len(h["cmd_checks"]) for h in result["hosts"]),
                      tamper_rejections=sum(len(h["tamper_rejections"]) for h in result["hosts"]),
                      natural_exit0=sum(1 + len(h["direct_checks"]) + len(h["cmd_checks"]) for h in result["hosts"]),
                      natural_expected_exit1=sum(len(h["tamper_rejections"]) for h in result["hosts"]),
                      process_count=sum(len(h["native"]["processes"]) for h in result["hosts"]), all_jobs_empty=True)
    except Exception as error:
        result.update(error=str(error), error_type=type(error).__name__)
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    write_json(out / "verified.json", result)
    need(result["passed"], "package_verification_failed; inspect preserved failure.local.txt")
    print(json.dumps({k: v for k, v in result.items() if k != "hosts"}, ensure_ascii=False), flush=True)
    return result


def build(product, old, out, verify_hosts=True):
    out.mkdir(parents=True, exist_ok=False)
    source_files = inventory(product / "source")
    need(len(source_files) == 979 and tree_digest(source_files) == TREE, "exact_frozen41_source_required")
    source_zip = out / "HarborDock-preview43-development-source.zip"
    write_zip({"HarborDesk/" + name: (product / "source" / name).read_bytes() for name in source_files}, source_zip)
    source = dict(schema=1, kind=SOURCE_ARCHIVE_KIND, files=979, tree=TREE, zip_sha256=sha(source_zip), zip_bytes=source_zip.stat().st_size)
    write_json(out / "source-archive.json", source)
    text = (HERE / "rebuild_source.py").read_text("utf-8")
    for name, value in (("ZIP_SHA", repr(source["zip_sha256"])), ("ZIP_BYTES", str(source["zip_bytes"]))):
        text, count = re.subn(r"^" + name + r" = .*$", name + " = " + value, text, flags=re.M)
        need(count == 1, "rebuild_constant_missing")
    target = HERE / "rebuild_source.py"
    temp = target.with_suffix(".tmp")
    temp.write_text(text, encoding="utf-8", newline="\n")
    temp.replace(target)
    shutil.copyfile(target, out / "rebuild-preview43.py")
    trial = out / "HarborDock-preview43-42-trial.zip"
    expected = members(product, old)
    write_zip(expected, trial)
    write_json(out / "package.json", dict(passed=True, source=source, trial=dict(path=str(trial), sha256=sha(trial), bytes=trial.stat().st_size, members=len(expected)), runner_sha256=digest(expected["Start-Trial.ps1"])))
    if verify_hosts:
        verify(trial, expected, out / "v")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old42", "new_output"):
        p.add_argument(name, type=Path)
    p.add_argument("--build-only", action="store_true")
    p.add_argument("--verify-only", choices=("PS51", "PS7"))
    a = p.parse_args()
    if a.verify_only:
        root = a.new_output.resolve(strict=True)
        verify(root / "HarborDock-preview43-42-trial.zip", members(a.product, a.old42),
               root / ("v5" if a.verify_only == "PS51" else "v7"), (a.verify_only,))
    else:
        build(a.product.resolve(strict=True), a.old42.resolve(strict=True), a.new_output.resolve(), not a.build_only)
