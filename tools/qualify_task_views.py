"""Run the task/calendar candidate's native acceptance suite from a frozen or extracted EXE."""

import argparse
import concurrent.futures
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

TOOLS = Path(__file__).resolve().parent


def suite(exe, previous, out):
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    out.mkdir(exist_ok=False)
    cases = {
        "reminder": ("todo_views_smoke.py", "reminder"),
        "workflow": ("todo_views_smoke.py", "workflow", "--previous", previous, "--snapshot", out / "calendar-tasks.png"),
        "recovery": ("todo_data_recovery.py",),
        "calendar_link": ("calendar_task_link_smoke.py",),
        "placement": ("todo_placement_smoke.py", "--previous", previous),
        "keyboard": ("todo_keyboard_smoke.py", "--snapshot", out / "task-editor.png"),
        "calendar": ("calendar_restart_smoke.py", "--linked-tasks"),
        "calendar_geometry": ("widget_geometry_smoke.py", "calendar"),
        "all_geometry": ("widget_geometry_smoke.py", "todo"),
        "today_geometry": ("widget_geometry_smoke.py", "todo-today"),
        "resources": ("widget_resources_smoke.py", "--panel", "todo"),
    }
    def run(name):
        script, *args = cases[name]
        start = time.monotonic()
        with (out / f"{name}.json").open("xb") as stdout, (out / f"{name}.err").open("xb") as stderr:
            result = subprocess.run([sys.executable, "-X", "utf8", str(TOOLS / script), str(exe), *map(str, args)],
                                    cwd=TOOLS.parent, env=dict(os.environ, PYTHONUTF8="1", PYTHONOPTIMIZE=""),
                                    timeout=240, creationflags=subprocess.CREATE_NO_WINDOW, stdout=stdout, stderr=stderr)
        # All cases must finish, providing independent diagnostics even if one fails.
        evidence = False
        if not result.returncode:
            report = json.loads((out / f"{name}.json").read_bytes().decode("utf8"))
            evidence = report.get("exe_sha256") == sha
        print(f"{name}: {'PASS' if evidence else 'FAIL'}", flush=True)
        return {"passed": evidence, "exit_code": result.returncode, "wall_seconds": round(time.monotonic() - start, 3)}
    sha = hashlib.sha256(exe.read_bytes()).hexdigest()
    results = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        active = {pool.submit(run, n): n for n in cases if n != "resources"}
        for job in concurrent.futures.as_completed(active):
            results[active[job]] = job.result()
    # Keep GDI/USER and idle CPU sampling apart from this suite's UI stress.
    results["resources"] = run("resources")
    proof = {"exe_sha256": sha, "previous_sha256": hashlib.sha256(previous.read_bytes()).hexdigest(),
             "passed": all(v["passed"] for v in results.values()), "cases": results}
    (out / "summary.json").write_text(json.dumps(proof, indent=2) + "\n", encoding="utf8")
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("previous", type=Path, help="previous portable build, for rollback checks")
    p.add_argument("output", type=Path, help="new directory in an existing evidence root")
    a = p.parse_args()
    raise SystemExit(0 if suite(a.exe, a.previous, a.output)["passed"] else 1)
