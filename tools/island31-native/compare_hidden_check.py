"""Compare the inherited hidden music self-check with bounded, owned cleanup.

The receipt distinguishes an operation timeout from cleanup failure. A PASS
requires natural exit with code zero. Shutdown/cleanup never turns FAIL to PASS.
"""
import sys
sys.dont_write_bytecode = True
import argparse
import ctypes as c
import json
from pathlib import Path
import time
from ctypes import wintypes as w
from native_smoke import Session, profile, require, save_new, validate_inputs


def compare(exe, previous, expected, old_expected, output):
    validate_inputs(exe, expected, previous, old_expected)
    output = Path(output).resolve()
    output.mkdir(parents=True, exist_ok=False)
    results = []
    for name, product, digest in (("old30", previous, old_expected), ("new31", exe, expected)):
        root = output / name
        root.mkdir()
        result = {"name": name, "exe_sha256": digest, "result": "FAIL", "operation": "--music-check"}
        s = Session(product, ["--music-check"], profile(root / "profile"), (root / "stdout", root / "stderr"))
        start = time.monotonic()
        try:
            with s:
                while s.native.WaitForSingleObject(s.proc.process, 250) == 258:
                    s.guard()
                    if time.monotonic() - start >= 25:
                        result["operation_outcome"] = "timeout_25s_before_natural_exit"
                        raise RuntimeError("hidden_check_did_not_naturally_exit")
                code = w.DWORD()
                require(s.native.GetExitCodeProcess(s.proc.process, c.byref(code)), "hidden_check_exit_query_failed")
                result["exit_code"] = code.value
                result["operation_outcome"] = "natural_exit"
                require(code.value == 0, "hidden_check_nonzero")
                result["result"] = "PASS"
        except BaseException as error:
            result["failure"] = str(error)
        result["forced_owned_cleanup"] = bool(s.forced_cleanup)
        result["private_desktop_closed"] = s.desktop is None
        result["physical_foreground_unchanged"] = s.native.GetForegroundWindow() == s.foreground
        result["seconds"] = round(time.monotonic() - start, 3)
        text = (root / "stdout").read_text("utf-8")
        result["native_playback_marker_reached"] = "music-panel .23 native:" in text and "close PASS" in text
        save_new(root / "result.json", result)
        results.append(result)
    report = {"kind": "separate_inherited_hidden_check_comparison", "surface": "private_desktop_never_activated",
              "results": results}
    save_new(output / "result.json", report)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--exe-sha256", required=True)
    p.add_argument("--previous", type=Path, required=True)
    p.add_argument("--previous-sha256", required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    print(json.dumps(compare(a.exe, a.previous, a.exe_sha256, a.previous_sha256, a.output), ensure_ascii=False))
