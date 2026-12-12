"""五组真实 .39→.40→.39→.40：原生菜单、独立实例、记录保护与自然退出。"""
import argparse
import json
from pathlib import Path
import time
import traceback

from config import (BASE_CONTROL_IDS, BASE_VERSION, CLASS, CLOCK_CHECK, NEW_SHA, OLD_SHA,
                    VERSION_TEXT, product_identity, sha, write_json)
from owned_controls import (Run, s, need, observe, windows, menu_snapshot, set_text, click,
                            close_clock, close_system, pause_all, until, process_identity)

SCENARIOS = ("empty", "legacy", "future", "corrupt", "appearance-instances")


def fingerprint(path):
    return dict(bytes=path.stat().st_size, sha256=sha(path))


def clock_root(profile):
    return profile / "HarborDesk/Clock"


def profile_defaults():
    return dict(position=None, scale=100, color=0xffffff, alpha=255, custom_color=False,
                locked=False, material="liquid", legacy_size=False, show_date=True,
                hour24=True, text_shadow=False, font="", clock_size=48)


def seed(profile, kind):
    need(kind in SCENARIOS, "未知时钟场景")
    root = clock_root(profile)
    files = {profile / "Lume/user-sentinel.bin": b"Lume owned sentinel\x00\xff\n",
             profile / "roaming/GlassBoard/user-sentinel.txt": "原用户记录保持\n".encode("utf8"),
             profile / "home/Desktop/user-sentinel.txt": b"owned simulated user desktop sentinel\n",
             root / "unrelated-sentinel.bin": b"owned unrelated clock-side bytes\x00\xff\n"}
    if kind == "legacy":
        files[root / "clock-v1.json"] = (json.dumps(dict(version=1,
            timer=dict(phase="paused", remaining_ms=90125), last_seconds=95.0, position=[80, 80])) + "\n").encode()
        files[profile / "HarborDesk/WidgetLayout/clock-v1.json"] = b'{"version":1,"prefs":{"locked":true,"scale":125}}\n'
    if kind in ("future", "corrupt"):
        timer = dict(version=99, timer=dict(phase="idle"), last_seconds=300.0, position=None)
        appearance = dict(version=99, style=dict(family="lume", slot=0),
                          lume=[profile_defaults() for _ in range(12)],
                          glass_board=[profile_defaults() for _ in range(13)])
        registry = dict(version=99, slots=[dict(generation=0, life="active" if i == 0 else "closed") for i in range(16)])
        for name, value in (("clock-v1.json", timer), ("clock-appearance-v1.json", appearance),
                            ("clock-instances-v1.json", registry)):
            files[root / name] = (json.dumps(value) + "\n").encode() if kind == "future" else b'{owned corrupt clock40\x00\xff\n'
    for path, data in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(data)
    return {str(path): fingerprint(path) for path in files}


def new_state(profile):
    root = clock_root(profile)
    return {p.relative_to(root).as_posix(): fingerprint(p) for p in root.rglob("*") if p.is_file()
            and (p.name in ("clock-appearance-v1.json", "clock-instances-v1.json")
                 or "instances" in p.relative_to(root).parts)}


def apply_appearance(run, hwnd):
    run.message(hwnd, 0x111, 5110)
    run.message(s.GET_CHILD(hwnd, 5200), 0x14E, 8)  # 130%
    run.message(s.GET_CHILD(hwnd, 5201), 0x14E, 2)  # Frosted
    for ident, value in ((5202, "#39A5FF"), (5203, "173"), (5208, "Consolas"), (5209, "52")):
        set_text(run, hwnd, ident, value)
    click(run, hwnd, 5204)
    run.message(hwnd, 0x111, 5150)
    for ident, value in ((5205, "80"), (5206, "80")):
        set_text(run, hwnd, ident, value)
    click(run, hwnd, 5207)
    set_text(run, hwnd, 2001, "123.25")
    click(run, hwnd, 1)
    click(run, hwnd, 2003)


def assert_appearance(profile):
    value = json.loads((clock_root(profile) / "clock-appearance-v1.json").read_bytes())
    p = value["lume"][10]
    need(value["style"] == dict(family="lume", slot=10) and p["scale"] == 130
         and p["material"] == "frosted" and p["color"] == 0x39a5ff and p["alpha"] == 173
         and p["font"] == "Consolas" and p["clock_size"] == 52 and p["locked"]
         and p["position"] == [80, 80], "真实外观持久化不符")
    return value


def visit(run, exe, version, profile, kind, second):
    dock_process, dock = run.dock(exe)
    _, menu = run.menu(dock)
    for ident, label in ((153, "时钟与倒计时"), (154, "日历"), (177, "图标收纳 · 指定目录")):
        need([row for row in menu if row["id"] == ident] == [dict(id=ident, label=label, disabled=False)],
             "累计Dock入口改变")
    chosen = run.choose(dock, 153)
    if version == 40 and kind == "appearance-instances" and second:
        handles = until(lambda: (items if len(items := run.desk.windows(CLASS, visible_only=True)) == 2 else None),
                        "两实例未跨进程恢复", 30)
        hwnd = handles[0]
    else:
        hwnd = run.window(CLASS, timeout=30)
    record = run.adopt(hwnd, exe, dock_process.pid, "--clock")
    pid = record["pid"]
    record.update(process_identity(run.records[pid][0]))
    if version == 40 and kind == "appearance-instances" and second:
        windows(run, pid, 2)
    result = dict(version=version, second_visit=second, menu=chosen, clock_process=pid)
    if version == 39:
        result["controls"] = run.controls(hwnd, BASE_CONTROL_IDS)
        close_clock(run, hwnd, "system_close" if second else "wm_close", last=True)
    else:
        result["controls"] = observe(run, hwnd)
        result["menus"] = menu_snapshot(run, hwnd)
        if kind in ("future", "corrupt"):
            need(not result["controls"]["controls"]["1"]["enabled"]
                 and not result["controls"]["controls"]["5204"]["enabled"], "无效记录未进入只读")
            need(all(row["disabled"] for row in result["menus"][2] if row["id"] in (5152, 5153)),
                 "无效实例目录仍允许创建或暂停")
        if kind == "appearance-instances":
            if not second:
                apply_appearance(run, hwnd)
                assert_appearance(profile)
                run.message(hwnd, 0x111, 5152)
                handles = windows(run, pid, 2)
                child = next(h for h in handles if h != hwnd)
                result["second_controls"] = observe(run, child)
                run.message(child, 0x111, 5129)
                close_clock(run, child, "wm_close", last=False)
                need(s.IS_WINDOW(hwnd), "关闭附加时钟影响首钟")
                run.message(hwnd, 0x111, 5152)
                handles = windows(run, pid, 2)
                registry = json.loads((clock_root(profile) / "clock-instances-v1.json").read_bytes())
                need(registry["slots"][1]["generation"] == 2, "关闭后未使用新代次")
                pause_all(run, hwnd)
                saved = json.loads((clock_root(profile) / "clock-instances-v1.json").read_bytes())
                need([v["life"] for v in saved["slots"][:2]] == ["paused", "paused"], "整组暂停未持久化")
                result["closed_child_preserved_primary"] = True
                result["paused_two_instances"] = True
            else:
                handles = windows(run, pid, 2)
                first = next(h for h in handles if run.text(s.GET_CHILD(h, 5208)) == "Consolas")
                child = next(h for h in handles if h != first)
                assert_appearance(profile)
                need(run.text(s.GET_CHILD(first, 5202)) == "#39A5FF"
                     and run.text(s.GET_CHILD(first, 5203)) == "173"
                     and run.text(s.GET_CHILD(first, 5209)) == "52", "重启编辑器外观读回不符")
                need(bool(s.ENABLED(s.GET_CHILD(first, 2004))), "暂停倒计时未恢复")
                close_clock(run, first, "wm_close", last=False)
                need(s.IS_WINDOW(child), "关闭首钟误关附加时钟")
                close_clock(run, child, "system_close", last=True)
                result["restarted_instances"] = 2
                result["closed_primary_preserved_child"] = True
        else:
            close_clock(run, hwnd, "system_close" if second else "wm_close", last=True)
        if kind == "legacy":
            value = json.loads((clock_root(profile) / "clock-appearance-v1.json").read_bytes())
            need(value["lume"][0]["locked"] and value["lume"][0]["scale"] == 130,
                 "旧布局125%未按26档迁移到130%")
    need(s.wait(dock_process.hProcess, 0) == 258 and s.IS_WINDOW(dock), "时钟关闭结束了Dock")
    if second:
        close_system(run, dock)
    else:
        run.close(dock)
    return result


def execute(product, old, out):
    product_identity(product, old)
    need(not out.exists() and out.parent.is_dir(), "配对输出必须是新目录")
    out.mkdir()
    started = time.monotonic()
    raw = dict(schema=1, passed=False, scenarios=[])
    try:
        identity = raw["identity"] = {}
        with Run(out / "identity", out / "identity-profile", identity) as run:
            for exe, expected in ((old, BASE_VERSION), (product / "HarborDock.exe", VERSION_TEXT)):
                need(run.cli(exe, ["--version"]) == [expected, ""], "配对版本不符")
                need(run.capture(exe, ["--clock-check"], timeout=120) == [CLOCK_CHECK, ""], "真实时钟自检不符")
            run.finish()
        for kind in SCENARIOS:
            case = dict(name=kind, visits=[], native={})
            raw["scenarios"].append(case)
            profile = out / (kind + "-profile")
            protected = seed(profile, kind)
            with Run(out / kind, profile, case["native"]) as run:
                previous = None
                for index, (exe, version) in enumerate(((old, 39), (product / "HarborDock.exe", 40),
                                                       (old, 39), (product / "HarborDock.exe", 40))):
                    case["visits"].append(visit(run, exe, version, profile, kind, index >= 2))
                    need(all(fingerprint(Path(name)) == value for name, value in protected.items()),
                         "配对更改了用户哨兵或受保护输入")
                    if version == 39 and previous is not None:
                        need(new_state(profile) == previous, "旧版更改了新增外观或实例记录")
                    if version == 40:
                        previous = new_state(profile)
                run.finish()
            case.update(passed=True, protected_files=len(protected), new_records_preserved_by_old=True,
                        new_record_files=len(previous))
            print("完成配对场景：" + kind, flush=True)
        raw["passed"] = True
    except Exception as error:
        raw["error_type"] = type(error).__name__
        raw["error"] = str(error)
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf8")
    raw["elapsed_seconds"] = round(time.monotonic() - started, 3)
    write_json(out / "receipt.json", raw)
    sessions = [raw.get("identity", {})] + [row["native"] for row in raw["scenarios"]]
    processes = [row for session in sessions for row in session.get("processes", [])]
    result = dict(schema=1, kind="preview40_39_clock_native_pair", passed=False, sequence=[39, 40, 39, 40],
                  completed_roundtrips=sum(row.get("passed", False) for row in raw["scenarios"]),
                  profiles=[row["name"] for row in raw["scenarios"] if row.get("passed")],
                  lifecycle=dict(total_processes=len(processes), natural_exit0=sum(bool(row.get("natural_exit"))
                    and row.get("exit_code") == 0 for row in processes),
                    forced_cleanup_sessions=sum(session.get("forced_cleanup", False) for session in sessions)),
                  protected_files=sum(row.get("protected_files", 0) for row in raw["scenarios"]),
                  input_desktop_unchanged=all(session.get("input_desktop_unchanged") for session in sessions),
                  foreground_unchanged_observed=all(session.get("foreground_unchanged_observed") for session in sessions),
                  jobs_empty=all(session.get("job_empty") for session in sessions),
                  new_records_preserved_by_old=all(row.get("new_records_preserved_by_old") for row in raw["scenarios"]),
                  binary_preserved=sha(product / "HarborDock.exe") == NEW_SHA and sha(old) == OLD_SHA,
                  global_input_used=False, elapsed_seconds=raw["elapsed_seconds"], raw_receipt_sha256=sha(out / "receipt.json"))
    result["passed"] = bool(raw["passed"] and result["completed_roundtrips"] == 5
        and result["lifecycle"]["total_processes"] == result["lifecycle"]["natural_exit0"] == 44
        and result["lifecycle"]["forced_cleanup_sessions"] == 0 and result["jobs_empty"]
        and result["input_desktop_unchanged"] and result["binary_preserved"])
    write_json(out / "public-receipt.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "old39", "out"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if execute(args.product.resolve(strict=True), args.old39.resolve(strict=True), args.out.resolve()) else 1)
