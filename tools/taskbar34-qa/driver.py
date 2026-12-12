"""Pair two supplied EXEs on never-activated desktops; no build or external QA dependency.

python -B -X utf8 driver.py new old new_output [--expected-new EXACT_VERSION]
    [--expected-new-sha256 EXACT_SHA256] [--expected-old-sha256 EXACT_SHA256]
"""
from __future__ import annotations

import argparse
from datetime import datetime
import hashlib
import json
from pathlib import Path
import re
import sys
import time
import traceback

from native import Run, s, need, until, DOCK, ICONS, TASKBAR
from summarize import public_receipt

EXPECTED_NEW = "HarborDesk Dock 0.6.0-preview.34+taskbar-entry.1"
EXPECTED_OLD = "HarborDesk Dock 0.6.0-preview.33"
OLD_SHA256 = "ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1"
ICON_IDS = tuple(range(0x5701, 0x5708))
TASKBAR_IDS = tuple(range(7601, 7609))
ICON_RECORD = "HarborDesk/DesktopIcons/desktop-icons-recovery-v1.json"
TASKBAR_RECORD = "HarborDesk/TaskbarPreview/preview-wal-v1.json"
WALLPAPER_RECORD = "HarborDesk/WallpaperPanel/wallpaper-wal-v1.json"


def now():
    return datetime.now().astimezone().isoformat()


def write_new(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def fingerprint(path):
    path = Path(path)
    st = path.stat()
    return dict(sha256=hashlib.sha256(path.read_bytes()).hexdigest(), size=st.st_size,
                mtime_ns=st.st_mtime_ns, file_id=st.st_ino)


def files(root):
    return {p.relative_to(root).as_posix(): fingerprint(p)
            for p in sorted(root.rglob("*")) if p.is_file()}


def compare_files(before, after):
    return dict(changed=[p for p in before.keys() & after.keys() if before[p] != after[p]],
                removed=sorted(before.keys() - after.keys()), added=sorted(after.keys() - before.keys()))


def verify_menu(rows, *, old):
    ids = [r["id"] for r in rows if r["id"] != 0xFFFFFFFF]
    need(len(ids) == len(set(ids)), "duplicate_real_panel_commands")
    need([r for r in rows if r["id"] == 175] ==
         [dict(id=175, label="桌面图标管理", disabled=False)], "menu_175_changed")
    taskbar = [r for r in rows if r["id"] == 176]
    need(taskbar == ([] if old else [dict(id=176, label="任务栏", disabled=False)]),
         "menu_176_old_new_contract_failed")


def icons_snapshot(run, hwnd):
    value = run.controls(hwnd, ICON_IDS)
    controls = value["controls"]
    need(all(not controls[str(i)]["enabled"] for i in ICON_IDS[:3]),
         "private_desktop_icon_mutations_unexpectedly_enabled")
    need(all(controls[str(i)]["enabled"] for i in ICON_IDS[3:5]),
         "icon_refresh_or_close_unavailable")
    need("当前不可操作" in controls[str(0x5706)]["text"], "private_icon_shell_status_wrong")
    return value


def taskbar_snapshot(run, hwnd):
    def settled():
        text = run.text(s.GET_CHILD(hwnd, 7606))
        return "shell_missing" in text or "只读不可用" in text or "未找到可验证" in text
    until(settled, "taskbar_private_read_did_not_settle", 12)
    value = run.controls(hwnd, TASKBAR_IDS)
    failures = []
    try:
        need(value["title"] == "HarborDock · 任务栏", "taskbar_title_mismatch")
    except s.Failure as error:
        failures.append(dict(reason=str(error), expected="HarborDock · 任务栏", observed=value["title"]))
    # Keep the title assertion red while completing the independent lifecycle
    # and roundtrip evidence. A cosmetic failure must not skip all four visits.
    value["contract_failures"] = failures
    need(value["class_name"] == TASKBAR, "taskbar_class_mismatch")
    controls = value["controls"]
    need(all(controls[str(i)]["class"].lower() == ("button" if i in (7603, 7604, 7605, 7607)
                                                  else "static") for i in TASKBAR_IDS),
         "taskbar_control_class_mismatch")
    need(all(x["visible"] for x in controls.values()), "taskbar_control_hidden")
    need(not controls["7603"]["enabled"] and not controls["7604"]["enabled"],
         "private_taskbar_mutations_unexpectedly_enabled")
    need(controls["7605"]["enabled"] and controls["7607"]["enabled"],
         "taskbar_refresh_or_close_unavailable")
    need("只读" in controls["7608"]["text"], "taskbar_readonly_mode_missing")
    return value


def visit(run, exe, *, old, index, close_via="wm_close"):
    proc, dock = run.dock(exe)
    _, rows = run.menu(dock)
    verify_menu(rows, old=old)
    result = dict(preview=33 if old else 34, sequence=index, panel_menu=rows,
                  dock_pid=int(proc.pid), taskbar_panels=[])
    # Actual 175 native popup, actual original manager, actual close.
    result["icons_selection"] = run.choose(dock, 175)
    icon = run.window(ICONS)
    result["icons_child"] = run.adopt(icon, exe, proc.pid, "--desktop-icons")
    result["icons"] = icons_snapshot(run, icon)
    run.close(icon, via="wm_close")
    if not old:
        for nth, route in enumerate((close_via, "escape"), 1):
            selection = run.choose(dock, 176)
            panel = run.window(TASKBAR)
            child = run.adopt(panel, exe, proc.pid, "--taskbar")
            snapshot = taskbar_snapshot(run, panel)
            # Refresh is read-only and must settle while the Dock stays alive.
            run.message(s.GET_CHILD(panel, 7605), 0xF5)
            taskbar_snapshot(run, panel)
            run.close(panel, via=route, close_id=7607)
            need(s.wait(proc.hProcess, 0) == 258 and s.IS_WINDOW(dock),
                 "taskbar_close_terminated_dock")
            result["taskbar_panels"].append(dict(open=nth, selection=selection, child=child,
                                                   snapshot=snapshot, close_route=route))
        need(result["taskbar_panels"][0]["child"]["pid"] != result["taskbar_panels"][1]["child"]["pid"],
             "taskbar_reopen_did_not_spawn_fresh_child")
    run.close(dock)
    run.finish()
    return result


def seed(profile, mode):
    profile.mkdir(parents=True, exist_ok=False)
    if mode == "clean":
        return
    fixtures = {
        "HarborDesk/synthetic-legacy-owned-data.bin": b"legacy-data\0\r\n\xff\x10keep-byte-identity",
        "roaming/HarborDesk/synthetic-preferences.json": b'{"version":1,"owned":"legacy","other":17}\r\n',
        "common/HarborDesk/synthetic-future-data.json": b'{"version":999,"future":["keep",34]}\n',
        WALLPAPER_RECORD: b'{"version":999,"future":"wallpaper-sentinel","opaque":[4,5]}\r\n',
    }
    if mode == "legacy":
        fixtures[ICON_RECORD] = b'{"version":1,"record":null}\n'
        fixtures[TASKBAR_RECORD] = b'{"version":1,"opaque":"preserve-unrecognized-old-shape"}\n'
    else:
        raw = b'{"version":999,"transaction":"future-owned-sentinel","unknown":{"nested":[1,2,3]}}\r\n'
        fixtures[ICON_RECORD] = raw
        fixtures[TASKBAR_RECORD] = raw
        fixtures["HarborDesk/Taskbar/preview-wal-v1.json"] = raw
        fixtures["HarborDesk/TaskbarPreview/future-v99/opaque.bin"] = b"future\0\xfe\n"
    for rel, raw in fixtures.items():
        path = profile / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(raw)


class Suite:
    def __init__(self, new, old, output, expected_new, expected_new_sha256=None,
                 expected_old_sha256=OLD_SHA256):
        self.new, self.old, self.output = new, old, output
        self.expected_new = expected_new
        self.receipt = dict(schema=1, started_at=now(), scope="real_entry_pair_owned_private_desktops",
                            expected_new=expected_new, expected_old=EXPECTED_OLD,
                            expected_new_sha256=(sha256_argument(expected_new_sha256)
                                                 if expected_new_sha256 is not None else None),
                            expected_old_sha256=sha256_argument(expected_old_sha256),
                            new_sha256=s.sha256(new), old_sha256=s.sha256(old),
                            system_mutation_buttons_invoked=0, global_input_used=False,
                            desktop_activation_requested=False, scenarios=[], passed=False)

    def case(self, name, operation):
        record = dict(name=name, started_at=now(), passed=False)
        self.receipt["scenarios"].append(record)
        try:
            operation(record)
            record["passed"] = True
        except Exception as error:
            record["reason"] = str(error) if isinstance(error, s.Failure) else type(error).__name__
            with (self.output / (name + ".failure.txt")).open("x", encoding="utf8") as stream:
                traceback.print_exc(file=stream)
        finally:
            record["finished_at"] = now()
            write_new(self.output / (name + ".json"), record)
            print(("PASS " if record["passed"] else "FAIL ") + name, flush=True)

    def identity(self, record):
        need(self.receipt["old_sha256"] == self.receipt["expected_old_sha256"],
             "expected_old_sha256_binding_failed")
        need(self.receipt["new_sha256"] != self.receipt["old_sha256"], "new_executable_is_old_baseline")
        if self.receipt["expected_new_sha256"] is not None:
            need(self.receipt["new_sha256"] == self.receipt["expected_new_sha256"],
                 "explicit_new_sha256_binding_failed")
        record["native"] = native = {}
        with Run(self.output / "cli", self.output / "cli-profile", native) as run:
            old, _ = run.cli(self.old, ["--version"])
            new, _ = run.cli(self.new, ["--version"])
            need(old == EXPECTED_OLD, "old_version_mismatch")
            need(new == self.expected_new, "new_version_mismatch")
            old_help, _ = run.cli(self.old, ["--help"])
            new_help, _ = run.cli(self.new, ["--help"])
            need("--taskbar" not in old_help and "--taskbar" in new_help,
                 "taskbar_cli_help_old_new_mismatch")
            need("--desktop-icons" in old_help and "--desktop-icons" in new_help,
                 "desktop_icons_cli_help_changed")
            record.update(actual_old=old, actual_new=new, old_help=old_help, new_help=new_help)
            run.finish()

    def roundtrip(self, mode, record):
        profile = self.output / (mode + "-profile")
        seed(profile, mode)
        stable = files(profile)
        # Real .33 generates a legacy preference through its own public CLI.
        if mode == "legacy":
            record["legacy_setup"] = setup = {}
            with Run(self.output / "legacy-setup", profile, setup) as run:
                run.cli(self.old, ["--theme", "light-blue"])
                run.finish()
            stable = files(profile)
            need("HarborDesk/Theme/dock-theme-v1.json" in stable,
                 "original33_theme_fixture_not_saved")
        record.update(seed_files=stable, visits=[])
        icons_reference = None
        old_menu_reference = None
        for index, (tag, exe) in enumerate((("old", self.old), ("new", self.new),
                                             ("old", self.old), ("new", self.new)), 1):
            step = dict(binary=tag, native={})
            record["visits"].append(step)
            with Run(self.output / (mode + "-%d-%s" % (index, tag)), profile, step["native"]) as run:
                details = visit(run, exe, old=tag == "old", index=index,
                                close_via="button" if index == 2 else "wm_close")
                step.update(details)
            if icons_reference is None:
                icons_reference = details["icons"]
                old_menu_reference = details["panel_menu"]
            need(details["icons"] == icons_reference, "175_native_manager_changed_from_original33")
            without176 = [r for r in details["panel_menu"] if r["id"] != 176]
            need(without176 == old_menu_reference, "panel_menu_other_than176_changed_from33")
            after = files(profile)
            diff = compare_files(stable, after)
            step["configuration_diff"] = diff
            need(not diff["changed"] and not diff["removed"], "old_or_future_data_changed")
            permitted = {"HarborDesk/DesktopIcons/desktop-icons.instance.lock"}
            need(set(diff["added"]) <= permitted, "unexpected_profile_files_created")
            step["protected_file_count"] = len(stable)
        record["final_files"] = files(profile)
        record["sequence"] = [33, 34, 33, 34]
        record["menu175_matches_original33"] = True
        record["legacy_and_unknown_data_preserved"] = True
        record["contract_failures"] = [dict(visit=step["sequence"], panel=panel["open"], **failure)
            for step in record["visits"] for panel in step.get("taskbar_panels", [])
            for failure in panel["snapshot"].get("contract_failures", [])]
        need(not record["contract_failures"], "taskbar_panel_contract_failures")

    def execute(self):
        start = time.monotonic()
        self.case("identity", self.identity)
        # A wrong version may implement real setters. Do not open its panels.
        if self.receipt["scenarios"][0]["passed"]:
            for mode in ("clean", "legacy", "future"):
                self.case(mode + "_33_34_33_34", lambda rec, mode=mode: self.roundtrip(mode, rec))
        self.receipt["binary_unchanged"] = (s.sha256(self.new) == self.receipt["new_sha256"]
                                               and s.sha256(self.old) == self.receipt["old_sha256"])
        cases = self.receipt["scenarios"]
        self.receipt.update(finished_at=now(), elapsed_seconds=round(time.monotonic() - start, 3),
                            total=len(cases), passed_count=sum(c["passed"] for c in cases),
                            failed_count=sum(not c["passed"] for c in cases))
        self.receipt["passed"] = (len(cases) == 4 and all(c["passed"] for c in cases)
                                   and self.receipt["binary_unchanged"])
        write_new(self.output / "receipt.json", self.receipt)
        write_new(self.output / "public-receipt.json", public_receipt(self.receipt))
        return self.receipt


def sha256_argument(value):
    if not re.fullmatch(r"[a-fA-F0-9]{64}", value):
        raise argparse.ArgumentTypeError("expected_sha256_format_invalid: requires exactly 64 hex digits")
    return value.lower()


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new", type=Path)
    parser.add_argument("old", type=Path)
    parser.add_argument("new_output", type=Path)
    parser.add_argument("--expected-new", default=EXPECTED_NEW)
    parser.add_argument("--expected-new-sha256", type=sha256_argument)
    parser.add_argument("--expected-old-sha256", type=sha256_argument, default=OLD_SHA256)
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(argv)
    need(sys.flags.optimize == 0, "python_optimization_forbidden")
    new, old = args.new.resolve(strict=True), args.old.resolve(strict=True)
    output = args.new_output.resolve()
    need(not output.exists() and output.parent.is_dir(), "output_must_be_new_with_existing_parent")
    output.mkdir(exist_ok=False)
    write_new(output / "inputs.private.json", dict(new=str(new), old=str(old), output=str(output)))
    value = Suite(new, old, output, args.expected_new, args.expected_new_sha256,
                  args.expected_old_sha256).execute()
    print(json.dumps({k: value[k] for k in ("passed", "total", "passed_count", "failed_count",
                                           "elapsed_seconds", "expected_new_sha256", "new_sha256",
                                           "expected_old_sha256", "old_sha256")}, indent=2))
    return 0 if value["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
