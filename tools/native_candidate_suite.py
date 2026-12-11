"""Collect independent native checks on fresh private desktops; pin evidence to the supplied binary."""

from __future__ import annotations

import concurrent.futures
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

TOOLS = Path(__file__).resolve().parent
CASE_TIMEOUT_SECONDS = 240
MAX_PARALLEL_CASES = 3
STDERR_EXCERPT_LIMIT = 4096


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _stderr_details(path: Path) -> tuple[int, str]:
    try:
        raw = path.read_bytes()
    except OSError as error:
        return 0, f"could not read stderr artifact: {type(error).__name__}: {error}"
    tail = raw[-STDERR_EXCERPT_LIMIT:].decode("utf-8", errors="replace")
    if len(raw) > STDERR_EXCERPT_LIMIT:
        tail = "[earlier stderr omitted]\n" + tail
    return len(raw), tail


def _write_missing_diagnostics(out: Path, name: str, error: str) -> None:
    """Ensure an orchestration/worker exception also leaves per-case artifacts."""
    stdout_path = out / f"{name}.json"
    stderr_path = out / f"{name}.err"
    try:
        with stdout_path.open("xb"):
            pass
    except FileExistsError:
        pass
    except OSError:
        pass
    try:
        with stderr_path.open("ab") as stream:
            stream.write((error.rstrip() + "\n").encode("utf-8", errors="replace"))
    except OSError:
        pass


def _failed_row(name: str, out: Path, started: float, error: str) -> dict[str, Any]:
    _write_missing_diagnostics(out, name, error)
    stderr_path = out / f"{name}.err"
    stderr_bytes, stderr_excerpt = _stderr_details(stderr_path)
    return {
        "passed": False,
        "exit_code": None,
        "normal_exit": False,
        "timed_out": False,
        "stopped": True,
        "started": False,
        "wall_seconds": round(time.monotonic() - started, 3),
        "report_error": error,
        "stderr_file": stderr_path.name,
        "stderr_bytes": stderr_bytes,
        "stderr_excerpt": stderr_excerpt,
    }


def _run_case(name: str, exe: Path, out: Path, cases: dict[str, Any], sha: str,
              timeout_seconds: float) -> dict[str, Any]:
    started = time.monotonic()
    stdout_path = out / f"{name}.json"
    stderr_path = out / f"{name}.err"
    process: subprocess.Popen[bytes] | None = None
    timed_out = False
    stopped = True
    returncode: int | None = None
    launch_error: str | None = None

    try:
        script, *args = cases[name]
        command = [sys.executable, "-X", "utf8", str(TOOLS / script), str(exe), *map(str, args)]
        env = dict(os.environ, PYTHONUTF8="1", PYTHONOPTIMIZE="")
        creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        # Popen owns exactly this child-process handle.  On timeout only that
        # process is killed; no image-name matching or task-wide termination is used.
        with stdout_path.open("xb") as stdout, stderr_path.open("xb") as stderr:
            try:
                process = subprocess.Popen(
                    command,
                    cwd=TOOLS.parent,
                    env=env,
                    stdout=stdout,
                    stderr=stderr,
                    creationflags=creationflags,
                )
            except Exception as error:
                launch_error = f"{type(error).__name__}: {error}"
            if process is not None:
                try:
                    returncode = process.wait(timeout=timeout_seconds)
                except subprocess.TimeoutExpired:
                    timed_out = True
                    try:
                        process.kill()
                    except OSError:
                        # The child may have exited between wait() and kill().
                        pass
                    try:
                        returncode = process.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        stopped = False
                    else:
                        stopped = True
    except Exception as error:
        return _failed_row(name, out, started, f"worker exception: {type(error).__name__}: {error}")

    wall_seconds = round(time.monotonic() - started, 3)
    report_error: str | None = None
    report_valid = False
    if launch_error:
        report_error = f"could not start child: {launch_error}"
    elif timed_out:
        report_error = f"timed out after {timeout_seconds:g}s; owned child process was killed and waited"
    elif returncode != 0:
        report_error = f"child exited with status {returncode}"
    else:
        try:
            report = json.loads(stdout_path.read_bytes().decode("utf-8"))
            if not isinstance(report, dict):
                report_error = "report JSON root is not an object"
            elif report.get("exe_sha256") != sha:
                report_error = "report does not identify the supplied executable"
            else:
                report_valid = True
        except (OSError, ValueError, UnicodeError) as error:
            report_error = f"invalid JSON report: {type(error).__name__}: {error}"

    stderr_bytes, stderr_excerpt = _stderr_details(stderr_path)
    row: dict[str, Any] = {
        "passed": bool(report_valid and returncode == 0 and not timed_out and stopped),
        "exit_code": returncode,
        "normal_exit": bool(returncode is not None and not timed_out),
        "timed_out": timed_out,
        "stopped": stopped,
        "started": process is not None,
        "wall_seconds": wall_seconds,
        "stderr_file": stderr_path.name,
        "stderr_bytes": stderr_bytes,
        "stderr_excerpt": stderr_excerpt,
    }
    if launch_error:
        row["launch_error"] = launch_error
    if report_error:
        row["report_error"] = report_error
    print(f"{name}: {'PASS' if row['passed'] else 'FAIL'}", flush=True)
    return row


def _record_future_error(name: str, out: Path, error: BaseException, started: float) -> dict[str, Any]:
    return _failed_row(name, out, started, f"task exception: {type(error).__name__}: {error}")


def _write_summary(path: Path, proof: dict[str, Any]) -> None:
    temporary = path.with_name(".summary.json.tmp")
    with temporary.open("xb") as stream:
        stream.write((json.dumps(proof, ensure_ascii=False, indent=2) + "\n").encode("utf-8"))
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)


def run_cases(exe, previous, out, cases, *, timeout_seconds=CASE_TIMEOUT_SECONDS,
              max_workers=MAX_PARALLEL_CASES):
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    out.mkdir(exist_ok=False)
    sha = _sha256(exe)
    results: dict[str, dict[str, Any]] = {}
    # GSMTC belongs to the interactive Windows session, not a private Win32
    # desktop. Other playback probes must finish before its directed commands.
    serial = [name for name in ("music_transport", "resources") if name in cases]
    non_resource_names = [name for name in cases if name not in serial]

    if non_resource_names:
        try:
            with concurrent.futures.ThreadPoolExecutor(
                max_workers=max(1, min(int(max_workers), len(non_resource_names)))
            ) as pool:
                active = {}
                submitted_at = {}
                for name in non_resource_names:
                    submitted_at[name] = time.monotonic()
                    try:
                        active[pool.submit(_run_case, name, exe, out, cases, sha, timeout_seconds)] = name
                    except Exception as error:
                        results[name] = _failed_row(
                            name, out, submitted_at[name],
                            f"task submission exception: {type(error).__name__}: {error}",
                        )
                for job in concurrent.futures.as_completed(active):
                    name = active[job]
                    try:
                        results[name] = job.result()
                    except BaseException as error:
                        # One failed worker must not discard completed evidence or
                        # prevent pending jobs and the serial resources check.
                        results[name] = _record_future_error(name, out, error, submitted_at[name])
                        print(f"{name}: FAIL (task exception)", flush=True)
        except Exception as error:
            # Preserve a summary even if executor setup/iteration itself fails.
            for name in non_resource_names:
                if name not in results:
                    results[name] = _failed_row(
                        name, out, time.monotonic(),
                        f"executor exception: {type(error).__name__}: {error}",
                    )

    # Resources is deliberately serialized after all UI-stressing jobs, and is
    # still attempted even when a parallel task timed out or raised.
    for name in serial:
        started = time.monotonic()
        try:
            results[name] = _run_case(
                name, exe, out, cases, sha, timeout_seconds
            )
        except BaseException as error:
            results[name] = _record_future_error(name, out, error, started)
            print(f"{name}: FAIL (task exception)", flush=True)

    # Stable input order keeps existing consumers' summaries predictable.
    ordered_results = {name: results[name] for name in cases if name in results}
    proof = {
        "exe_sha256": sha,
        "previous_sha256": _sha256(previous),
        "passed": len(ordered_results) == len(cases) and all(row["passed"] for row in ordered_results.values()),
        "cases": ordered_results,
    }
    _write_summary(out / "summary.json", proof)
    return proof
