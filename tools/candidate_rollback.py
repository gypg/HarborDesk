"""Run a real .8 -> .9 -> .8 -> .9 portable rollback check in one isolated profile.

The sealed .8 ZIP is identified by its archived SHA-256. A .9 candidate may be
provided as a pre-package EXE with its explicit expected SHA-256, as a packaged
ZIP with its explicit expected SHA-256, or as both (in which case the EXE
inside the ZIP must match the separately supplied candidate EXE).
"""

import argparse
import contextlib
import ctypes as c
import hashlib
import io
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
import zipfile
from ctypes import byref
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from field_weather_restart import message, open_process, release
from p1_window_smoke import K, U, bind, getclass, getpid, verify
from upgrade_pins import PIN_FILE, PinFixture

SEALED_8_VERSION = "0.6.0-preview.8"
CANDIDATE_VERSION = "0.6.0-preview.9"
SEALED_8_ZIP_SHA256 = "983adfadca9f11d255abf504f4e2f170b1334f8432c02f03336a6aec667cacfd"
DOCK = "HarborDesk.IndependentDock.Interactive"
PROFILE_FILES = {
    "pins": PIN_FILE,
    "edge": Path("HarborDesk/InteractiveDock/dock-layout-v2.json"),
    "weather": Path("HarborDesk/weather-selection.json"),
    "clock": Path("HarborDesk/Clock/clock-v1.json"),
}

# Windows shell-drop support. The qualification mirrors upgrade_drop.py but
# checks the currently selected sealed .8/.9 EXE instead of assuming .6.
_desktop = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)
_user_info = bind(
    U,
    "GetUserObjectInformationW",
    w.BOOL,
    w.HANDLE,
    c.c_int,
    c.c_void_p,
    w.DWORD,
    c.POINTER(w.DWORD),
)
_image = bind(
    K,
    "QueryFullProcessImageNameW",
    w.BOOL,
    w.HANDLE,
    w.DWORD,
    w.LPWSTR,
    c.POINTER(w.DWORD),
)
_alloc = bind(K, "GlobalAlloc", w.HGLOBAL, w.UINT, c.c_size_t)
_free = bind(K, "GlobalFree", w.HGLOBAL, w.HGLOBAL)


class _DropFiles(c.Structure):
    _fields_ = [
        ("offset", w.DWORD),
        ("point", w.POINT),
        ("non_client", w.BOOL),
        ("wide", w.BOOL),
    ]


def sha256_file(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def validate_candidate_sources(
    candidate_exe, candidate_exe_sha256, candidate_zip, candidate_zip_sha256
):
    """Require explicit hashes for every supplied .9 artifact."""
    if bool(candidate_exe) != bool(candidate_exe_sha256):
        raise ValueError(
            "--candidate-exe and --candidate-exe-sha256 must be supplied together"
        )
    if bool(candidate_zip) != bool(candidate_zip_sha256):
        raise ValueError(
            "--candidate-zip and --candidate-zip-sha256 must be supplied together"
        )
    if not candidate_exe and not candidate_zip:
        raise ValueError("supply a .9 candidate EXE, candidate ZIP, or both")
    for label, value in (
        ("candidate EXE SHA-256", candidate_exe_sha256),
        ("candidate ZIP SHA-256", candidate_zip_sha256),
    ):
        if value is not None and not re.fullmatch(r"[0-9a-fA-F]{64}", value):
            raise ValueError(f"{label} must contain exactly 64 hexadecimal characters")


def observed_version(exe, expected_version):
    result = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        encoding="utf-8",
        check=True,
        timeout=10,
        creationflags=0x08000000,
    )
    found = result.stdout.strip()
    expected = f"HarborDesk Dock {expected_version}"
    if found != expected:
        raise ValueError(f"candidate reported {found!r}; expected {expected!r}")
    return found


def _read_verified_portable_zip(
    archive, dest, version, expected_zip_sha256, expected_distribution
):
    archive = Path(archive).resolve(strict=True)
    actual_zip_sha256 = sha256_file(archive)
    if actual_zip_sha256 != expected_zip_sha256.lower():
        raise ValueError(f"{version} ZIP SHA-256 mismatch")

    try:
        with zipfile.ZipFile(archive) as package:
            if package.testzip() is not None:
                raise ValueError(f"{version} ZIP CRC check failed")
            record = json.loads(package.read("docs/verification.json"))
            binary = package.read("HarborDock.exe")
    except (KeyError, zipfile.BadZipFile, json.JSONDecodeError) as exc:
        raise ValueError(
            f"{version} ZIP is missing valid portable verification data"
        ) from exc

    binary_sha256 = hashlib.sha256(binary).hexdigest()
    if record.get("version") != f"HarborDesk Dock {version}":
        raise ValueError(f"{version} ZIP verification record names a different version")
    if record.get("binary_sha256") != binary_sha256:
        raise ValueError(
            f"{version} ZIP EXE SHA-256 differs from its verification record"
        )
    if (
        expected_distribution is not None
        and record.get("distribution") != expected_distribution
    ):
        raise ValueError(f"{version} ZIP has an unexpected distribution channel")

    dest.mkdir(parents=True, exist_ok=True)
    exe = dest / "HarborDock.exe"
    exe.write_bytes(binary)
    actual_version = observed_version(exe, version)
    return exe, {
        "version": version,
        "version_output": actual_version,
        "zip_sha256": actual_zip_sha256,
        "exe_sha256": binary_sha256,
    }


def _drop_owned_fixture(dock, path, x, y, expected_exe):
    """Deliver one fixture through native HDROP to the isolated Dock window."""
    local = Path(os.environ["LOCALAPPDATA"]).resolve()
    root = local.parent
    source = Path(path).resolve(strict=True)
    allowed_sources = {root / "Pin fixtures", root / "Edge fixtures"}
    if (
        root.parent != Path(tempfile.gettempdir()).resolve()
        or not root.name.startswith("HarborCandidateRollback-")
        or local.name != "local"
        or source.parent not in allowed_sources
        or source.suffix.lower() not in {".exe", ".lnk"}
        or not source.is_file()
    ):
        raise ValueError(
            "file drop must use this run's owned fixture on its private desktop"
        )

    pid = w.DWORD()
    tid = getpid(dock, byref(pid))
    if not tid or not pid.value:
        raise c.WinError(c.get_last_error())
    buf = c.create_unicode_buffer(32768)
    size = w.DWORD()
    desk = _desktop(tid)
    if not (
        desk
        and _user_info(desk, 2, buf, c.sizeof(buf), byref(size))
        and re.fullmatch(r"HarborDeskQA-[a-f0-9]{32}", buf.value)
    ):
        raise ValueError("expected the private HarborDesk QA desktop")
    class_name = c.create_unicode_buffer(128)
    if not getclass(dock, class_name, len(class_name)) or class_name.value != DOCK:
        raise ValueError(f"expected the normal Dock window, got {class_name.value!r}")

    process = open_process(0x1000, False, pid.value)
    if not process:
        raise c.WinError(c.get_last_error())
    try:
        image = c.create_unicode_buffer(32768)
        size = w.DWORD(len(image))
        if not _image(process, 0, image, byref(size)):
            raise c.WinError(c.get_last_error())
        if os.path.normcase(str(Path(image.value).resolve())) != os.path.normcase(
            str(Path(expected_exe).resolve(strict=True))
        ):
            raise ValueError(
                "file drops must go to the verified .8/.9 EXE for this stage"
            )
    finally:
        release(process)

    header = _DropFiles(c.sizeof(_DropFiles), w.POINT(x, y), False, True)
    payload = bytes(header) + (str(source) + "\0\0").encode("utf-16-le")
    memory = _alloc(0x0040, len(payload))  # USER expects the legacy fixed HGLOBAL form.
    if not memory:
        raise c.WinError(c.get_last_error())
    try:
        c.memmove(memory, payload, len(payload))
    except BaseException:
        _free(memory)
        raise
    # USER owns the sender block once it marshals WM_COPYGLOBALDATA.
    receiver = message(dock, 0x0049, len(payload), memory)
    if not receiver:
        raise RuntimeError("Windows did not marshal the native shell file drop")
    message(dock, 0x0233, receiver, 0)  # WM_DROPFILES; the product calls DragFinish.


def unpack_sealed_8(archive, dest):
    return _read_verified_portable_zip(
        archive,
        dest,
        SEALED_8_VERSION,
        SEALED_8_ZIP_SHA256,
        "candidate",
    )


def prepare_candidate(
    root, candidate_exe, candidate_exe_sha256, candidate_zip, candidate_zip_sha256
):
    validate_candidate_sources(
        candidate_exe, candidate_exe_sha256, candidate_zip, candidate_zip_sha256
    )
    direct = None
    packaged = None
    if candidate_exe:
        path = Path(candidate_exe).resolve(strict=True)
        actual = sha256_file(path)
        expected = candidate_exe_sha256.lower()
        if actual != expected:
            raise ValueError(".9 candidate EXE SHA-256 mismatch")
        version_output = observed_version(path, CANDIDATE_VERSION)
        direct = {
            "version": CANDIDATE_VERSION,
            "version_output": version_output,
            "exe_sha256": actual,
            "exe_sha256_expected": expected,
        }
    if candidate_zip:
        _candidate_exe, packaged = _read_verified_portable_zip(
            candidate_zip,
            root / CANDIDATE_VERSION,
            CANDIDATE_VERSION,
            candidate_zip_sha256,
            "candidate",
        )
        packaged["zip_sha256_expected"] = candidate_zip_sha256.lower()
        packaged["exe_sha256_expected"] = packaged["exe_sha256"]

    if direct and packaged and direct["exe_sha256"] != packaged["exe_sha256"]:
        raise ValueError(
            "the packaged .9 EXE differs from the separately hashed candidate EXE"
        )
    selected_exe = (
        root / CANDIDATE_VERSION / "HarborDock.exe"
        if packaged
        else Path(candidate_exe).resolve(strict=True)
    )
    selected_version = observed_version(selected_exe, CANDIDATE_VERSION)
    info = {
        "version": CANDIDATE_VERSION,
        "version_output": selected_version,
        "exe_sha256": sha256_file(selected_exe),
        "exe_sha256_expected": (
            candidate_exe_sha256.lower() if candidate_exe else packaged["exe_sha256"]
        ),
        "zip_sha256": packaged["zip_sha256"] if packaged else None,
        "zip_sha256_expected": packaged["zip_sha256_expected"] if packaged else None,
        "input_modes": [
            mode
            for mode, present in (
                ("prepackage_exe", bool(direct)),
                ("portable_zip", bool(packaged)),
            )
            if present
        ],
    }
    return selected_exe, info


def _profile_snapshot(local):
    return {
        key: sha256_file(local / rel)
        for key, rel in PROFILE_FILES.items()
        if (local / rel).is_file()
    }


def _expect_snapshot(found, expected, where):
    if found != expected:
        raise AssertionError(f"{where}: isolated profile contents changed unexpectedly")


def _clock_identity(local):
    info = (local / PROFILE_FILES["clock"]).stat()
    if not info.st_ino:
        raise AssertionError("clock identity check requires Windows file IDs")
    return info.st_ino, info.st_mtime_ns


def assert_path_free_report(proof):
    """Keep absolute host and user-specific filesystem paths out of JSON."""
    rendered = json.dumps(proof, ensure_ascii=False)
    roots = {
        str(Path.home()),
        tempfile.gettempdir(),
        os.environ.get("LOCALAPPDATA", ""),
        os.environ.get("APPDATA", ""),
    }
    for root in roots:
        if len(root) >= 4 and any(
            needle.casefold() in rendered.casefold()
            for needle in (root, root.replace("\\", "\\\\"))
        ):
            raise ValueError("acceptance JSON contains a host-local filesystem path")


def exercise(old, new, profile, pins, edge, panels):
    import upgrade_drop

    stages = []
    process_ids = []
    original_drop = upgrade_drop.drop_file

    def run(name, exe, flow):
        details = {}

        def callback(dock, desktop):
            pid = w.DWORD()
            if not getpid(dock, byref(pid)) or not pid.value:
                raise AssertionError("could not observe the normal Dock process ID")
            process_ids.append(pid.value)
            details.update(flow(dock, desktop))

        # Test each portable binary's normal no-argument GUI start in the real
        # isolated QA desktop; route native drops only to the qualified binary.
        upgrade_drop.drop_file = lambda dock, path, x, y: _drop_owned_fixture(
            dock, path, x, y, exe
        )
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                verify(exe, callback, DOCK)
        finally:
            upgrade_drop.drop_file = original_drop
        stage_snapshot = _profile_snapshot(profile)
        stages.append(
            {"stage": name, "checks": details, "profile_sha256": stage_snapshot}
        )
        return stage_snapshot

    def shared(dock, desktop):
        return {
            "pins": pins.check(dock, desktop),
            "edge": edge.check(dock, desktop),
            "weather": panels.check_weather(dock, desktop),
            "clock": panels.check_clock(dock, desktop),
        }

    try:
        if (profile / "HarborDesk").exists():
            raise AssertionError("the test LOCALAPPDATA must start empty")

        def seed_8(dock, desktop):
            edge_seed = edge.seed(dock, desktop)
            pin_seed = pins.seed(
                dock,
                desktop,
                lambda d, p, x, y: _drop_owned_fixture(d, p, x, y, old),
            )
            weather_seed = panels.seed_weather(dock, desktop)
            clock_seed = panels.seed_clock(dock, desktop)
            return {
                "edge_seed": edge_seed,
                "pin_seed": pin_seed,
                "weather_seed": weather_seed,
                "clock_seed": clock_seed,
                **shared(dock, desktop),
            }

        baseline = run("seed-.8", old, seed_8)
        if set(baseline) != {"pins", "edge", "weather", "clock"}:
            raise AssertionError(".8 did not create all expected isolated settings")
        initial_clock_identity = _clock_identity(profile)

        def upgrade_9(dock, desktop):
            checks = shared(dock, desktop)
            _expect_snapshot(
                _profile_snapshot(profile), baseline, ".9 startup and readback"
            )
            return checks

        with_9 = run("upgrade-.9", new, upgrade_9)
        _expect_snapshot(with_9, baseline, ".9 stage close")

        def restart_9(dock, desktop):
            checks = shared(dock, desktop)
            _expect_snapshot(
                _profile_snapshot(profile), baseline, ".9 restart and readback"
            )
            return checks

        _expect_snapshot(
            run("restart-.9", new, restart_9), baseline, ".9 restart close"
        )

        def rollback_8(dock, desktop):
            checks = shared(dock, desktop)
            _expect_snapshot(
                _profile_snapshot(profile), baseline, ".8 rollback before edit"
            )
            checks["profile_unchanged_before_edit"] = True
            checks["user_edit"] = pins.edit_on_rollback(dock, desktop)
            return checks

        edited = run("rollback-.8-edit", old, rollback_8)
        if edited.get("pins") == baseline.get("pins"):
            raise AssertionError("rollback edit did not change the saved pin order")
        _expect_snapshot(
            edited,
            {**baseline, "pins": edited["pins"]},
            ".8 rollback after intentional edit",
        )
        if _clock_identity(profile) != initial_clock_identity:
            raise AssertionError(".8 rollback rewrote or replaced the .8 timer record")

        def return_9(dock, desktop):
            checks = shared(dock, desktop)
            _expect_snapshot(
                _profile_snapshot(profile), edited, ".9 return after rollback edit"
            )
            return checks

        _expect_snapshot(run("return-.9", new, return_9), edited, ".9 return close")
        if len(process_ids) != 5 or len(set(process_ids)) != len(process_ids):
            raise AssertionError("expected five distinct normal Dock child processes")

        final_identity = _clock_identity(profile)
        return {
            "same_isolated_profile": True,
            "normal_dock_processes": len(process_ids),
            "distinct_normal_dock_processes": len(set(process_ids)),
            "stages": stages,
            "rollback_clock": {
                "sha256_unchanged_during_rollback": (
                    baseline["clock"] == edited["clock"]
                ),
                "same_file_id": initial_clock_identity[0] == final_identity[0],
                "same_last_write_time": initial_clock_identity[1] == final_identity[1],
            },
        }
    finally:
        upgrade_drop.drop_file = original_drop


def qualify(
    sealed_8_zip,
    candidate_exe,
    candidate_exe_sha256,
    candidate_zip,
    candidate_zip_sha256,
):
    from upgrade_edge import EdgeFixture
    from upgrade_panels import PanelFixture

    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    validate_candidate_sources(
        candidate_exe, candidate_exe_sha256, candidate_zip, candidate_zip_sha256
    )
    if not sys.platform == "win32":
        raise RuntimeError("the portable rollback acceptance requires Windows")

    with tempfile.TemporaryDirectory(prefix="HarborCandidateRollback-") as tmp:
        root = Path(tmp).resolve()
        profile, roaming = root / "local", root / "roaming"
        profile.mkdir()
        roaming.mkdir()
        with patch.dict(os.environ, LOCALAPPDATA=str(profile), APPDATA=str(roaming)):
            old, old_info = unpack_sealed_8(sealed_8_zip, root / SEALED_8_VERSION)
            new, new_info = prepare_candidate(
                root,
                candidate_exe,
                candidate_exe_sha256,
                candidate_zip,
                candidate_zip_sha256,
            )
            pins = PinFixture(root, profile)
            edge = EdgeFixture(root, profile)
            panels = PanelFixture(profile)
            proof = exercise(old, new, profile, pins, edge, panels)
        return {
            "schema_version": 1,
            "host": {
                "windows_build": sys.getwindowsversion().build,
                "architecture": platform.machine(),
            },
            "versions_and_hashes": {
                "sealed_8": {
                    **old_info,
                    "zip_sha256_expected": SEALED_8_ZIP_SHA256,
                    "input_mode": "sealed_preview8_zip",
                },
                "candidate_9": new_info,
            },
            **proof,
        }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sealed_8_zip", type=Path, help="the sealed .8 portable ZIP")
    parser.add_argument(
        "report", type=Path, help="new JSON report in an existing directory"
    )
    parser.add_argument(
        "--candidate-exe", type=Path, help="pre-package .9 HarborDock.exe"
    )
    parser.add_argument(
        "--candidate-exe-sha256", help="explicit expected SHA-256 of candidate EXE"
    )
    parser.add_argument("--candidate-zip", type=Path, help="packaged .9 portable ZIP")
    parser.add_argument(
        "--candidate-zip-sha256", help="explicit expected SHA-256 of candidate ZIP"
    )
    args = parser.parse_args(argv)
    report = args.report.resolve()
    if report.exists() or not report.parent.is_dir():
        parser.error("report must be a new file in an existing directory")
    try:
        proof = qualify(
            args.sealed_8_zip,
            args.candidate_exe,
            args.candidate_exe_sha256,
            args.candidate_zip,
            args.candidate_zip_sha256,
        )
        assert_path_free_report(proof)
    except (
        OSError,
        ValueError,
        AssertionError,
        RuntimeError,
        subprocess.SubprocessError,
    ) as exc:
        parser.exit(1, f"FAIL: {exc}\n")

    with tempfile.NamedTemporaryFile(dir=report.parent, delete=False) as stream:
        staged = Path(stream.name)
    try:
        staged.write_text(
            json.dumps(proof, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        staged.rename(report)
    finally:
        staged.unlink(missing_ok=True)
    print(
        "PASS: sealed .8 → candidate .9 → sealed .8 edit → candidate .9; JSON report written"
    )


if __name__ == "__main__":
    main()
