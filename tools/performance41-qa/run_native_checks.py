"""Bounded hidden HWND and read-only device observations for this private copy."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time


QA = Path(__file__).resolve().parent
ROOT = QA.parent.parent
EXE = ROOT / "target/debug/performance-panel-self-check.exe"


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source_hashes() -> dict[str, str]:
    return {p.relative_to(ROOT).as_posix(): sha(p)
            for p in sorted((ROOT / "crates/performance-panel").rglob("*"))
            if p.is_file() and "target" not in p.relative_to(ROOT).parts}


def write_json(path: Path, data: object) -> None:
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(temporary, path)


def run(name: str, args: list[str], timeout: int) -> tuple[dict, list[dict]]:
    started = time.monotonic()
    forced = False
    try:
        child = subprocess.run([str(EXE), *args], cwd=ROOT, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               timeout=timeout, creationflags=subprocess.CREATE_NO_WINDOW)
        output, exit_code = child.stdout, child.returncode
    except subprocess.TimeoutExpired as error:
        # subprocess.run kills/reaps only its own direct child before raising.
        output, exit_code, forced = error.output or b"", None, True
    if len(output) > 1_048_576:
        raise RuntimeError("QA child output exceeded 1 MiB")
    text = output.decode("utf-8", errors="strict")
    log = QA / f"{name}.log"
    log.write_text(text + f"\nCHILD_EXIT={exit_code}\nFORCED_CLEANUP={forced}\n", encoding="utf-8")
    receipt = {"command": [str(EXE), *args], "exit_code": exit_code, "forced_cleanup": forced,
               "natural_exit": exit_code == 0 and not forced,
               "elapsed_seconds": round(time.monotonic() - started, 3),
               "timeout_seconds": timeout, "log": str(log), "log_sha256": sha(log)}
    if exit_code != 0 or forced:
        raise RuntimeError(f"{name} did not exit naturally: {receipt}")
    return receipt, [json.loads(line) for line in text.splitlines() if line.startswith("{")]


def validate_observation(events: list[dict], count: int) -> dict:
    samples = [item for item in events if item.get("event") == "device-sample"]
    if len(samples) != count:
        raise RuntimeError("real-device sample count mismatch")
    for index, item in enumerate(samples):
        if item.get("source") != "real-win32" or item.get("index") != index:
            raise RuntimeError("observation is not marked as an ordered real-Win32 source")
        if item["shared_source_reads"] != index + 1:
            raise RuntimeError("mirrored consumers duplicated backend reads")
        if index and item["monotonic_ms"] <= samples[index - 1]["monotonic_ms"]:
            raise RuntimeError("real observation clock did not advance")
        for status_key, value_key in [("cpu_status", "cpu_percent"), ("gpu_status", "gpu_percent"),
                                      ("network_status", "download_bytes_per_sec")]:
            state = item[status_key]["state"]
            value = item[value_key]
            if state not in {"warming-up", "available", "unavailable", "invalid-data", "error"}:
                raise RuntimeError("observation omitted an explicit backend state")
            if state == "error" and (not item[status_key].get("api") or not isinstance(item[status_key].get("code"), int)):
                raise RuntimeError("backend failure lost its actual API/error code")
            if (state == "available") != (value is not None):
                raise RuntimeError("unavailable backend was published as a device measurement")
            if value is not None and (value < 0 or ("percent" in value_key and value > 100)):
                raise RuntimeError("device reading is out of bounds")
        if (item["network_status"]["state"] == "available") != (item["upload_bytes_per_sec"] is not None):
            raise RuntimeError("network upload did not share the status of its observation")
    completion = next((item for item in events if item.get("event") == "observation-complete"), None)
    pause = next((item for item in events if item.get("event") == "all-consumers-paused"), None)
    resume = next((item for item in events if item.get("event") == "resumed-baseline"), None)
    if not completion or completion["backend_resources"] or completion["active_consumers"]:
        raise RuntimeError("observation retained resources/consumers")
    if not pause or not pause["reads_unchanged"] or pause["backend_resources"] or not resume:
        raise RuntimeError("real hide/resume sampling contract did not complete")
    gpu = sum(item["gpu_status"]["state"] == "available" for item in samples)
    network = sum(item["network_status"]["state"] == "available" for item in samples)
    if completion["samples"] != count or completion["gpu_available_samples"] != gpu or completion["network_available_samples"] != network:
        raise RuntimeError("device qualification totals do not match the raw samples")
    return {"samples": count, "gpu_available_samples": gpu, "network_available_samples": network,
            "gpu_device_qualification": "observed" if gpu else "pending-unavailable-or-backend-error",
            "network_device_qualification": "observed" if network else "pending-unavailable-or-backend-error",
            "gpu_statuses": [item["gpu_status"] for item in samples],
            "network_statuses": [item["network_status"] for item in samples],
            "backend_resources_after_close": 0, "active_consumers_after_close": 0}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--samples", type=int, default=5, choices=range(2, 16))
    args = parser.parse_args()
    if os.name != "nt" or not EXE.is_file():
        parser.error("this check requires Windows and the built private-copy self-check binary")
    before = source_hashes()
    receipt = {"source_hashes": before, "binary": str(EXE), "binary_sha256": sha(EXE),
               "input": "read-only real Windows counters; no workload generated", "status": "started"}
    try:
        hidden, events = run("hidden-native", [], 45)
        if len(events) != 1 or events[0].get("self_check") != "pass" or not events[0].get("hidden"):
            raise RuntimeError("hidden native self-check did not return its control/lifecycle receipt")
        observation, events = run("device-observation", ["--observe", str(args.samples)], 45)
        receipt.update(hidden_native=hidden, device_observation=observation,
                       device_qualification=validate_observation(events, args.samples),
                       source_hashes_unchanged=before == source_hashes(), status="passed")
        if not receipt["source_hashes_unchanged"]:
            raise RuntimeError("source changed during native checks")
    except Exception as error:
        receipt.update(status="failed", error=str(error))
    write_json(QA / "native-receipt.json", receipt)
    print(json.dumps(receipt, ensure_ascii=False, indent=2))
    return 0 if receipt["status"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
