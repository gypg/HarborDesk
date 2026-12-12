"""Stable preview37 publication identities and native contracts."""
import hashlib
import json
from pathlib import Path

VERSION = "0.6.0-preview.37"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.36"
OLD_SHA = "d907d95489c1421baceb2ef6e66ac04f7128bd8db866ab68e413f3d789944317"
CLASS = "HarborDesk.CapturePanel.v1"
OLD_IDS = tuple(range(6500, 6515))
NEW_IDS = tuple(range(6500, 6524))
CAPTURE_CHECK = "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"
COUNTDOWN_CHECK = "PASS countdown-days rules, storage and hidden native controls"
TASKBAR_CHECK = "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
