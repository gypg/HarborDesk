"""四次重新提取实际ZIP，以真实CMD启动、回退并核对完整父链和自然退出。"""
import argparse
import json
import os
from pathlib import Path
import traceback
import zipfile

from config import CLASS, TRIAL_MEMBERS, COMMANDS, NEW_SHA, OLD_SHA, sha, write_json, need
from package import extract, cmd_args, preserved_members, isolate_host_cache
from owned_controls import (Run, DOCK, s, inspect, adopt_arguments, account_observe,
                             close_system, IN_JOB, w, c)


def register_ancestor(run, identity):
    pid = identity["pid"]
    need(pid not in run.records, "祖先进程已重复登记")
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, "启动器祖先打开失败")
    run.resources.callback(s.release, handle)
    member = w.BOOL()
    need(IN_JOB(handle, run.desk.job, c.byref(member)) and member.value, "启动器祖先不在Job")
    record = dict(identity, origin="actual_packaged_ancestor", natural_exit=False, job_member=True)
    run.records[pid] = handle, record
    run.receipt["processes"].append(record)


def verify(archive, proof_file, out):
    proof = json.loads(proof_file.read_bytes())
    need(proof["passed"] and sha(archive) == proof["zip_sha256"] and proof["members"] == TRIAL_MEMBERS,
         "GUI验收要求已通过的实际ZIP")
    need(not out.exists() and out.parent.is_dir(), "GUI回执要求新目录")
    out.mkdir()
    with zipfile.ZipFile(archive) as z:
        expected = {name: z.read(name) for name in z.namelist()}
    ps = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
    raw = dict(schema=1, kind="extracted44_43_gui_launchers", passed=False, launches=[],
               zip_sha256=sha(archive), current_sha256=NEW_SHA, previous_sha256=OLD_SHA)
    specs = [("Account-44.cmd", "44", "--account"), ("Start-44.cmd", "44", "--windowed"),
             ("Rollback-43.cmd", "43", "--windowed"), ("Account-44.cmd", "44", "--account")]
    try:
        for index, (name, version, flag) in enumerate(specs):
            root = out / ("中 [44] & g" + str(index+1))
            extract(archive, root, expected)
            sentinel = root / "profile/home/user-sentinel.bin"
            sentinel.write_bytes(b"owned packaged GUI user sentinel\x00\xff\n")
            before = sha(sentinel)
            row = dict(cmd=name, version=version, product_arguments=[flag], native={})
            raw["launches"].append(row)
            try:
                with Run(out / ("job-"+str(index+1)), out / ("observer-profile-"+str(index+1)), row["native"]) as run:
                    isolate_host_cache(run)
                    run.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(root)
                    outer, _ = run.spawn(ps, cmd_args(name))
                    account_mode = flag=="--account"
                    hwnd = run.window(CLASS if account_mode else DOCK, timeout=30)
                    product = inspect(run, s.pid(hwnd))
                    inner = inspect(run, product["parent_pid"])
                    command = inspect(run, inner["parent_pid"])
                    row["actual_lineage"] = [inspect(run, outer.pid), command, inner, product]
                    need(command["parent_pid"] == outer.pid
                         and Path(command["image"]).samefile(cmd) and Path(inner["image"]).samefile(ps)
                         and Path(product["image"]).samefile(root / version / "HarborDock.exe"),
                         "CMD→PowerShell→产品父链不符")
                    need(command["argv"][-1] == name and "/c" in [v.lower() for v in command["argv"]],
                         "实际CMD参数不符")
                    register_ancestor(run, command)
                    register_ancestor(run, inner)
                    adopt_arguments(run, hwnd, root / version / "HarborDock.exe", inner["pid"], [flag])
                    run.wait_idle(product["pid"])
                    if account_mode:
                        row["account"] = account_observe(run,hwnd,root/"profile/local")
                        route="system_close" if index==3 else "wm_close"
                        close_system(run,hwnd) if index==3 else run.close(hwnd)
                        row["account_close_route"]=route
                    else:
                        _, menu = run.menu(hwnd)
                        need([item for item in menu if item["id"] == 169] == [dict(id=169, label="统一设置", disabled=False)],
                             "包装Dock菜单身份不符")
                        need(bool([item for item in menu if item["id"]==178])==(version=="44"),"账号菜单代际不符")
                        row["dock_menu"] = menu
                        close_system(run, hwnd) if index == 2 else run.close(hwnd)
                    for pid in (inner["pid"], command["pid"], outer.pid):
                        run.finish_process(pid)
                    run.finish()
                need(sha(sentinel) == before, "包装GUI改变用户哨兵")
                row.update(passed=True, system_cmd_and_powershell_lineage=True,
                           wrapper_and_product_natural_exit0=True, job_empty=True,
                           package_bytes_preserved=True, extra_profile_files=preserved_members(root, expected, gui=True))
                print("完成实际提取启动："+name, flush=True)
            finally:
                write_json(out / ("job-"+str(index+1)+".json"), row["native"])
        raw["passed"] = True
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw.update(physical_input_desktop_unchanged=all(row["native"].get("input_desktop_unchanged") for row in raw["launches"]),
               foreground_unchanged_observed=all(row["native"].get("foreground_unchanged_observed") for row in raw["launches"]),
               global_input_used=False, screen_acquisition_commands_sent=0, clipboard_commands_sent=0)
    write_json(out / "verified.json", raw)
    print(json.dumps({k:v for k,v in raw.items() if k != "launches"}, ensure_ascii=False), flush=True)
    return raw["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("zip", "proof", "out"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if verify(args.zip.resolve(strict=True), args.proof.resolve(strict=True), args.out.resolve()) else 1)
