""".42 发布载体固定身份；输入只认冻结 product42-1 / product41-1。"""
import hashlib
import json
from pathlib import Path
import stat

VERSION = "0.6.0-preview.42"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.41"
NEW_SHA = "0b7ffe231346c0ba8bef7ef1d105eced436de300498da4eaeeb1e2f0b16f22eb"
OLD_SHA = "e3662f2de7ea199716593f3ffe6983c9f4bb158e3aa7643e8f1aa71f487833f0"
SOURCE_TREE = "9f838b086313ea895d6873c4908a801f24642c83850f7bbc72adee3e4f28d8ff"
OLD_TREE = "6ee6f99412635acf1b4942f47c067e7fb2855f455f96dadbd87db09da14772f3"
SOURCE_FILES = 964
OLD_FILES = 943
CLASS = "HarborDesk.ClockWidget.v4"
CONTROL_IDS = (2001, 1, 2003, 2004, 2005, *range(5200, 5210), *range(5300, 5308))
BASE_CONTROL_IDS = (2001, 1, 2003, 2004, 2005)
CONSUMERS = {
    "calendar": dict(kind="Calendar", cls="HarborDesk.Calendar.v1", flag="--calendar", menu=154,
                     label="日历", controls=(*range(0x1101,0x110d), *range(0x1110,0x1119),
                                             *range(0x1120,0x1127), *range(0x1200,0x122a)), profiles=8),
    "countdown": dict(kind="CountdownDays", cls="HarborDesk.CountdownDays.v1", flag="--countdown-days",
                      menu=155, label="倒数日", controls=tuple(range(4800,4817)), profiles=1),
}
MATERIAL_FIRST, RESET, HOST_SHUTDOWN = 0x6000, 0x6013, 0x8042
MATERIALS = ("liquid-glass", "frosted-glass", "solid", "none")
CLOCK_CHECK = "PASS clock rules, native controls and in-window expiry"
STYLE_LINES = (
    "calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed",
    "countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed",
    "PASS widget-style42 native matrices and lifecycle",
)
CHECKS = {
    "ClockCheck": CLOCK_CHECK,
    "CalendarCheck": "PASS calendar rules and hidden native controls",
    "CaptureCheck": "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save",
    "CountdownCheck": "PASS countdown-days rules, storage and hidden native controls",
    "OrganizerCheck": "图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }",
    "TaskbarCheck": "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters",
    "PerformanceCheck": "PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume",
    "WidgetStyleCheck": "\n".join(STYLE_LINES),
}
OLD_CHECKS = {key:value for key,value in CHECKS.items() if key != "WidgetStyleCheck"}
COMMANDS = {"Start-42.cmd":"", "Rollback-41.cmd":"",
    "Clock-42.cmd":"Clock", "Clock-Check-42.cmd":"ClockCheck",
    "Calendar-42.cmd":"Calendar", "Calendar-Check-42.cmd":"CalendarCheck",
    "Capture-42.cmd":"Capture", "Capture-Check-42.cmd":"CaptureCheck",
    "Countdown-42.cmd":"Countdown", "Countdown-Check-42.cmd":"CountdownCheck",
    "Organizer-42.cmd":"Organizer", "Organizer-Check-42.cmd":"OrganizerCheck",
    "Taskbar-42.cmd":"Taskbar", "Check-42.cmd":"TaskbarCheck",
    "Performance-42.cmd":"Performance", "Performance-Check-42.cmd":"PerformanceCheck",
    "Widget-Style-Check-42.cmd":"WidgetStyleCheck"}
TRIAL_MEMBERS = 28


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream,"sha256").hexdigest()


def write_json(path, value):
    with Path(path).open("x",encoding="utf8",newline="\n") as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2)
        stream.write("\n")


def inventory(root):
    result = {}
    for p in Path(root).rglob("*"):
        meta = p.lstat()
        need(not p.is_symlink() and not getattr(meta,"st_file_attributes",0)&0x400,"源码含链接："+str(p))
        if stat.S_ISREG(meta.st_mode):
            result[p.relative_to(root).as_posix()] = sha(p)
    return result


def tree_digest(files):
    return digest(json.dumps(sorted(files.items()),ensure_ascii=False,separators=(",",":")).encode("utf8"))


def product_identity(product, old):
    proof = json.loads((product/"verified.json").read_bytes())
    base = json.loads((old.parent/"verified.json").read_bytes())
    for root, receipt, version, files, tree, executable in (
        (product,proof,VERSION_TEXT,SOURCE_FILES,SOURCE_TREE,NEW_SHA),
        (old.parent,base,BASE_VERSION,OLD_FILES,OLD_TREE,OLD_SHA)):
        need(receipt["passed"] and receipt["version"]==version and receipt["files"]==files
             and receipt["tree"]==tree and sha(root/"HarborDock.exe")==receipt["exe_sha256"]==executable,
             "累计产品或回退身份不符")
        rows=inventory(root/"source")
        need(len(rows)==files and tree_digest(rows)==tree,"冻结源身份不符")
    return proof
