"""Cumulative calendar48 carrier; called later by the existing private Desktop/Job runner."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

PASS = "PASS calendar48: 114-test module input, 32 theme/board cases, 16 queued closes, 16 timeline/32 material readbacks and two-process restart"
NATIVE = [
    "calendar48: 8 themes x 4 views; real axis coordinate double-click; 5 saved zoom choices with child bounds; create/edit/complete recurrence; clock correction/draft/conflict/restart; 8 queued SC_CLOSE natural WM_QUIT PASS",
    "calendar48 PASS",
]
STYLE = [
    "calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed",
    "calendar48 PASS",
]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, value):
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def verify_protocol(stdout, expected):
    require(stdout.decode("utf8").splitlines() == expected, "Calendar native output protocol changed")


def ppm(path, exact_rgb=None):
    data = path.read_bytes()
    header = data.split(b"\n", 3)
    require(len(header) == 4 and header[0] == b"P6" and header[2] == b"255", "Invalid GDI PPM header")
    dimensions = header[1].split()
    require(len(dimensions) == 2, "Invalid GDI PPM dimensions")
    width, height = map(int, dimensions)
    require(32 <= width <= 8192 and 32 <= height <= 8192 and len(header[3]) == width * height * 3,
            "Invalid GDI pixel count")
    pixels = {header[3][i:i + 3] for i in range(0, len(header[3]), 3)}
    colors = len(pixels)
    if exact_rgb is None:
        require(colors > 8, "Empty/flat native timeline/glass GDI readback: " + path.name)
    else:
        require((width, height) == (192, 128), "Unexpected material GDI dimensions")
        require(pixels == {bytes(exact_rgb)}, "Native solid/color-key RGB mismatch: " + path.name)
    return dict(name=path.name, sha256=sha(path), bytes=len(data), width=width, height=height,
                distinct_colors=colors, expected_flat_rgb=exact_rgb)


def readbacks(directory, axis):
    paths = sorted(directory.glob("*.ppm"))
    if axis:
        expected = {f"theme-{theme}-{view}.ppm" for theme in range(8) for view in (1, 2)}
        require({x.name for x in paths} == expected, "Exactly sixteen timeline GDI readbacks required")
    else:
        require(len(paths) == 32, "Exactly thirty-two calendar material readbacks required")
        groups = {}
        for p in paths:
            label, material = p.stem.rsplit("-material-", 1)
            require(material in ("0", "1", "2", "3"), "Unknown material slot")
            groups.setdefault(label, set()).add(material)
        require(len(groups) == 8 and all(x == {"0", "1", "2", "3"} for x in groups.values()),
                "Eight complete four-material groups required")
        require(set(groups) == {f"calendar-{theme}" for theme in range(8)},
                "Exactly eight known calendar theme groups required")
    rows = []
    for path in paths:
        exact_rgb = None
        if not axis:
            label, material = path.stem.rsplit("-material-", 1)
            theme = int(label.removeprefix("calendar-"))
            if material == "2":
                # This captures the shared background paint path, before the
                # subsequent panelColor edit in verify_materials. Defaults are
                # black for theme 2 and 0x2c2c2e for the remaining themes.
                exact_rgb = [0, 0, 0] if theme == 2 else [44, 44, 46]
            elif material == "3":
                # The native no-material backend paints its exact COLOR_KEY.
                exact_rgb = [1, 2, 3]
            else:
                require(path.read_bytes().split(b"\n", 3)[1] == b"192 128",
                        "Unexpected material GDI dimensions")
        rows.append(ppm(path, exact_rgb))
    if not axis:
        for label in groups:
            hashes = {row["sha256"] for row in rows if row["name"].startswith(label + "-material-")}
            require(len(hashes) == 4, "Four native material pixel arrays must differ: " + label)
    return rows


def restart_files(directory):
    files = {p.name: sha(p) for p in directory.iterdir() if p.is_file()}
    required = {"tasks-v1.json", "task-series-v1.json", "calendar-schedule-v1.json"}
    require(required.issubset(files), "Restart must include shared task, series and schedule bytes")
    return files


def main(exe):
    source = Path(__file__).resolve().parents[2]
    stage = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    require(not stage.is_relative_to(source) and not target.is_relative_to(source), "QA/target must be external")
    require(os.environ.get("HARBOR_ALMANAC_QA_DESKTOP"), "Existing private Desktop/Job runner required")
    exe = exe.resolve(strict=True)
    calendar = target / "debug/examples/calendar48.exe"
    require(calendar.is_file(), "Build this frozen source's calendar48 example first")
    original = {str(p): sha(p) for p in (exe, calendar)}
    root = stage / "c48"
    require(not root.exists(), "Fresh native calendar48 directory required")
    root.mkdir()
    images, materials, restart = (root / name for name in ("axis", "materials", "restart"))
    restart.mkdir()
    env = dict(os.environ, HARBOR_CALENDAR48_OUTPUT=str(images), HARBOR_STYLE42_OUTPUT=str(materials))
    processes = []

    def execute(label, args, expected, timeout):
        command = [str(calendar), *map(str, args)]
        started = time.monotonic()
        process = subprocess.Popen(command, cwd=source, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
        forced = False
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            forced = True
            process.kill()
            stdout, stderr = process.communicate(timeout=30)
        (root / (label + ".stdout.log")).write_bytes(stdout)
        (root / (label + ".stderr.log")).write_bytes(stderr)
        row = dict(command=command, pid=process.pid, exit_code=process.returncode, natural_exit=not forced,
                   forced_cleanup=forced, elapsed_seconds=round(time.monotonic() - started, 3))
        processes.append(row)
        save(root / (label + ".process.json"), row)
        require(not forced and process.returncode == 0 and not stderr,
                "Calendar48 child failed; original child logs retained: " + label)
        verify_protocol(stdout, expected)

    try:
        execute("native", ["--check"], NATIVE, 150)
        axis = readbacks(images, axis=True)
        execute("style", ["--style-check"], STYLE, 150)
        material = readbacks(materials, axis=False)
        execute("seed", ["--process-seed", restart], ["calendar48 PASS"], 60)
        before = restart_files(restart)
        execute("restart", ["--process-read", restart], ["calendar48 PASS"], 60)
        after = restart_files(restart)
        require(before == after, "Independent restart changed persistent bytes")
        require(all(sha(Path(p)) == value for p, value in original.items()), "Native input binary changed")
        save(stage / "calendar48-native-verified.json", dict(schema=1, passed=True,
            kind="actual_cumulative_calendar48_example", product_sha256=original[str(exe)],
            example_sha256=original[str(calendar)], processes=processes,
            theme_board_cases=32, queued_natural_closes=16, saved_scales=[75, 100, 125, 150, 200],
            timeline_readbacks=axis, material_readbacks=material, restart_before=before, restart_after=after,
            physical_visual_qualification="pending original field conditions"))
        print(PASS, flush=True)
    except Exception as error:
        save(root / "failure.json", dict(passed=False, error=repr(error), processes=processes,
                                        original_logs_preserved=True))
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    main(parser.parse_args().exe)
