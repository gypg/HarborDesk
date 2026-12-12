""".40 累计发布工具的固定身份与公共契约。"""
import hashlib
import json
from pathlib import Path
import stat

VERSION = "0.6.0-preview.40"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.39"
NEW_SHA = "160abbceea575340a63da255f7de21e47611d90c2bc9bf9fef0efea460c57d12"
OLD_SHA = "129ebbeb40eeff8e2cb7e563cac2d9dcbb49f46e95ff2d32b4334fe06d40baad"
SOURCE_TREE = "d01bc7e2c10d2ef8757ceeea3ecb790ffc2b16f7d50491dea9ec899864b0a255"
SOURCE_FILES = 936
CLASS = "HarborDesk.ClockWidget.v4"
OLD_CLASS = "HarborDesk.ClockWidget.v4"
CONTROL_IDS = (2001, 1, 2003, 2004, 2005, *range(5200, 5210), *range(5300, 5308))
BASE_CONTROL_IDS = (2001, 1, 2003, 2004, 2005)
CLOCK_CHECK = "PASS clock rules, native controls and in-window expiry"
CALENDAR_CHECK = "PASS calendar rules and hidden native controls"
CAPTURE_CHECK = "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"
COUNTDOWN_CHECK = "PASS countdown-days rules, storage and hidden native controls"
TASKBAR_CHECK = "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"
ORGANIZER_CHECK = ("图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, "
                   "crash_cases: 3, native_cases: 10, foreground_preserved: true, "
                   "input_desktop_preserved: true, fixture_bytes_preserved: true }")
CHECKS = {"ClockCheck": CLOCK_CHECK, "CalendarCheck": CALENDAR_CHECK, "CaptureCheck": CAPTURE_CHECK,
          "CountdownCheck": COUNTDOWN_CHECK, "OrganizerCheck": ORGANIZER_CHECK, "TaskbarCheck": TASKBAR_CHECK}
COMMANDS = {"Start-40.cmd": "", "Rollback-39.cmd": "",
            "Clock-40.cmd": "Clock", "Clock-Check-40.cmd": "ClockCheck",
            "Calendar-40.cmd": "Calendar", "Calendar-Check-40.cmd": "CalendarCheck",
            "Capture-40.cmd": "Capture", "Capture-Check-40.cmd": "CaptureCheck",
            "Countdown-40.cmd": "Countdown", "Countdown-Check-40.cmd": "CountdownCheck",
            "Organizer-40.cmd": "Organizer", "Organizer-Check-40.cmd": "OrganizerCheck",
            "Taskbar-40.cmd": "Taskbar", "Check-40.cmd": "TaskbarCheck"}


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def inventory(root):
    result = {}
    for path in Path(root).rglob("*"):
        meta = path.lstat()
        need(not path.is_symlink() and not getattr(meta, "st_file_attributes", 0) & 0x400,
             "源码含链接：" + str(path))
        if stat.S_ISREG(meta.st_mode):
            result[path.relative_to(root).as_posix()] = sha(path)
    return result


def tree_digest(files):
    return digest(json.dumps(sorted(files.items()), ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def product_identity(product, old):
    proof = json.loads((product / "verified.json").read_bytes())
    need(proof["passed"] and proof["version"] == VERSION_TEXT and proof["files"] == SOURCE_FILES
         and proof["tree"] == SOURCE_TREE and sha(product / "HarborDock.exe") == proof["exe_sha256"] == NEW_SHA
         and sha(old) == OLD_SHA, "累计产品或回退身份不符")
    return proof
