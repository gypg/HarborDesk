"""Verify actual extracted preview37/36 GUI CMD launches and natural exits."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "taskbar34-qa"))
from native import Run, DOCK, s, need
from config import CLASS, NEW_IDS, sha, write_json

SPEC = importlib.util.spec_from_file_location("harbor37_gui_lineage", HERE.parent / "preview35/verify_gui.py")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
inspect = MODULE.inspect


def verify(archive, proof_file, out):
    proof = json.loads(proof_file.read_bytes())
    need(proof["passed"] and sha(archive) == proof["zip_sha256"], "unverified_preview37_trial")
    need(not out.exists() and out.parent.is_dir(), "new_gui_output_required")
    out.mkdir()
    root = out / "实际解压 [36-37] & GUI"
    root.mkdir()
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        need(len(names) == len(set(names)) == proof["members"] == 19, "gui_trial_inventory_mismatch")
        for name in names:
            parts = Path(name).parts
            need(not Path(name).is_absolute() and ".." not in parts and ":" not in name and "\\" not in name,
                 "gui_trial_member_path_invalid")
            target = root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(package.read(name))
    before = {name: sha(root / name) for name in names}
    ps = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
    specs = [("Capture-37.cmd", "37", "--capture"), ("Start-37.cmd", "37", "--windowed"),
             ("Rollback-36.cmd", "36", "--windowed"), ("Start-37.cmd", "37", "--windowed")]
    rows = []
    for index, (launcher, version, flag) in enumerate(specs):
        native = {}
        with Run(out / ("native-" + str(index)), out / "observer-profile", native) as session:
            session.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(root)
            process, _ = session.spawn(ps, ["-NoProfile", "-NonInteractive", "-Command",
                "Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; "
                "& $env:ComSpec /d /c " + launcher + "; exit $LASTEXITCODE"])
            hwnd = session.window(CLASS if flag == "--capture" else DOCK, timeout=30)
            parent, product = inspect(session, s.pid(hwnd))
            shell_pid, inner = inspect(session, parent)
            outer, command = inspect(session, shell_pid)
            need(outer == process.pid and command.samefile(cmd) and inner.samefile(ps)
                 and product.samefile(root / version / "HarborDock.exe"), "wrong_preview37_gui_launcher_lineage")
            session.adopt(hwnd, root / version / "HarborDock.exe", parent, flag)
            if flag == "--capture":
                controls = session.controls(hwnd, NEW_IDS)
                need(controls["controls"]["6500"]["enabled"] and not controls["controls"]["6520"]["enabled"],
                     "extracted_preview37_capture_controls_missing")
            else:
                _, menu = session.menu(hwnd)
                need([item for item in menu if item["id"] == 168] ==
                     [dict(id=168, label="截图与标注", disabled=False)], "extracted_capture_menu_168_missing")
            session.close(hwnd)
            session.finish_process(process.pid)
            session.finish()
        need(native["input_desktop_unchanged"] and not native["forced_cleanup"]
             and native["desktop_handle_released"], "unclean_preview37_gui_launcher_exit")
        rows.append(dict(cmd=launcher, version=version, product_arguments=[flag],
            system_cmd_and_powershell_lineage=True, native_options_or_menu_verified=True,
            wrapper_and_product_exit0=True, job_empty=True))
        write_json(out / ("native-" + str(index) + ".json"), native)
    after = {path.relative_to(root).as_posix(): sha(path) for path in root.rglob("*") if path.is_file()}
    need(all(after.get(name) == value for name, value in before.items())
         and all(name.startswith("profile/") for name in after.keys() - before.keys()), "gui_trial_package_bytes_changed")
    result = dict(schema=1, kind="extracted37_36_gui_launchers", passed=True, zip_sha256=proof["zip_sha256"],
        launches=rows, physical_input_desktop_unchanged=True, all_package_bytes_preserved=True,
        additional_trial_profile_files=len(after) - len(before), screen_acquisition_commands_sent=0,
        clipboard_commands_sent=0, system_mutation_buttons_invoked=0)
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("zip", "proof", "out"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    verify(options.zip.resolve(strict=True), options.proof.resolve(strict=True), options.out.resolve())
