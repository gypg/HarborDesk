"""Launch four freshly extracted trial GUIs through CMD and verify their full parent chains."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import traceback
import zipfile

from config import (
    BASE_VERSION, DOCK_CLASS, NEW_CLASS, NEW_EXE_SHA, OLD_CLASS,
    OLD_EXE_SHA, TRIAL_MEMBERS, TRIAL_NAME, VERSION_TEXT, need, sha,
    write_json,
)
from owned_controls import Run, s
from package import extract, preserved_members, isolate_host_cache

SPECS = (
    {"command": "Start-45.cmd", "version": "45", "mode": "Windowed",
     "flag": "--windowed", "class": DOCK_CLASS, "windows": 1},
    {"command": "Rollback-44.cmd", "version": "44", "mode": "Windowed",
     "flag": "--windowed", "class": DOCK_CLASS, "windows": 1},
    {"command": "Legacy-45.cmd", "version": "45", "mode": "Legacy",
     "flag": "--icon-collections", "class": NEW_CLASS, "windows": 1},
    {"command": "Desktop-45.cmd", "version": "45", "mode": "Desktop",
     "flag": "--desktop-collections", "class": NEW_CLASS, "windows": 2},
)


def owned_windows(run: Run, cls: str, count: int, timeout: float = 40) -> list[int]:
    from time import monotonic, sleep

    deadline = monotonic() + timeout
    while True:
        found = run.desk.windows(cls, visible_only=True)
        if len(found) == count:
            return found
        need(len(found) <= count, "trial_gui_window_count_exceeded:" + cls)
        if monotonic() >= deadline:
            raise TimeoutError(f"trial_gui_window_timeout:{cls}:expected={count}:found={len(found)}")
        sleep(0.05)


def launch_arguments(root: Path, spec: dict) -> list[str]:
    if spec["mode"] == "Windowed":
        return ["--windowed"]
    if spec["mode"] == "Legacy":
        return ["--icon-collections", str(root / "profile/legacy177")]
    state = root / "profile/desktop-state"
    user = root / "profile/desktop-user"
    public = root / "profile/desktop-public"
    return ["--desktop-collections", str(state), str(user), str(public)]


def register_chain(run: Run, cmd_process, hwnd: int, executable: Path,
                   expected_args: list[str], command_name: str) -> dict:
    product_pid = s.pid(hwnd)
    product = run.register_existing(product_pid, origin="actual_extracted_trial_product",
                                    expected_image=executable, expected_args=expected_args)
    powershell = run.inspect(product["parent_pid"])
    need(Path(powershell["image"]).name.casefold() in ("powershell.exe", "pwsh.exe"),
         "actual_trial_parent_is_not_powershell")
    need(powershell["parent_pid"] == cmd_process.pid,
         "actual_CMD_PowerShell_product_parent_chain_mismatch")
    ps_row = run.register_existing(powershell["pid"], origin="actual_cmd_powershell_child",
                                   expected_parent=cmd_process.pid,
                                   expected_image=powershell["image"])
    cmd_row = run.records[cmd_process.pid][1]
    cmd_row.update(run.inspect(cmd_process.pid))
    need(Path(cmd_row["image"]).name.casefold() == "cmd.exe", "outer_process_is_not_CMD")
    need(command_name.casefold() in [str(value).casefold() for value in cmd_row["argv"]],
         "actual_CMD_command_name_mismatch")
    need("/c" in [str(value).casefold() for value in cmd_row["argv"]],
         "actual_CMD_c_switch_missing")
    return {"cmd": cmd_row, "powershell": ps_row, "product": product}


def verify(archive: Path, package_proof: Path, out: Path) -> dict:
    archive, package_proof, out = archive.resolve(strict=True), package_proof.resolve(strict=True), out.resolve()
    proof = json.loads(package_proof.read_bytes())
    need(proof["passed"] and proof["zip_sha256"] == sha(archive)
         and proof["members"] == TRIAL_MEMBERS
         and proof["current_sha256"] == NEW_EXE_SHA
         and proof["previous_sha256"] == OLD_EXE_SHA,
         "GUI extraction requires a passed proof for this exact trial ZIP")
    need(not out.exists() and out.parent.is_dir(), "GUI result directory must be new")
    out.mkdir()
    with zipfile.ZipFile(archive) as package:
        expected = {name: package.read(name) for name in package.namelist()}
    cmd = shutil.which("cmd.exe") or str(Path(os.environ["SystemRoot"]) / "System32/cmd.exe")
    raw = {"schema": 1, "kind": "preview45_actual_extracted_gui_parent_chain",
           "passed": False, "launches": [], "zip_sha256": sha(archive),
           "current_sha256": NEW_EXE_SHA, "previous_sha256": OLD_EXE_SHA,
           "global_input_used": False, "screen_acquisition_commands_sent": 0,
           "login_or_browser_requested": False}
    try:
        for index, spec in enumerate(SPECS, 1):
            root = out / ("中[45]&" + str(index))
            extract(archive, root, expected)
            sentinel = root / "profile/home/user-sentinel.bin"
            sentinel.write_bytes(b"owned preview45 packaged user sentinel\x00\xff\n")
            sentinel_hash = sha(sentinel)
            executable = root / spec["version"] / "HarborDock.exe"
            wanted_version = VERSION_TEXT if spec["version"] == "45" else BASE_VERSION
            row = {"index": index, "command": spec["command"], "version": spec["version"],
                   "mode": spec["mode"], "expected_product_arguments": launch_arguments(root, spec),
                   "close_route": "wm_close" if index in (1, 3) else "sc_close",
                   "native": {}}
            raw["launches"].append(row)
            try:
                with Run(out / ("job-" + str(index)),
                         out / ("observer-profile-" + str(index)), row["native"]) as run:
                    run.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(root)
                    isolate_host_cache(run, root)
                    run.env["HARBOR_TRIAL_START"] = str(root / "Start-Trial.ps1")
                    outer, _ = run.spawn(cmd, ["/d", "/c", spec["command"]])
                    windows = owned_windows(run, spec["class"], spec["windows"])
                    lineage = register_chain(run, outer, windows[0], executable,
                                             row["expected_product_arguments"], spec["command"])
                    lineages = [lineage]
                    for hwnd in windows[1:]:
                        need(s.pid(hwnd) == lineage["product"]["pid"],
                             "peer collection HWND belongs to a different product process")
                        run.register_window(hwnd, lineage["product"]["pid"])
                    row["window_observations"] = [run.register_window(hwnd, s.pid(hwnd))
                                                   for hwnd in windows]
                    row["actual_lineages"] = lineages
                    if spec["mode"] == "Windowed":
                        _, menu = run.menu(windows[0])
                        by_id = {item["id"]: item for item in menu}
                        need(by_id.get(177) == {"id": 177, "label": "图标收纳 · 指定目录",
                                                "disabled": False}, "actual Dock menu 177 changed")
                        if spec["version"] == "45":
                            need(by_id.get(179) == {"id": 179, "label": "桌面图标收纳 · 多窗口",
                                                    "disabled": False}, "actual Dock menu 179 changed")
                        else:
                            need(179 not in by_id, "rollback Dock unexpectedly exposes menu 179")
                        row["actual_dock_menu"] = menu
                    if spec["windows"] == 2:
                        row["close"] = run.close_all_windows(
                            s.pid(windows[0]), spec["class"],
                            first_route=row["close_route"])
                    else:
                        product_pid = s.pid(windows[0])
                        run.close_one(windows[0], row["close_route"])
                        run.finish_process(product_pid, timeout=35)
                        row["close"] = {"remaining_windows": 0, "external_route": row["close_route"],
                                        "natural_exit": True, "exit_code": 0}
                    product_pids = {lineage["product"]["pid"] for lineage in lineages}
                    for pid in product_pids:
                        need(run.records[pid][1].get("natural_exit") is True,
                             "trial product did not exit naturally")
                    for lineage in lineages:
                        run.finish_expected(lineage["powershell"]["pid"], expected=0, timeout=40)
                    run.finish_expected(outer.pid, expected=0, timeout=40)
                    run.finish()
                need(sha(sentinel) == sentinel_hash, "GUI launch changed packaged profile sentinel")
                row["extra_profile_files"] = preserved_members(root, expected, gui=True)
                row.update(passed=True, cmd_to_powershell_to_product_verified=True,
                           natural_exit0=True, job_empty=True, profile_sentinel_preserved=True)
                print("完成重新提取GUI父链：" + spec["command"], flush=True)
            except Exception as error:
                row.update(passed=False, error_type=type(error).__name__, error=str(error))
                if not row.get("failure_receipt"):
                    row["failure_receipt"] = str(out / ("launch-" + str(index) + "-failure.json"))
                    if not Path(row["failure_receipt"]).exists():
                        write_json(Path(row["failure_receipt"]), row)
                raise
            finally:
                write_json(out / ("job-" + str(index) + ".json"), row["native"])
        raw["passed"] = len(raw["launches"]) == 4 and all(row.get("passed") for row in raw["launches"])
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    raw.update(actual_gui_launches=len(raw["launches"]),
               natural_product_exit0=sum(bool(row.get("natural_exit0")) for row in raw["launches"]),
               all_private_jobs_empty=all(row.get("job_empty") for row in raw["launches"]),
               physical_input_desktop_unchanged=all(
                   row.get("native", {}).get("input_desktop_unchanged") is True for row in raw["launches"]),
               foreground_unchanged_observed=[row.get("native", {}).get("foreground_unchanged_observed")
                                              for row in raw["launches"]])
    write_json(out / "verified.json", raw)
    print(json.dumps({key: value for key, value in raw.items() if key != "launches"},
                     ensure_ascii=False), flush=True)
    return raw


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zip", type=Path)
    parser.add_argument("proof", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    result = verify(args.zip, args.proof, args.out)
    raise SystemExit(0 if result["passed"] else 1)
