"""Run only the P4 countdown-days checks from an isolated HarborDesk copy.

Usage from the private copy root:
    python tools/countdown36-qa/countdown36_qa.py
    python tools/countdown36-qa/countdown36_qa.py --native-only
"""
from __future__ import annotations

import argparse
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "Cargo.toml"


def run(label: str, args: list[str]) -> dict[str, object]:
    command = ["cargo", *args]
    try:
        separator = command.index("--")
    except ValueError:
        separator = len(command)
    command[separator:separator] = ["--manifest-path", str(MANIFEST)]
    completed = subprocess.run(command, cwd=ROOT, text=True, encoding="utf-8", errors="replace", capture_output=True)
    result = {
        "label": label,
        "command": command,
        "returncode": completed.returncode,
        "stdout": completed.stdout,
        "stderr": completed.stderr,
    }
    if completed.returncode:
        raise SystemExit(json.dumps(result, ensure_ascii=True, indent=2))
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-only", action="store_true", help="skip libtest and run hidden native self-check")
    args = parser.parse_args()
    results = []
    if not args.native_only:
        results.append(run("countdown-days libtest", [
            "test", "--offline", "--locked", "-j2", "-p", "harbor-countdown-days",
            "--lib", "--", "--test-threads=2",
        ]))
    results.append(run("countdown36 hidden native self-check", [
        "run", "--offline", "--locked", "-j2", "-p", "harbor-countdown-days",
        "--example", "countdown36", "--", "--check",
    ]))
    print(json.dumps({"status": "PASS", "root": str(ROOT), "checks": results}, ensure_ascii=True, indent=2))


if __name__ == "__main__":
    main()
