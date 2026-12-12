"""Validate cumulative performance41 hidden controls and five real Windows counter reads."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from run_native_checks import validate_observation


def run(executable, arguments, stage, name):
    stdout, stderr = stage / (name + ".stdout.log"), stage / (name + ".stderr.log")
    started = time.monotonic()
    with stdout.open("xb") as out, stderr.open("xb") as error:
        process = subprocess.run([str(executable), *arguments], stdin=subprocess.DEVNULL, stdout=out, stderr=error,
                                 timeout=60, creationflags=subprocess.CREATE_NO_WINDOW)
    if process.returncode != 0:
        raise RuntimeError(name + " failed; inspect its external raw logs")
    raw = stdout.read_bytes()
    if len(raw) > 1_048_576:
        raise RuntimeError("Bounded native output exceeded")
    events = [json.loads(line) for line in raw.decode("utf8").splitlines() if line.startswith("{")]
    return dict(command=[str(executable), *arguments], exit_code=process.returncode, natural_exit=True,
                elapsed_seconds=round(time.monotonic() - started, 3),
                stdout_sha256=hashlib.sha256(raw).hexdigest(), stderr_sha256=hashlib.sha256(stderr.read_bytes()).hexdigest()), events


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    args = parser.parse_args()
    stage = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    executable = args.exe.resolve(strict=True)
    hidden, events = run(executable, [], stage, "hidden-native")
    if len(events) != 1 or any(events[0].get(key) is not True for key in
                              ("hidden", "shared_reads", "hide_minimize_resume_close")) \
            or events[0].get("self_check") != "pass" or events[0].get("backend_resources_after_close") != 0:
        raise RuntimeError("Hidden actual performance controls/lifecycle contract did not pass")
    observed, events = run(executable, ["--observe", "5"], stage, "device-observation")
    qualification = validate_observation(events, 5)
    result = dict(schema=1, passed=True, binary_sha256=hashlib.sha256(executable.read_bytes()).hexdigest(),
                  hidden_native=hidden, real_device_observation=observed, device_qualification=qualification,
                  source="real Win32 counters; no generated workload", cross_module_consumers_connected=False)
    with (stage / "performance-native.json").open("x", encoding="utf8", newline="\n") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    print("PASS performance41: hidden native lifecycle and five real counter samples; source and resources released")
