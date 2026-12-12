"""四次重新提取实际ZIP，以真实CMD启动、回退并核对完整父链和自然退出。"""
import argparse
import json
import os
from pathlib import Path
import traceback
import zipfile

from config import CLASS, COMMANDS, NEW_SHA, OLD_SHA, sha, write_json, need
from package import extract, cmd_args, preserved_members, isolate_host_cache
from owned_controls import (Run, DOCK, s, inspect, adopt_arguments, observe, menu_snapshot,
                            windows, close_clock, close_system, IN_JOB, w, c)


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
    need(proof["passed"] and sha(archive) == proof["zip_sha256"] and proof["members"] == 25,
         "GUI验收要求已通过的实际ZIP")
    need(not out.exists() and out.parent.is_dir(), "GUI回执要求新目录")
    out.mkdir()
    with zipfile.ZipFile(archive) as z:
        expected = {name: z.read(name) for name in z.namelist()}
    ps = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
    raw = dict(schema=1, kind="extracted40_39_gui_launchers", passed=False, launches=[],
               zip_sha256=sha(archive), current_sha256=NEW_SHA, previous_sha256=OLD_SHA)
    specs = [("Clock-40.cmd", "40", "--clock"), ("Start-40.cmd", "40", "--windowed"),
             ("Rollback-39.cmd", "39", "--windowed"), ("Start-40.cmd", "40", "--windowed")]
    try:
        for index, (name, version, flag) in enumerate(specs):
            root = out / ("中 [40] & g" + str(index+1))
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
                    hwnd = run.window(CLASS if flag == "--clock" else DOCK, timeout=30)
                    product = inspect(run, s.pid(hwnd))
                    inner = inspect(run, product["parent_pid"])
                    command = inspect(run, inner["parent_pid"])
                    need(command["parent_pid"] == outer.pid
                         and Path(command["image"]).samefile(cmd) and Path(inner["image"]).samefile(ps)
                         and Path(product["image"]).samefile(root / version / "HarborDock.exe"),
                         "CMD→PowerShell→产品父链不符")
                    need(command["argv"][-1] == name and "/c" in [v.lower() for v in command["argv"]],
                         "实际CMD参数不符")
                    register_ancestor(run, command)
                    register_ancestor(run, inner)
                    adopt_arguments(run, hwnd, root / version / "HarborDock.exe", inner["pid"], [flag])
                    row["actual_lineage"] = [inspect(run, outer.pid), command, inner, product]
                    run.wait_idle(product["pid"])
                    if flag == "--clock":
                        row["controls"] = observe(run, hwnd)
                        row["menus"] = menu_snapshot(run, hwnd)
                        run.message(hwnd, 0x111, 5152)
                        both = windows(run, product["pid"], 2)
                        child = next(h for h in both if h != hwnd)
                        close_clock(run, child, "wm_close", last=False)
                        need(s.IS_WINDOW(hwnd), "包装时钟关闭附加实例影响首钟")
                        close_clock(run, hwnd, "system_close", last=True)
                        row["single_instance_close_preserved_other"] = True
                    else:
                        _, menu = run.menu(hwnd)
                        need([item for item in menu if item["id"] == 153] == [dict(id=153, label="时钟与倒计时", disabled=False)],
                             "包装Dock菜单身份不符")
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
