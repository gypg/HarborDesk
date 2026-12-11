"""Offline, isolated real-Windows permit qualification; never opens the input desktop.

python permit_tests_runner.py --evidence <F26>/latency-permit-contract-1 --rounds 3
The evidence directory must be new. Every failed invocation is retained.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time


MANIFEST = '''[package]
name = "harbor-latency-permit-contract"
version = "0.0.0"
edition = "2021"
publish = false

[workspace]

[lib]
path = "permit.rs"

[dependencies]
windows-sys = { version = "=0.52.0", features = [
    "Win32_Foundation", "Win32_Security", "Win32_System_Threading",
    "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging",
    "Win32_Graphics_Gdi", "Win32_System_StationsAndDesktops", "Win32_UI_Input_Ime"
] }
'''


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence", required=True, type=Path)
    parser.add_argument("--rounds", type=int, default=3, choices=range(1, 21))
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("requires real Windows; simulation cannot qualify this component")
    root = args.evidence.resolve()
    root.mkdir(parents=True, exist_ok=False)
    harness = root / "harness"
    harness.mkdir()
    source = Path(__file__).resolve().parent
    source_hashes = {}
    for name in ("permit.rs", "permit_tests.rs", "permit_tests_runner.py", "permit_contract.md"):
        path = source / name
        shutil.copy2(path, harness / name)
        source_hashes[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    (harness / "Cargo.toml").write_text(MANIFEST, encoding="utf-8")
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(root / "target")
    env["CARGO_BUILD_JOBS"] = "1"
    env["CARGO_NET_OFFLINE"] = "true"
    env["RUSTFLAGS"] = "-Dwarnings -Adead_code"
    env["PERMIT_TEST_EVIDENCE"] = str(root / "native-fixtures")
    report = {
        "schema": 1,
        "experiment": "latency-permit-contract-1",
        "started_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "platform": platform.platform(),
        "python": sys.version.split()[0],
        "sources_sha256": source_hashes,
        "offline": True,
        "cargo_jobs": 1,
        "windows_sys": "0.52.0",
        "window_scope": "owned hidden windows on fresh private desktops; never switched",
        "native_source": "owned kernel semaphores; no swap chain or product process",
        "calls": [],
        "metrics": [],
        "status": "running",
    }

    def save() -> None:
        (root / "result.json").write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )

    def run(label: str, command: list[str], timeout: int = 60) -> bool:
        start = time.monotonic()
        stdout_path, stderr_path = root / f"{label}.stdout", root / f"{label}.stderr"
        timed_out = False
        with stdout_path.open("wb") as stdout, stderr_path.open("wb") as stderr:
            process = subprocess.Popen(
                command, cwd=harness, env=env, stdout=stdout, stderr=stderr,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            try:
                code = process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                # Popen owns exactly this process handle. Do not enumerate/kill others.
                process.kill()
                code = process.wait()
        call = {
            "label": label, "argv": command, "exit_code": code,
            "timeout": timed_out, "elapsed_seconds": round(time.monotonic() - start, 4),
            "stdout": stdout_path.name, "stderr": stderr_path.name,
        }
        report["calls"].append(call)
        for line in stdout_path.read_text(encoding="utf-8", errors="replace").splitlines():
            if "PERMIT_METRIC " in line:
                report["metrics"].append({"run": label, **json.loads(line.split("PERMIT_METRIC ", 1)[1])})
        save()
        print(json.dumps(call, ensure_ascii=False), flush=True)
        return code == 0 and not timed_out

    save()
    ok = False
    try:
        if not run("toolchain", ["rustc", "-Vv"]):
            return 1
        if not run("lock-offline", ["cargo", "generate-lockfile", "--offline"]):
            return 1
        if not run("build-offline", ["cargo", "test", "--offline", "--locked", "-j1", "--no-run"], 180):
            return 1
        outcomes = []
        for index in range(args.rounds):
            outcomes.append(run(
                f"native-{index + 1:02d}",
                ["cargo", "test", "--offline", "--locked", "-j1", "--lib", "--",
                 "--test-threads=1", "--nocapture"],
                60,
            ))
        ok = all(outcomes)
        return 0 if ok else 1
    finally:
        report["status"] = "passed" if ok else "failed"
        report["finished_utc"] = dt.datetime.now(dt.timezone.utc).isoformat()
        save()


if __name__ == "__main__":
    raise SystemExit(main())
