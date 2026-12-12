"""Real legacy-menu folder selection, shared preferences, and two-process restart."""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import time
import traceback

from config import PRODUCT, ROLLBACK, OLD_CLASS, NEW_CLASS, need, sha, write_json
from owned_controls import Run, s, until
from pair import wait_windows, process_output, tree_snapshot

ENUM_CHILD = s.bind(s.U, "EnumChildWindows", w.BOOL, w.HWND, s.CB, w.LPARAM)


def legacy_menu(exe: Path, version: int, root: Path, profile: Path) -> dict:
    root.mkdir()
    chosen = root / "chosen"
    chosen.mkdir()
    sentinel = chosen / "immutable.txt"
    sentinel.write_bytes(b"owned menu folder fixture\x00\xff\n")
    before = sha(sentinel)
    row = {"version": version, "native": {}}
    with Run(root / "job", profile, row["native"]) as run:
        parent, dock = run.dock(exe)
        run.wait_idle(parent.pid)
        row["selection"] = run.choose(dock, 177)
        dialog = run.window("#32770", timeout=30)
        child_pid = s.pid(dialog)
        child = run.register_existing(child_pid, origin="actual_menu_177_child",
                                      expected_parent=parent.pid, expected_image=exe,
                                      expected_args=["--icon-collections"])
        row["picker"] = run.register_window(dialog, child_pid)
        children = []
        @s.CB
        def collect(hwnd, _):
            children.append({"hwnd": int(hwnd), "class": s.class_name(hwnd),
                             "id": int(s.GET_ID(hwnd)), "text": run.text(hwnd)})
            return True
        ENUM_CHILD(dialog, collect, 0)
        row["picker_controls"] = children
        # The shell browse dialog accepts a path in its standard edit control.
        edits = [item for item in children if item["class"].casefold() == "edit"]
        need(len(edits) == 1, "legacy_folder_picker_edit_control_missing")
        text = c.create_unicode_buffer(str(chosen))
        run.message(edits[0]["hwnd"], 0x000C, 0, c.addressof(text))
        run.message(dialog, 0x0111, 1, s.GET_CHILD(dialog, 1))
        expected = OLD_CLASS
        hwnd = run.window(expected, child_pid, timeout=30)
        run.open_windows.pop(dialog, None)
        row["organizer"] = run.register_window(hwnd, child_pid)
        run.close_one(hwnd, "wm_close")
        run.finish_process(child_pid)
        run.close_one(dock, "sc_close")
        run.finish_process(parent.pid)
        run.finish()
    need(sha(sentinel) == before, "real menu folder sentinel changed")
    need((chosen / ".HarborDock39").is_dir(), "actual menu did not use chosen folder")
    row.update(passed=True, selected_directory=str(chosen), sentinel_preserved=True,
               child_identity=child)
    return row


def preferences(exe45: Path, exe44: Path, root: Path, profile: Path, schema: int) -> dict:
    root.mkdir()
    profile.mkdir()
    local = profile
    pref = local / "HarborDesk/Preferences/application.json"
    pref.parent.mkdir(parents=True)
    if schema == 1:
        value = dict(version=1, language="zh-CN", autostart=False, balancedMode=True)
    else:
        value = dict(version=2, preferences=dict(language="zh-CN", uiTheme="system",
            interfaceScale=125, autostart=False, balancedMode=True, gameMode=False,
            autoGameMode=False, gamePrograms=[], dataDirectory="", wallpaperDirectory="",
            updateReminders=True))
    pref.write_bytes((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode())
    fixtures = {
        "HarborDesk/Dock/dock-startup-v1.json": b'{"version":1,"mode":"window"}\n',
        "HarborDesk/Appearance/dock-v1.json": b'{"version":1,"preset":"frosted"}\n',
        "hidden-data.bin": b"owned existing profile hidden\x00\xff\n",
    }
    for name, data in fixtures.items():
        path = local / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    attrs = s.bind(s.K, "SetFileAttributesW", w.BOOL, w.LPCWSTR, w.DWORD)
    need(attrs(str(local / "hidden-data.bin"), 2), "profile_hidden_attribute_failed")
    original = {str(pref): sha(pref), **{str(local / p): sha(local / p) for p in fixtures}}
    row = {"schema_version": schema, "sequence": [44,45,44,45], "visits": [],
           "protected_files": original}
    for index, (version, exe) in enumerate(((44,exe44),(45,exe45),(44,exe44),(45,exe45))):
        visit = {"version": version, "native": {}}
        row["visits"].append(visit)
        with Run(root / ("job-" + str(index)), profile, visit["native"]) as run:
            process, streams = run.spawn(exe, ["--settings"])
            hwnd = run.window("HarborDesk.SettingsPanel.v1", process.pid, timeout=30)
            visit["window"] = run.register_window(hwnd, process.pid)
            need(run.message(s.GET_CHILD(hwnd, 6800), 0x0147) == 0,
                 "saved window startup mode not consumed")
            need(run.message(s.GET_CHILD(hwnd, 6810), 0x0147) == 2,
                 "saved frosted appearance not consumed")
            run.post(hwnd, 0x0111, 6832, s.GET_CHILD(hwnd, 6832))
            general = run.window("HarborDesk.ApplicationSettings.v2", process.pid, timeout=30)
            visit["application_settings"] = run.register_window(general, process.pid)
            need(run.message(s.GET_CHILD(general, 7100), 0x0147) == 0,
                 "existing language not consumed")
            need(run.message(s.GET_CHILD(general, 7102), 0x0147) == (1 if schema == 1 else 2),
                 "v1 defaults or v2 scale not consumed")
            run.close_one(general, "wm_close")
            run.close_one(hwnd, "wm_close" if index % 2 == 0 else "sc_close")
            run.finish_process(process.pid)
            run.finish()
        need(all(sha(Path(path)) == h for path, h in original.items()),
             "shared settings read/close rewrote existing configuration")
        visit["passed"] = True
    get_attrs = s.bind(s.K, "GetFileAttributesW", w.DWORD, w.LPCWSTR)
    need(get_attrs(str(local / "hidden-data.bin")) & 2, "hidden profile data attribute changed")
    row["passed"] = True
    return row


def restart(exe: Path, root: Path, profile: Path) -> dict:
    root.mkdir()
    row = {"native": {}, "stages": []}
    state = root / "restart-data"
    with Run(root / "job", profile, row["native"]) as run:
        for mode in ("write", "read"):
            process, streams = run.spawn(exe, ["--desktop-collections-restart-" + mode, str(state)])
            run.finish_process(process.pid, timeout=30)
            stdout, stderr = process_output(streams)
            need(not stderr, "two-process restart stderr")
            proof = json.loads(stdout)
            need(proof["status"] == "passed" and proof["mode"] == "restart-" + mode,
                 "two-process restart result mismatch")
            row["stages"].append({"pid": process.pid, "result": proof})
        run.finish()
    need(row["stages"][0]["pid"] != row["stages"][1]["pid"], "restart reused a process")
    row["passed"] = True
    return row


def main(out: Path) -> dict:
    out = out.resolve()
    need(not out.exists(), "extra checks require fresh QA directory")
    out.mkdir()
    raw = dict(schema=1, kind="preview45_menu_preferences_restart", passed=False,
               menu=[], preferences=[], restart=None)
    try:
        for version, product in ((44, ROLLBACK), (45, PRODUCT)):
            raw["menu"].append(legacy_menu(product / "HarborDock.exe", version,
                out / ("menu" + str(version)), out / ("m" + str(version))))
            print("完成真实菜单177：" + str(version), flush=True)
        for schema in (1,2):
            raw["preferences"].append(preferences(PRODUCT / "HarborDock.exe", ROLLBACK / "HarborDock.exe",
                out / ("prefs" + str(schema)), out / ("p" + str(schema)), schema))
            print("完成共享偏好：v" + str(schema), flush=True)
        raw["restart"] = restart(PRODUCT / "HarborDock.exe", out / "restart", out / "r")
        raw["passed"] = True
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    write_json(out / "verified.json", raw)
    print(json.dumps(dict(passed=raw["passed"], error=raw.get("error")), ensure_ascii=False), flush=True)
    return raw


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    raise SystemExit(0 if main(parser.parse_args().out)["passed"] else 1)
