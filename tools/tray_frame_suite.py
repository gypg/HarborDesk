"""Capture four Win32 tray layouts and inspect all 36 frames, including saved, missing and high-contrast items."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from native_widget_probe import digest
from p2_tray_visual import inspect


def check(exe, out):
    exe, out = exe.resolve(strict=True), out.resolve()
    out.mkdir(exist_ok=False)
    proof = {"exe_sha256": digest(exe), "layout_dpi": {}, "favorites": {}, "frames": {}}
    with tempfile.TemporaryDirectory(prefix="HarborTrayCapture-") as tmp:
        env = dict(os.environ, LOCALAPPDATA=tmp, PYTHONUTF8="1", PYTHONOPTIMIZE="")
        for label, option, dpis in (
            ("base", "--tray-frames", (96, 144)),
            ("extra", "--tray-display-frames", (120, 192)),
        ):
            raw = out / label
            with (out / f"{label}.log").open("xb") as log:
                subprocess.run(
                    [exe, option, raw],
                    env=env,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    check=True,
                    timeout=80,
                )
            images = list(raw.glob("*.bmp"))
            assert len(images) == 18
            proof["frames"].update({p.name: digest(p) for p in sorted(images)})
            proof["layout_dpi"].update(inspect(raw, out / (label + "-png"), dpis))
            cmd = [
                sys.executable,
                "-B",
                "-X",
                "utf8",
                str(Path(__file__).with_name("tray_favorites_pixels.py")),
                str(raw),
                str(out / (label + "-favorites")),
            ]
            if label == "extra":
                cmd.append("--display")
            with (out / f"{label}-pixels.err").open("xb") as log:
                measured = subprocess.check_output(cmd, env=env, stderr=log, timeout=60)
            proof["favorites"][label] = json.loads(measured.decode("utf8"))
    assert (
        set(proof["layout_dpi"]) == {"96", "120", "144", "192"}
        and len(proof["frames"]) == 36
    )
    proof["provider"] = (
        "controlled MSAA display names; real Win32 controls; isolated temporary bookmark files"
    )
    proof["contrast"] = (
        "window-local system-color branch, without changing the global Windows theme"
    )
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("out", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.out), indent=2, ensure_ascii=False))
