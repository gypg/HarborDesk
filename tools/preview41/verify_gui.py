"""Four extracted CMD GUI launches with real parent chains and natural Job=0."""
import argparse
import json
import os
from pathlib import Path
import shutil
import traceback
from config import *
import package
from owned_controls import Run, DOCK, s, lifecycle, session_ok


def register_ancestor(run, pid):
    parent, path, args = run.inspect(pid)
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle and pid not in run.records, "ancestor_registration_failed")
    run.resources.callback(s.release, handle)
    record = dict(pid=pid, parent_pid=parent, image=str(path), command_line=args,
                  origin="actual_cmd_ancestor", job_member=True, natural_exit=False)
    run.records[pid] = handle, record
    run.receipt["processes"].append(record)
    return record


def verify(archive, product, old, out):
    expected = package.members(product, old)
    out.mkdir(parents=True, exist_ok=False)
    root = out / "中[]&G"
    package.extract(archive, expected, root)
    result = dict(schema=1, kind="extracted41_40_performance_dock_gui", passed=False, launches=[])
    specs = (("Performance-41.cmd", "41", "--performance", "powershell.exe"),
             ("Start-41.cmd", "41", "--windowed", "pwsh.exe"),
             ("Rollback-40.cmd", "40", "--windowed", "powershell.exe"),
             ("Performance-41.cmd", "41", "--performance", "pwsh.exe"))
    try:
        for number, (launcher, version, flag, host_name) in enumerate(specs):
            host = Path(shutil.which(host_name) or "missing")
            need(host.is_file(), "GUI_host_missing")
            native = {}
            row = dict(cmd=launcher, version=version, product_arguments=[flag], host=str(host), native=native)
            result["launches"].append(row)
            with Run(out / ("n" + str(number)), out / "observer", native) as run:
                run.env.update(HARBOR_TRIAL_QA_DIRECTORY=str(root), HARBOR_TRIAL_HOST="pwsh" if host_name == "pwsh.exe" else "powershell")
                parent, _ = run.spawn(host, package.cmd_args(host, launcher))
                hwnd = run.window(CLASS if flag == "--performance" else DOCK, timeout=40)
                inner_pid, image, arguments = run.inspect(s.pid(hwnd))
                cmd_pid, inner_image, inner_args = run.inspect(inner_pid)
                outer_pid, cmd_image, cmd_args = run.inspect(cmd_pid)
                need(outer_pid == parent.pid and inner_image.samefile(host)
                     and cmd_image.samefile(Path(os.environ["SystemRoot"]) / "System32/cmd.exe")
                     and image.samefile(root / version / "HarborDock.exe"), "actual_CMD_parent_chain_mismatch")
                ancestors = [register_ancestor(run, inner_pid), register_ancestor(run, cmd_pid)]
                run.adopt(hwnd, root / version / "HarborDock.exe", inner_pid, flag)
                row["lineage"] = dict(product_pid=s.pid(hwnd), product_image=str(image), product_command_line=arguments,
                                       inner_ps_pid=inner_pid, inner_ps_image=str(inner_image), inner_ps_args=inner_args,
                                       cmd_pid=cmd_pid, cmd_image=str(cmd_image), cmd_args=cmd_args, outer_ps_pid=parent.pid)
                if flag == "--performance":
                    row["performance"] = lifecycle(run, hwnd, 41)
                else:
                    _, menu = run.menu(hwnd)
                    need(any(r["id"] == 164 and not r["disabled"] for r in menu)
                         and any(r["id"] == 177 and not r["disabled"] for r in menu), "extracted_Dock_routes_missing")
                    row["dock_menu"] = menu
                run.close(hwnd)
                for ancestor in ancestors:
                    run.finish_process(ancestor["pid"])
                run.finish_process(parent.pid)
                run.finish()
            need(session_ok(native), "extracted_GUI_cleanup_failed")
            row.update(system_cmd_and_selected_host_lineage=True, all_four_processes_natural_exit0=True, job_empty=True)
        after = {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob("*") if p.is_file()}
        additional = sorted(after.keys() - expected.keys())
        need(all(after.get(n) == data for n, data in expected.items())
             and all(n.startswith("profile/") or n == 'Microsoft/Windows/PowerShell/ModuleAnalysisCache' for n in additional), "GUI_package_bytes_changed")
        result.update(passed=True, zip_sha256=sha(archive), launches_passed=4, actual_parent_chains=4,
                      natural_exit0=sum(p.get("natural_exit") and p.get("exit_code") == 0 for r in result["launches"] for p in r["native"]["processes"]),
                      all_jobs_empty=True, all_package_bytes_preserved=True, input_desktop_unchanged=True,
                      global_input_used=False, screenshot_acquisition_commands=0, clipboard_commands=0,
                      additional_owned_runtime_files=additional)
    except Exception as error:
        result.update(error=str(error), error_type=type(error).__name__)
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    write_json(out / "verified.json", result)
    print(json.dumps({k: v for k, v in result.items() if k != "launches"}, ensure_ascii=False), flush=True)
    return result["passed"]


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("zip", "product", "old40", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    raise SystemExit(0 if verify(a.zip.resolve(strict=True), a.product.resolve(strict=True), a.old40.resolve(strict=True), a.out.resolve()) else 1)
