"""Rebuild the exact source commit, run its offline workspace tests, and exercise its portable EXE."""

import argparse
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

from rebuild_candidate import rebuild

RUNNING = re.compile(r"^running (\d+) tests?$")
RESULT = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
    r"(\d+) measured;"
)
FAILED = re.compile(r"(?<![A-Za-z0-9_])FAILED(?![A-Za-z0-9_])")
LOCAL_PROBES = {
    "harbor-capture-panel": "--capture-check",
    "harbor-subtasks-widget": "--subtasks-check",
    "harbor-music-panel": "--music-check",
    "harbor-performance-panel": "--performance-check",
    "harbor-update-panel": "--updates-check",
    "harbor-wallpaper-panel": "--wallpaper-check",
    "harbor-edge-document-panel": "--edge-documents-check",
    "harbor-almanac-widget": "--almanac-check",
    "harbor-moments-widget": "--moments-check",
    "harbor-series-widget": "--recurring-check",
    "harbor-calendar-widget": "--calendar-check",
    "harbor-clock-widget": "--clock-check",
    "harbor-countdown-days": "--countdown-days-check",
    "harbor-pomodoro-widget": "--pomodoro-check",
    "harbor-todo-widget": "--todo-check",
    "harbor-weather-panel": "--weather-check",
}


def test_counts(log):
    stack = []
    totals = [0, 0, 0]
    results = 0
    for raw in log.splitlines():
        if FAILED.search(raw):
            raise ValueError("workspace log contains a failed suite")
        line = raw.strip()
        running = RUNNING.fullmatch(line)
        if running:
            stack.append(int(running.group(1)))
            continue
        if not line.startswith("test result:"):
            continue
        result = RESULT.match(line)
        if result is None:
            raise ValueError(f"workspace log contains an invalid suite result: {line}")
        if not stack:
            raise ValueError("workspace log contains a suite result without a running header")
        expected = stack.pop()
        status, passed, failed, ignored, measured = result.groups()
        passed, failed, ignored, measured = map(int, (passed, failed, ignored, measured))
        if passed + failed + ignored != expected:
            raise ValueError(
                f"workspace suite declared {expected} tests but reported "
                f"{passed + failed + ignored}"
            )
        if status != "ok" or failed:
            raise ValueError("workspace log contains a failed suite")
        if not stack:
            totals[0] += passed
            totals[1] += failed
            totals[2] += ignored
        results += 1
    if stack:
        raise ValueError("workspace log contains an unterminated suite")
    if not results or totals[0] <= 0 or totals[1]:
        raise ValueError(f"expected at least one passing test and zero failures: {totals}")
    return dict(zip(("passed", "failed", "ignored"), totals, strict=True))


def cli_receipt(flag, output, expected):
    """Compare stable final receipts; keep sample-dependent timing in the raw log."""
    lines = output.strip().splitlines()
    if flag == '--version':
        if lines == [expected]:
            return expected
    elif (lines and lines[-1].startswith('PASS ') and lines[-1][5:].strip()
          and not any(line.lstrip().startswith(('PASS ', 'FAIL', 'ERROR:')) for line in lines[:-1])):
        return lines[-1]
    raise ValueError(f'{flag}: missing or conflicting final result')


def cli_checks(exe, manifest, env, output, expected):
    dependencies = manifest["dependencies"]
    flags = ["--version", "--self-check", "--display-check"]
    flags += [flag for dep, flag in LOCAL_PROBES.items() if dep in dependencies]
    results = {}
    for flag in flags:
        p = subprocess.run([exe, flag], capture_output=True, env=env, timeout=60,
                           creationflags=subprocess.CREATE_NO_WINDOW)
        (output / (flag[2:] + ".out")).write_bytes(p.stdout)
        (output / (flag[2:] + ".err")).write_bytes(p.stderr)
        text = p.stdout.decode("utf8").strip()
        if p.returncode:
            raise ValueError(f"{flag} failed, exit {p.returncode}; see {output}")
        results[flag] = cli_receipt(flag, text, expected)
    return results


def check(commit, exe, output):
    exe = exe.resolve(strict=True)
    output = output.resolve()
    # rebuild() creates this directory exclusively, rejects mutable refs, verifies
    # the archive's commit comment and requires an identical clean binary.
    build = rebuild(commit, exe, output)
    src, profile = output / "source", output / "isolated-profile"
    profile.mkdir()
    cli_dir = output / "cli"
    cli_dir.mkdir()
    roaming, common = profile / "roaming", profile / "common"
    roaming.mkdir()
    common.mkdir()
    env = dict(os.environ, LOCALAPPDATA=str(profile), APPDATA=str(roaming), PROGRAMDATA=str(common),
               CARGO_TARGET_DIR=str(output / "clean-target"))
    log = output / "workspace.log"
    with log.open("xb") as stream:
        p = subprocess.run(["cargo", "test", "--workspace", "--locked", "--offline"], cwd=src, env=env,
                           stdout=stream, stderr=subprocess.STDOUT, timeout=1200, creationflags=subprocess.CREATE_NO_WINDOW)
    if p.returncode:
        raise RuntimeError(f"workspace tests exited {p.returncode}; see {log}")
    with (src / "crates/dock-preview/Cargo.toml").open("rb") as f:
        manifest = tomllib.load(f)
    report = {
        "source_commit": commit, "version": build["version"], "binary_sha256": build["candidate"],
        "clean_source_binary_identical": build["identical"], "source_archive_sha256": build["source_archive_sha256"],
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "windows_build": sys.getwindowsversion().build,
        "workspace_tests": test_counts(log.read_text(encoding="utf8", errors="replace")),
        "cli_checks": cli_checks(exe, manifest, env, cli_dir, build["version"]),
    }
    with (output / "qualification.json").open("x", encoding="utf8", newline="\n") as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("product_commit", help="full 40-character commit SHA")
    p.add_argument("frozen_exe", type=Path)
    p.add_argument("new_output_directory", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.product_commit, a.frozen_exe, a.new_output_directory), ensure_ascii=False, indent=2))
