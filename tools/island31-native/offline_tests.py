"""Compile only bridge-related Rust tests (-j2); execute on private desktops."""
import sys
sys.dont_write_bytecode = True
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import re
import subprocess
import time
from native_smoke import Session, profile, require, save_new, sha


def run(source, target, output, known_hidden_blocker=False):
    output = Path(output).resolve()
    output.mkdir(parents=True, exist_ok=False)
    command = ["cargo", "test", "--offline", "--locked", "-j2", "--no-run", "--message-format=json",
               "-p", "harbor-activity-island", "-p", "harbor-music-panel", "-p", "harbor-dock-preview"]
    env = dict(os.environ, CARGO_TARGET_DIR=str(Path(target).resolve()))
    with (output / "compile.jsonl").open("xb") as stdout, (output / "compile.stderr").open("xb") as stderr:
        subprocess.run(command, cwd=source, env=env, stdout=stdout, stderr=stderr, check=True)
    binaries = []
    for line in (output / "compile.jsonl").read_text("utf-8").splitlines():
        obj = json.loads(line)
        if obj.get("reason") == "compiler-artifact" and obj.get("profile", {}).get("test") and obj.get("executable"):
            binaries.append((obj["target"]["name"], Path(obj["executable"])))
    require(len(binaries) == 3, "expected_three_related_test_targets")
    results = []
    for number, (name, exe) in enumerate(sorted(binaries)):
        root = output / str(number)
        root.mkdir()
        env = profile(root / "profile")
        start = time.monotonic()
        args = ["--test-threads=1", "--nocapture"]
        if name == "harbor_music_panel" and known_hidden_blocker:
            args += ["--skip", "tests::public_window_contract_and_isolated_queue_self_check"]
        with Session(exe, args, env, (root / "stdout", root / "stderr")) as s:
            while s.native.WaitForSingleObject(s.proc.process, 250) == 258:
                require(time.monotonic() - start < 120, "related_test_binary_timed_out")
                s.guard()
            code = w.DWORD()
            require(s.native.GetExitCodeProcess(s.proc.process, c.byref(code)), "test_exit_code_failed")
            require(code.value == 0, "related_test_binary_failed:" + name)
        text = (root / "stdout").read_text("utf-8")
        counts = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored", text)
        require(len(counts) == 1, "missing_rust_test_summary")
        passed, failed, ignored = map(int, counts[0])
        results.append({"target": name, "passed": passed, "failed": failed, "ignored": ignored, "arguments": args,
                        "binary_sha256": sha(exe), "stdout_sha256": sha(root / "stdout"),
                        "stderr_sha256": sha(root / "stderr"), "normal_exit": True})
    result = {"result": "PASS_WITH_SEPARATE_HIDDEN_SELF_CHECK_BLOCKER" if known_hidden_blocker else "PASS",
              "command": command, "surface": "private_desktop_never_activated", "targets": results,
              "hidden_music_self_check": "separate_baseline_comparison_required" if known_hidden_blocker else "included"}
    save_new(output / "result.json", result)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=Path, required=True)
    p.add_argument("--target", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--known-hidden-blocker", action="store_true",
                   help="Explicitly separate the inherited hidden music teardown blocker; never report it as passed")
    a = p.parse_args()
    print(json.dumps(run(a.source, a.target, a.output, a.known_hidden_blocker), ensure_ascii=False))
