"""Qualify the sealed preview.6 and preview.8 portable ZIPs against one initially empty profile."""

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import tempfile
import zipfile
from ctypes import byref
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from p1_window_smoke import getpid, verify
from upgrade_pins import PIN_FILE, PinFixture

DOCK = "HarborDesk.IndependentDock.Interactive"
# .6: published GitHub asset digest; .8: SHA256SUMS for the sealed Win10 candidate. Reject substitutions.
ZIPS = {
    "0.6.0-preview.6": "53aadf6530bf4e8d87f358fbeb866c7fee6c42ece3f28b146aebf262b5b91f64",
    "0.6.0-preview.8": "983adfadca9f11d255abf504f4e2f170b1334f8432c02f03336a6aec667cacfd",
}
FILES = {
    "pins": PIN_FILE,
    "edge": Path("HarborDesk/InteractiveDock/dock-layout-v2.json"),
    "weather": Path("HarborDesk/weather-selection.json"),
    "clock": Path("HarborDesk/Clock/clock-v1.json"),
}


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def unpack(archive, dest, version):
    # Parse/extract only these two known archives, after hashing the same open handle.
    with archive.open("rb") as f:
        actual = hashlib.file_digest(f, "sha256").hexdigest()
        if actual != ZIPS[version]:
            raise ValueError(
                f"{version}: portable ZIP SHA-256 mismatch; refusing to run it"
            )
        f.seek(0)
        with zipfile.ZipFile(f) as z:
            record = json.loads(z.read("docs/verification.json"))
            z.extractall(dest)
    exe = dest / "HarborDock.exe"
    binary = digest(exe)
    assert record["binary_sha256"] == binary
    observed = subprocess.run(
        [exe, "--version"],
        capture_output=True,
        encoding="utf-8",
        check=True,
        timeout=10,
    )
    assert observed.stdout.strip() == record["version"] == f"HarborDesk Dock {version}"
    return exe, {"version": version, "zip_sha256": actual, "exe_sha256": binary}


def snapshot(local):
    return {
        key: digest(local / rel)
        for key, rel in FILES.items()
        if (local / rel).is_file()
    }


def check_snapshot(found, expected, when):
    if found != expected:
        raise AssertionError(
            f"{when}: unexpected profile change: {found} != {expected}"
        )


def clock_identity(local):
    info = (local / FILES["clock"]).stat()
    assert info.st_ino, "test requires a filesystem that exposes Windows file IDs"
    return info.st_ino, info.st_mtime_ns


def exercise(old, new, profile, pins, edge, panels):
    from upgrade_drop import drop_file

    stages = []
    pids = []

    def run(name, exe, func):
        details = {}

        def flow(dock, desktop):
            pid = w.DWORD()
            assert getpid(dock, byref(pid)) and pid.value
            pids.append(pid.value)
            details.update(func(dock, desktop))

        print(name, flush=True)
        verify(exe, flow, DOCK)
        result = snapshot(
            profile
        )  # All windows from this step have closed; include close-time writes.
        stages.append({"stage": name, "checks": details, "profile_sha256": result})
        return result

    def shared(dock, desktop):
        return {
            "pins": pins.check(dock, desktop),
            "edge": edge.check(dock, desktop),
            "weather": panels.check_weather(dock, desktop),
        }

    def seed(dock, desktop):
        bound = edge.seed(dock, desktop)
        dropped = pins.seed(dock, desktop, drop_file)
        weather = panels.seed_weather(dock, desktop)
        return {
            "edge_seed": bound,
            "pin_seed": dropped,
            "weather_seed": weather,
            "no_clock": panels.check_no_clock(dock, desktop),
            **shared(dock, desktop),
        }

    def upgrade(dock, desktop):
        checks = shared(dock, desktop)
        check_snapshot(snapshot(profile), baseline, "upgrade before creating timer")
        return {**checks, "created_clock": panels.seed_clock(dock, desktop)}

    def read_new(dock, desktop):
        return {**shared(dock, desktop), "clock": panels.check_clock(dock, desktop)}

    def rollback(dock, desktop):
        checks = shared(dock, desktop)
        checks["no_clock"] = panels.check_no_clock(dock, desktop)
        check_snapshot(snapshot(profile), with_timer, "rollback before explicit edit")
        checks["original_profile_unchanged_before_edit"] = True
        checks["user_edit"] = pins.edit_on_rollback(dock, desktop)
        return checks

    assert not (profile / "HarborDesk").exists()
    baseline = run("seed-.6", old, seed)
    assert set(baseline) == {"pins", "edge", "weather"}, baseline
    with_timer = run("upgrade-.8", new, upgrade)
    assert "clock" in with_timer
    check_snapshot(
        with_timer, {**baseline, "clock": with_timer["clock"]}, "upgrade after close"
    )
    check_snapshot(run("restart-.8", new, read_new), with_timer, "restart after close")
    original_file = clock_identity(profile)
    edited = run("rollback-.6", old, rollback)
    assert edited["pins"] != baseline["pins"], (
        "rollback did not write the intentional reorder"
    )
    check_snapshot(
        edited, {**with_timer, "pins": edited["pins"]}, "rollback after edit and close"
    )
    assert clock_identity(profile) == original_file, (
        "old EXE rewrote or replaced the timer record"
    )
    check_snapshot(
        run("return-.8", new, read_new), edited, "return to candidate after close"
    )
    assert len(set(pids)) == len(pids) == 5
    return {
        "normal_dock_processes": len(pids),
        "same_profile": True,
        "stages": stages,
        "rollback_clock": {
            "same_bytes": True,
            "same_file_id": True,
            "same_last_write_time": True,
        },
    }


def qualify(old_zip, new_zip):
    from upgrade_edge import EdgeFixture
    from upgrade_panels import PanelFixture

    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are release checks")
    with tempfile.TemporaryDirectory(prefix="HarborUpgrade-") as tmp:
        root = Path(tmp).resolve()
        profile, roaming = root / "local", root / "roaming"
        profile.mkdir()
        roaming.mkdir()
        old_v, new_v = ZIPS
        with patch.dict(os.environ, LOCALAPPDATA=str(profile), APPDATA=str(roaming)):
            old, old_input = unpack(old_zip, root / old_v, old_v)
            new, new_input = unpack(new_zip, root / new_v, new_v)
            pins = PinFixture(root, profile)
            edge, panels = EdgeFixture(root, profile), PanelFixture(profile)
            proof = exercise(old, new, profile, pins, edge, panels)
        return {
            "schema_version": 1,
            "host": {
                "windows_build": sys.getwindowsversion().build,
                "architecture": platform.machine(),
            },
            "packages": [old_input, new_input],
            **proof,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old_zip", type=Path, help="official preview.6 portable ZIP")
    parser.add_argument("new_zip", type=Path, help="preview.8 candidate.1 portable ZIP")
    parser.add_argument(
        "report", type=Path, help="new JSON file in an existing directory"
    )
    args = parser.parse_args()
    report = args.report.resolve()
    if report.exists() or not report.parent.is_dir():
        parser.error("report must be a new file in an existing directory")
    proof = qualify(args.old_zip, args.new_zip)
    with tempfile.NamedTemporaryFile(dir=report.parent, delete=False) as f:
        stage = Path(f.name)
    try:
        stage.write_text(
            json.dumps(proof, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        stage.rename(
            report
        )  # Windows: atomic, fails if another writer created the requested report.
    finally:
        stage.unlink(missing_ok=True)
    print(f"PASS: .6 → .8 → .8 → .6 → .8: {report}")


if __name__ == "__main__":
    main()
