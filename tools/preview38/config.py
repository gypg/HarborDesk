"""Stable preview38 cumulative calendar product identities."""
import hashlib
import json
from pathlib import Path

VERSION = "0.6.0-preview.38"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.37"
OLD_SHA = "31ebd6bde2d611679204040232a977817a3e30a95879b7bc1ddb80869990940a"
CALENDAR_CHECK = "PASS calendar rules and hidden native controls"
CAPTURE_CHECK = "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"
COUNTDOWN_CHECK = "PASS countdown-days rules, storage and hidden native controls"
TASKBAR_CHECK = "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"
CLASS = "HarborDesk.Calendar.v1"
BASE_IDS = tuple(range(0x1101, 0x110a)) + tuple(range(0x1120, 0x1127)) + tuple(range(0x1200, 0x122a))
NEW_IDS = tuple(range(0x1101, 0x110d)) + tuple(range(0x1110, 0x1119)) + tuple(range(0x1120, 0x1127)) + tuple(range(0x1200, 0x122a))


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
