"""Verify actual extracted .39/.38 CMD launch chains and natural GUI exits."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import zipfile

from config import CLASS, CONTROL_IDS, sha, write_json
from owned_controls import Run, DOCK, s, need, observe, adopt_arguments

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor39_gui_lineage", HERE.parent / "preview35/verify_gui.py")
SHARED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SHARED)


def verify(archive, proof_file, out):
    proof = json.loads(proof_file.read_bytes())
    need(proof["passed"] and sha(archive) == proof["zip_sha256"], "unverified_organizer_trial")
    need(not out.exists() and out.parent.is_dir(), "new_gui_output_required")
    out.mkdir()
    root = out / "实际解压 [38-39] & GUI"
    root.mkdir()
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        need(len(names) == len(set(names)) == proof["members"] == 23, "organizer_gui_inventory_mismatch")
        for name in names:
            parts = Path(name).parts
            need(not Path(name).is_absolute() and ".." not in parts and ":" not in name and "\\" not in name,
                 "organizer_gui_member_invalid")
            target = root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(package.read(name))
    before = {name: sha(root / name) for name in names}
    directory = out / "所选目录 [39] & GUI"
    directory.mkdir()
    sentinel = directory / "sentinel.txt"
    sentinel.write_bytes(b"owned GUI organizer file; preserve\x00\xff\n")
    sentinel_before = sha(sentinel)
    ps = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
    specs = [("Organizer-39.cmd", "39", ["--icon-collections", str(directory)]),
             ("Start-39.cmd", "39", ["--windowed"]), ("Rollback-38.cmd", "38", ["--windowed"]),
             ("Start-39.cmd", "39", ["--windowed"])]
    rows = []
    for index, (launcher, version, arguments) in enumerate(specs):
        native = {}
        with Run(out / ("native-" + str(index)), out / "observer-profile", native) as session:
            session.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(root)
            session.env["HARBOR_TRIAL_COLLECTIONS_DIRECTORY"] = str(directory)
            process, _ = session.spawn(ps, ["-NoProfile", "-NonInteractive", "-Command",
                "Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; "
                "& $env:ComSpec /d /c " + launcher + "; exit $LASTEXITCODE"])
            hwnd = session.window(CLASS if arguments[0] == "--icon-collections" else DOCK, timeout=30)
            parent, product = SHARED.inspect(session, s.pid(hwnd))
            shell_pid, inner = SHARED.inspect(session, parent)
            outer, command = SHARED.inspect(session, shell_pid)
            need(outer == process.pid and command.samefile(cmd) and inner.samefile(ps)
                 and product.samefile(root / version / "HarborDock.exe"), "organizer_gui_launcher_lineage_mismatch")
            adopt_arguments(session, hwnd, root / version / "HarborDock.exe", parent, arguments)
            if arguments[0] == "--icon-collections":
                controls = observe(session, hwnd, CONTROL_IDS)
                need(controls["controls"]["221"]["enabled"], "organizer_sync_button_disabled")
                session.message(hwnd, 0x111, 221)
            else:
                _, menu = session.menu(hwnd)
                expected = [dict(id=177, label="图标收纳 · 指定目录", disabled=False)] if version == "39" else []
                need([item for item in menu if item["id"] == 177] == expected, "extracted_organizer_menu_mismatch")
            session.close(hwnd)
            session.finish_process(process.pid)
            session.finish()
        need(native["input_desktop_unchanged"] and not native["forced_cleanup"]
             and native["desktop_handle_released"], "organizer_gui_unclean_exit")
        need(sha(sentinel) == sentinel_before, "organizer_gui_changed_owned_file")
        rows.append(dict(cmd=launcher, version=version, product_arguments=arguments,
                         system_cmd_and_powershell_lineage=True, native_controls_or_menu_verified=True,
                         wrapper_and_product_exit0=True, job_empty=True))
        write_json(out / ("native-" + str(index) + ".json"), native)
    after = {path.relative_to(root).as_posix(): sha(path) for path in root.rglob("*") if path.is_file()}
    need(all(after.get(name) == value for name, value in before.items())
         and all(name.startswith("profile/") for name in after.keys() - before.keys()), "gui_trial_bytes_changed")
    result = dict(schema=1, kind="extracted39_38_gui_launchers", passed=True, zip_sha256=proof["zip_sha256"],
                  launches=rows, physical_input_desktop_unchanged=True, all_package_bytes_preserved=True,
                  additional_trial_profile_files=len(after) - len(before), owned_organizer_file_preserved=True,
                  screen_acquisition_commands_sent=0, clipboard_commands_sent=0, system_mutation_buttons_invoked=0)
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("zip", "proof", "out"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    verify(options.zip.resolve(strict=True), options.proof.resolve(strict=True), options.out.resolve())
