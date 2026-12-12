"""Pinned .45 / .44 release-carrier identities and source verification."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import stat

HERE = Path(__file__).resolve().parent
QA_ROOT = Path(json.loads((HERE / "identity.json").read_bytes())["product"]).parent
WORKSPACE = QA_ROOT.parents[2]
PRODUCT = QA_ROOT / "product45-2"
ROLLBACK = QA_ROOT / "product44-3"

VERSION = "0.6.0-preview.45"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.44"
SOURCE_FILES = 1024
SOURCE_TREE = "4048818a71e44ac3f4414b5df693d621981c474bdbd0ea7711dcaaf1fdc97564"
MANIFEST_SHA = "98dd5a8464ea7c6ea14c28a46acd8ba6a8b246f00cf868e24c92631c9ca1b330"
NEW_EXE_SHA = "d0ab67083b212e21613e0e902acdffccd655696848eb9dfd61c98eec2d31ccc1"
NEW_VERIFIED_SHA = "fd166c7aa18c2e6f83e15808945afd96ae3da6159d7d6ea8f542017046dfb03e"
BASE_FILES = 1011
BASE_TREE = "9c986459bef09cedd40f5706ec8fb8a41cbc4650aedb9f253cfc74239d753cdd"
BASE_MANIFEST_SHA = "9d4b5ccf7e2c03f3adb4bb85b2fd3240fe56f86857c0bf36eb6e8e105d17756c"
OLD_EXE_SHA = "d2bc19c8c6b8317ed8af61b144eee5ddc96f924e9228fc907056d651164c4b46"
BASE_VERIFIED_SHA = "76f1fc44c9473813f6e89b69f24b5c676f5a4bfd9e7f0feabec0ea5c610094a1"

NEW_CLASS = "HarborDockOrganizer45"
OLD_CLASS = "HarborDockIconCollections39"
DOCK_CLASS = "HarborDesk.IndependentDock.Interactive"
LEGACY_MENU_ID = 177
NEW_MENU_ID = 179

TRIAL_NAME = "HarborDock-preview45-44-trial-1.zip"
SOURCE_NAME = "HarborDock-preview45-development-source-1.zip"
TOOLS_NAME = "HarborDock-preview45-delivery-tools-1.zip"
TRIAL_MEMBERS = 21
COMMANDS = {
    "Start-45.cmd": ("45", "Windowed"),
    "Rollback-44.cmd": ("44", "Windowed"),
    "Legacy-44.cmd": ("44", "Legacy"),
    "Legacy-45.cmd": ("45", "Legacy"),
    "Desktop-45.cmd": ("45", "Desktop"),
    "Version-44.cmd": ("44", "VersionOnly"),
    "Version-45.cmd": ("45", "VersionOnly"),
    "Organizer-Check-44.cmd": ("44", "ModelCheck"),
    "Organizer-Check-45.cmd": ("45", "ModelCheck"),
    "Restart-Check-45.cmd": ("45", "RestartCheck"),
}
CHECKS = {
    "44": BASE_VERSION,
    "45": VERSION_TEXT,
    "ModelCheck": "图标收纳纯模型契约通过：19 项",
    "RestartCheck": "PASS preview45 separate-process restart and preserved bytes",
}
OPEN_MODES = {"Windowed", "Legacy", "Desktop"}
IDENTITY_PATH = HERE / "identity.json"


def need(value: bool, message: str) -> None:
    if not value:
        raise ValueError(message)


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha(path: Path | str) -> str:
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path: Path | str, value: object) -> None:
    with Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def inventory(root: Path | str) -> dict[str, str]:
    root = Path(root)
    rows: dict[str, str] = {}
    for path in root.rglob("*"):
        meta = path.lstat()
        need(not path.is_symlink() and not getattr(meta, "st_file_attributes", 0) & 0x400,
             "source contains a reparse point: " + str(path))
        if stat.S_ISREG(meta.st_mode):
            rows[path.relative_to(root).as_posix()] = sha(path)
    return rows


def tree_digest(rows: dict[str, str]) -> str:
    encoded = json.dumps(sorted(rows.items()), ensure_ascii=False,
                          separators=(",", ":")).encode("utf-8")
    return digest(encoded)


def verify_product(product: Path | str, rollback: Path | str) -> dict:
    product = Path(product).resolve(strict=True)
    rollback = Path(rollback).resolve(strict=True)
    need(product == PRODUCT.resolve(strict=True) and product.name == "product45-2",
         "release input must be the pinned product45-2")
    need(rollback == ROLLBACK.resolve(strict=True) and rollback.name == "product44-3",
         "rollback input must be the pinned product44-3")

    current = json.loads((product / "verified.json").read_bytes())
    previous = json.loads((rollback / "verified.json").read_bytes())
    need(sha(product / "verified.json") == NEW_VERIFIED_SHA, "product45-2 verified receipt hash changed")
    need(sha(rollback / "verified.json") == BASE_VERIFIED_SHA, "product44-3 verified receipt hash changed")

    expected = (
        (product, current, VERSION_TEXT, SOURCE_FILES, SOURCE_TREE, MANIFEST_SHA, NEW_EXE_SHA),
        (rollback, previous, BASE_VERSION, BASE_FILES, BASE_TREE, BASE_MANIFEST_SHA, OLD_EXE_SHA),
    )
    receipt_index = []
    for root, proof, version, count, tree, manifest, exe_hash in expected:
        need(proof.get("passed") is True and proof.get("version") == version,
             f"{root.name} is not the pinned passing product")
        need(proof.get("files") == count and proof.get("tree") == tree,
             f"{root.name} source count/tree changed")
        need(proof.get("manifest_sha256") == manifest, f"{root.name} manifest identity changed")
        need(proof.get("exe_sha256") == exe_hash and sha(root / "HarborDock.exe") == exe_hash,
             f"{root.name} HarborDock.exe identity changed")
        source_json = json.loads((root / "source.json").read_bytes())
        need(source_json.get("files") == count and source_json.get("tree") == tree
             and source_json.get("manifest_sha256") == manifest,
             f"{root.name} source.json identity changed")
        rows = inventory(root / "source")
        need(len(rows) == count and tree_digest(rows) == tree,
             f"{root.name} frozen source inventory/tree mismatch")
        stages = proof.get("stages") or {}
        need(len(stages) == (23 if version == VERSION_TEXT else 21),
             f"{root.name} cumulative stage count mismatch")
        for name, stage in stages.items():
            need(stage.get("passed") is True, f"{root.name} stage is not passed: {name}")
            receipt = root / stage["receipt"]
            need(receipt.is_file(), f"{root.name} stage receipt missing: {name}")
            actual_sha = sha(receipt)
            expected_sha = stage.get("receipt_sha256")
            if expected_sha:
                need(actual_sha == expected_sha, f"{root.name} stage receipt hash mismatch: {name}")
            receipt_index.append({"product": root.name, "stage": name,
                                  "path": stage["receipt"].replace("\\", "/"),
                                  "sha256": actual_sha, "passed": True,
                                  "natural_exit": stage.get("natural_exit"),
                                  "input_desktop_unchanged": stage.get("input_desktop_unchanged")})
    need(current.get("base_version") == "0.6.0-preview.44", "product45-2 base version changed")
    need(current.get("release_qualification") is False,
         "frozen product release qualification must remain false")
    current["rollback44"] = previous
    current["receipt_index"] = receipt_index
    return current


def product_identity(product: Path | str, rollback: Path | str) -> dict:
    identity = json.loads(IDENTITY_PATH.read_bytes())
    need(identity.get("schema") == 1 and identity.get("kind") == "preview45_delivery_input_identity",
         "delivery identity receipt is missing or has an unsupported schema")
    need(Path(identity["product"]).resolve() == PRODUCT.resolve()
         and Path(identity["rollback"]).resolve() == ROLLBACK.resolve(),
         "delivery identity receipt is bound to different products")
    need(identity.get("product_verified_sha256") == NEW_VERIFIED_SHA
         and identity.get("rollback_verified_sha256") == BASE_VERIFIED_SHA,
         "delivery identity receipt hashes do not match the pinned inputs")
    proof = verify_product(product, rollback)
    need(identity.get("product_tree") == proof["tree"] == SOURCE_TREE
         and identity.get("rollback_tree") == proof["rollback44"]["tree"] == BASE_TREE,
         "delivery identity source trees do not match the pinned receipts")
    return proof
