"""Qualify .24 appearance behavior with all 26 inherited native cases and a real .23 rollback."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from qualify_desktop import suite as desktop_suite
from native_candidate_suite import run_cases


INHERITED_CASES = frozenset(
    {
        "bookmarks",
        "frames",
        "series",
        "routes",
        "recovery",
        "geometry",
        "calendar",
        "edge_search",
        "visual",
        "resources",
        "startup",
        "subtasks",
        "subtask_counts",
        "subtask_recovery",
        "subtask_owners",
        "forced_window_search",
        "parent_geometry",
        "child_geometry",
        "music_import",
        "music_scroll",
        "music_panel",
        "music_transport",
        "edge_history",
        "edge_documents",
        "wallpaper_panel",
        "music_lyrics",
    }
)
APPEARANCE_CASE = "appearance"
VERSION = re.compile(r"HarborDesk Dock (\d+\.\d+\.\d+)-preview\.(23|24)")


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _read_version(exe: Path) -> str:
    completed = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        check=False,
        timeout=15,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    if completed.returncode != 0:
        raise RuntimeError("--version probe failed")
    return completed.stdout.decode("utf-8", errors="strict").strip()


def _validate_adjacent_versions(candidate: str, previous: str) -> None:
    current_match = VERSION.fullmatch(candidate)
    previous_match = VERSION.fullmatch(previous)
    if (
        current_match is None
        or previous_match is None
        or current_match.group(1) != previous_match.group(1)
        or current_match.group(2) != "24"
        or previous_match.group(2) != "23"
    ):
        raise ValueError("expected matching .24 candidate and adjacent .23 rollback")


def _appearance_cases(previous: Path, out: Path) -> dict[str, tuple[Any, ...]]:
    return {
        "music_lyrics": (
            "music_lyrics_ui_smoke.py",
            "--previous",
            previous,
            "--previous-has-lyrics",
        ),
        "music_transport": ("music_transport_smoke.py",),
        APPEARANCE_CASE: (
            "dock_appearance_smoke.py",
            "--previous",
            previous,
            "--report",
            out / "appearance-native.json",
        ),
    }


def _targeted_cases(previous: Path, out: Path) -> dict[str, tuple[Any, ...]]:
    """Only the two .24 deltas; no inherited frame suite or display benchmarks."""
    return {
        "lyrics_rollback": (
            "music_lyrics_ui_smoke.py",
            "--previous",
            previous,
            "--previous-has-lyrics",
        ),
        APPEARANCE_CASE: (
            "dock_appearance_smoke.py",
            "--previous",
            previous,
            "--report",
            out / "appearance-native.json",
        ),
    }


def _validate_targeted_reports(exe: Path, previous: Path, out: Path,
                               cases: dict[str, tuple[Any, ...]], result: dict[str, Any]) -> list[str]:
    expected_exe, expected_previous = _sha256(exe), _sha256(previous)
    errors: list[str] = []

    def read(path: Path, description: str) -> dict[str, Any]:
        try:
            value = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError, UnicodeError) as error:
            errors.append(f"{description} report invalid: {type(error).__name__}")
            return {}
        if not isinstance(value, dict):
            errors.append(f"{description} report root is not an object")
            return {}
        return value

    lyrics = read(out / "lyrics_rollback.json", "lyrics rollback")
    appearance = read(out / "appearance.json", "appearance runner")
    native_appearance = read(out / "appearance-native.json", "native appearance")
    lyrics_ok = (
        lyrics.get("ok") is True
        and lyrics.get("exe_sha256") == expected_exe
        and lyrics.get("previous_sha256") == expected_previous
        and lyrics.get("candidate_version", "").endswith("-preview.24")
        and lyrics.get("previous_version", "").endswith("-preview.23")
        and lyrics.get("previous_has_lyrics") is True
        and lyrics.get("previous_23_5813_present") is True
        and lyrics.get("previous_23_empty_lyrics_open") is True
        and lyrics.get("previous_23_exit_preserved_queue_bytes_and_metadata") is True
        and lyrics.get("previous_23_exit_preserved_original_media_and_lrc") is True
        and lyrics.get("preview23_owner_shutdown_destroyed_lyrics") is True
    )
    if not lyrics_ok:
        errors.append("lyrics did not prove the .24/.23 control 5813, empty-state, and read-only rollback contract")

    appearance_ok = (
        appearance.get("status") == "PASS"
        and appearance.get("exe_sha256") == expected_exe
        and appearance.get("previous_sha256") == expected_previous
        and appearance.get("exe_version", "").endswith("-preview.24")
        and appearance.get("previous_version", "").endswith("-preview.23")
        and native_appearance.get("status") == "PASS"
        and native_appearance.get("exe_sha256") == expected_exe
        and native_appearance.get("previous_sha256") == expected_previous
    )
    if not appearance_ok:
        errors.append("Dock appearance evidence did not identify the supplied .24 and .23 executables")

    rows = result.get("cases", {})
    if set(rows) != set(cases) or not all(row.get("passed") is True for row in rows.values()):
        errors.append("a targeted subprocess did not pass native_candidate_suite validation")
    return errors


def targeted(exe: Path, previous: Path, out: Path, *, timeout_seconds=180) -> dict[str, Any]:
    """Run only native lyrics rollback and saved-appearance checks."""
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    if _sha256(exe) == _sha256(previous):
        raise ValueError("candidate and rollback must be distinct executable files")
    candidate_version, previous_version = _read_version(exe), _read_version(previous)
    _validate_adjacent_versions(candidate_version, previous_version)
    cases = _targeted_cases(previous, out)
    result = run_cases(exe, previous, out, cases, timeout_seconds=timeout_seconds, max_workers=2)
    errors = _validate_targeted_reports(exe, previous, out, cases, result)
    proof = {
        "passed": bool(result.get("passed") and not errors),
        "execution_kind": "targeted_native_ui_deltas",
        "candidate_version": candidate_version,
        "previous_version": previous_version,
        "exe_sha256": _sha256(exe),
        "previous_sha256": _sha256(previous),
        "long_frame_suite": "not_run",
        "cases": result.get("cases", {}),
        "errors": errors,
    }
    with (out / "targeted-qualification.json").open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(proof, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    return proof


def _write_qualified_summary(out: Path, summary: dict[str, Any]) -> None:
    path = out / "summary.json"
    current = json.loads(path.read_text(encoding="utf-8"))
    if (
        current.get("exe_sha256") != summary["exe_sha256"]
        or current.get("previous_sha256") != summary["previous_sha256"]
    ):
        raise ValueError("native summary executable hashes changed during qualification")
    current.update(
        candidate_version=summary["candidate_version"],
        previous_version=summary["previous_version"],
        native_case_count=summary["native_case_count"],
        inherited_case_count=summary["inherited_case_count"],
        appearance_case=APPEARANCE_CASE,
        previous_features={
            "desktop": True,
            "edge_history": True,
            "wallpaper_panel": True,
            "music_queue": True,
            "music_lyrics": True,
            "music_transport": True,
            "saved_startup_preference": True,
        },
    )
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            newline="\n",
            dir=out,
            prefix=".appearance-summary-",
            suffix=".tmp",
            delete=False,
        ) as stream:
            temporary = Path(stream.name)
            json.dump(current, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def suite(exe: Path, previous: Path, out: Path) -> dict[str, Any]:
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    out = out.resolve()
    if _sha256(exe) == _sha256(previous):
        raise ValueError("candidate and rollback must be distinct executable files")

    candidate_version, previous_version = _read_version(exe), _read_version(previous)
    _validate_adjacent_versions(candidate_version, previous_version)

    result = desktop_suite(
        exe,
        previous,
        out,
        previous_has_desktop=True,
        additional=_appearance_cases(previous, out),
    )
    cases = result.get("cases")
    if not isinstance(cases, dict):
        raise ValueError("native qualification did not return its case map")
    expected_cases = INHERITED_CASES | {APPEARANCE_CASE}
    if set(cases) != expected_cases:
        missing = sorted(expected_cases - set(cases))
        unexpected = sorted(set(cases) - expected_cases)
        raise ValueError(f"native case set differs; missing={missing}, unexpected={unexpected}")

    result.update(
        candidate_version=candidate_version,
        previous_version=previous_version,
        inherited_case_count=len(INHERITED_CASES),
        native_case_count=len(cases),
        appearance_case=APPEARANCE_CASE,
        previous_features={
            "desktop": True,
            "edge_history": True,
            "wallpaper_panel": True,
            "music_queue": True,
            "music_lyrics": True,
            "music_transport": True,
            "saved_startup_preference": True,
        },
    )
    _write_qualified_summary(out, result)
    return result


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="frozen or extracted .24 HarborDock.exe")
    parser.add_argument("previous_pos", nargs="?", type=Path, help="immutable adjacent .23 HarborDock.exe")
    parser.add_argument("out_pos", nargs="?", type=Path, help="new evidence directory")
    parser.add_argument("--previous", dest="previous_opt", type=Path,
                        help="immutable adjacent .23 HarborDock.exe")
    parser.add_argument("--out", dest="out_opt", type=Path, help="new evidence directory")
    parser.add_argument("--targeted-only", action="store_true",
                        help="run only lyrics and appearance deltas; skip the inherited frame suite")

    args = parser.parse_args(argv)
    for name in ("previous", "out"):
        positional = getattr(args, f"{name}_pos")
        optional = getattr(args, f"{name}_opt")
        if positional is not None and optional is not None:
            parser.error(f"provide {name} either positionally or by option, not both")
        value = positional if positional is not None else optional
        if value is None:
            parser.error(f"{name} is required (positionally or by --{name})")
        setattr(args, name, value)
        delattr(args, f"{name}_pos")
        delattr(args, f"{name}_opt")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        result = (targeted(args.exe, args.previous, args.out) if args.targeted_only
                  else suite(args.exe, args.previous, args.out))
    except Exception as error:
        print(json.dumps({"passed": False, "error": type(error).__name__}, ensure_ascii=True))
        return 1
    print(
        json.dumps(
            {
                "passed": result["passed"],
                "candidate_version": result["candidate_version"],
                "previous_version": result["previous_version"],
                "native_case_count": result.get("native_case_count", len(result.get("cases", {}))),
                "inherited_case_count": result.get("inherited_case_count"),
                "failed_cases": sorted(name for name, row in result.get("cases", {}).items()
                                        if isinstance(row, dict) and not row.get("passed")),
                "long_frame_suite": result.get("long_frame_suite", "included_in_full_qualification"),
                "errors": result.get("errors", []),
            },
            ensure_ascii=True,
        )
    )
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
