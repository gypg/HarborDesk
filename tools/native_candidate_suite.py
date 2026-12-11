"""Collect independent native checks on fresh private desktops; pin evidence to the supplied binary."""

import concurrent.futures
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

TOOLS = Path(__file__).resolve().parent


def run_cases(exe, previous, out, cases):
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    out.mkdir(exist_ok=False)
    def run(name):
        script, *args = cases[name]
        start = time.monotonic()
        with (out / f"{name}.json").open("xb") as stdout, (out / f"{name}.err").open("xb") as stderr:
            result = subprocess.run([sys.executable, "-X", "utf8", str(TOOLS / script), str(exe), *map(str, args)],
                                    cwd=TOOLS.parent, env=dict(os.environ, PYTHONUTF8="1", PYTHONOPTIMIZE=""),
                                    timeout=240, creationflags=subprocess.CREATE_NO_WINDOW, stdout=stdout, stderr=stderr)
        # All cases must finish, providing independent diagnostics even if one fails.
        evidence = False
        error = None
        if not result.returncode:
            try:
                report = json.loads((out / f"{name}.json").read_bytes().decode("utf8"))
                evidence = isinstance(report, dict) and report.get("exe_sha256") == sha
                if not evidence:
                    error = 'report does not identify the supplied executable'
            except (ValueError, UnicodeError) as exc:
                error = f'invalid JSON report: {exc}'
        print(f"{name}: {'PASS' if evidence else 'FAIL'}", flush=True)
        row = {"passed": evidence, "exit_code": result.returncode, "wall_seconds": round(time.monotonic() - start, 3)}
        if error: row['report_error'] = error
        return row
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
