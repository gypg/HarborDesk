"""Pinned cumulative performance41 delivery and preview40 rollback identities."""
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
Q = Path(r"F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3")
VERSION = "0.6.0-preview.41"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.40"
NEW_SHA = "e3662f2de7ea199716593f3ffe6983c9f4bb158e3aa7643e8f1aa71f487833f0"
OLD_SHA = "160abbceea575340a63da255f7de21e47611d90c2bc9bf9fef0efea460c57d12"
TREE = "6ee6f99412635acf1b4942f47c067e7fb2855f455f96dadbd87db09da14772f3"
CLASS = "HarborDesk.PerformancePanel.v1"
CONTROL_IDS = tuple(range(4101, 4111))
OLD_CONTROL_IDS = tuple(range(4101, 4105))
CHECKS = {
    "Clock": ("--clock-check", "PASS clock rules, native controls and in-window expiry"),
    "Performance": ("--performance-check", "PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume"),
    "Calendar": ("--calendar-check", "PASS calendar rules and hidden native controls"),
    "Capture": ("--capture-check", "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"),
    "Countdown": ("--countdown-days-check", "PASS countdown-days rules, storage and hidden native controls"),
    "Taskbar": ("--taskbar-check", "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"),
    "Organizer": ("--icon-collections-check", "图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }"),
}
OLD_PERFORMANCE_CHECK = "PASS hidden performance panel: system CPU and physical memory, pause and resume sampling"
ROUTES = {"Clock": "--clock", "Performance": "--performance", "Calendar": "--calendar", "Capture": "--capture", "Countdown": "--countdown-days", "Taskbar": "--taskbar", "Organizer": "--icon-collections"}


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def inventory(root):
    result = {}
    for path in sorted(Path(root).rglob("*")):
        need(not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400, "source_reparse_point")
        if path.is_file():
            result[path.relative_to(root).as_posix()] = sha(path)
    return result


def tree_digest(files):
    return digest(json.dumps(sorted(files.items()), ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


def expected_check(name, version):
    return OLD_PERFORMANCE_CHECK if name == "Performance" and str(version) == "40" else CHECKS[name][1]
