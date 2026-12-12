"""Run all preview45 delivery stages under one exact carrier/input identity."""
from __future__ import annotations
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import traceback
from config import PRODUCT, ROLLBACK, inventory, need, write_json, sha, tree_digest, product_identity

HERE = Path(__file__).resolve().parent
COPY = HERE.parents[1]


def main(out: Path) -> bool:
    out = out.resolve()
    need(not out.exists() and out.parent.is_dir(), "batch requires fresh private QA directory")
    out.mkdir()
    files = inventory(COPY)
    proof = product_identity(PRODUCT, ROLLBACK)
    write_json(out / "input.json", dict(schema=1, kind="preview45_single_complete_input",
        carrier_files=files, carrier_tree=tree_digest(files), product=str(PRODUCT), rollback=str(ROLLBACK),
        product_verified_sha256=sha(PRODUCT / "verified.json"),
        rollback_verified_sha256=sha(ROLLBACK / "verified.json"), source_tree=proof["tree"]))
    (out / "d").mkdir()
    commands = [
        ("pair", "pair.py", [str(PRODUCT), str(ROLLBACK), str(out / "p")]),
        ("menu_preferences_restart", "extra_checks.py", [str(out / "x")]),
        ("package", "package.py", [str(PRODUCT), str(ROLLBACK), str(out / "d"), str(out / "k")]),
        ("extracted_gui", "verify_gui.py", [str(out / "d/HarborDock-preview45-44-trial-1.zip"),
            str(out / "k/trial-verification/verified.json"), str(out / "g")]),
        ("archives", "prepare_archives.py", [str(out / "d"), str(out / "k/source-archive.json"), str(out / "a")]),
    ]
    stages = []
    passed = False
    try:
        for label, script, arguments in commands:
            need(inventory(COPY) == files, "carrier changed before stage: " + label)
            command = [sys.executable, "-B", "-X", "utf8", str(HERE / script), *arguments]
            start = time.monotonic()
            environment = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
            with (out / (label + ".stdout.log")).open("xb") as stdout, (out / (label + ".stderr.log")).open("xb") as stderr:
                process = subprocess.Popen(command, cwd=out, env=environment, stdout=stdout, stderr=stderr,
                    creationflags=subprocess.CREATE_NO_WINDOW)
                while process.poll() is None:
                    need(time.monotonic() - start < 900, "stage outer timeout: " + label)
                    time.sleep(0.2)
            row = dict(stage=label, command=command, pid=process.pid, exit_code=process.returncode,
                elapsed_seconds=round(time.monotonic()-start,3), carrier_unchanged=inventory(COPY)==files)
            stages.append(row)
            write_json(out / (label + "-stage.json"), row)
            print(json.dumps(row, ensure_ascii=False), flush=True)
            need(process.returncode == 0 and row["carrier_unchanged"], "stage failed: " + label)
        write_json(out / "stages.json", stages)
        from record_delivery import main as seal
        seal(out, out / "seal")
        passed = True
    except Exception as error:
        write_json(out / "batch-failure.json", dict(passed=False, error_type=type(error).__name__,
            error=str(error), stages=stages, carrier_unchanged=inventory(COPY)==files))
        (out / "batch-failure.local.txt").write_text(traceback.format_exc(),encoding="utf-8")
    print(json.dumps(dict(passed=passed, out=str(out)),ensure_ascii=False),flush=True)
    return passed


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out",type=Path)
    raise SystemExit(0 if main(parser.parse_args().out) else 1)
