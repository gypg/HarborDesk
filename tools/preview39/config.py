"""Pinned cumulative preview39 product and preview38 rollback identities."""
import hashlib
import json
from pathlib import Path

VERSION = "0.6.0-preview.39"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.38"
OLD_SHA = "09994adf908f78a2fe9c97e4d1de5609b04228c3dc17131aa32fd08a3a3f8135"
CALENDAR_CHECK = "PASS calendar rules and hidden native controls"
CAPTURE_CHECK = "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"
COUNTDOWN_CHECK = "PASS countdown-days rules, storage and hidden native controls"
TASKBAR_CHECK = "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"
ORGANIZER_CHECK = ("图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, "
                   "crash_cases: 3, native_cases: 10, foreground_preserved: true, "
                   "input_desktop_preserved: true, fixture_bytes_preserved: true }")
ORGANIZER_MODEL = "图标收纳纯模型契约通过：19 项"
CLASS = "HarborDockIconCollections39"
CONTROL_IDS = tuple(range(100, 108)) + (220, 221, 222, 223, 224, 227, 228, 231, 232)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
