"""Replay six public run entry points on an owned Desktop/Job per component."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import time
from native_process import Native


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--temp", type=Path, required=True)
    args = parser.parse_args()
    args.executable = args.executable.resolve(strict=True)
    args.workspace = args.workspace.resolve(strict=True)
    args.out = args.out.resolve()
    args.temp = args.temp.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    args.temp.mkdir(parents=True, exist_ok=False)
    exe_hash = hashlib.sha256(args.executable.read_bytes()).hexdigest()
    rows = []
    for index, name in enumerate(["clock", "almanac", "pomodoro", "subtasks", "series", "moments"]):
        evidence = args.out / name
        evidence.mkdir()
        temp = args.temp / str(index)
        temp.mkdir()
        env = dict(os.environ, LOCALAPPDATA=str(temp / "profile"), TEMP=str(temp), TMP=str(temp))
        command = [str(args.executable), name, str(evidence / "rounds.json")]
        row = dict(name=name, executable=str(args.executable), sha256=exe_hash,
                   command=command, log=str(evidence / "native.log"), timeout_seconds=120)
        process = None
        started = time.monotonic()
        try:
            # Do not override the production app's first ShowWindow. The desktop
            # itself is private and never selected as the user's input desktop.
            process = Native(command, args.workspace, env=env, log=evidence / "native.log", hidden=False)
            row["exit_code"] = process.wait(120)
        except Exception as error:
            row["error"] = repr(error)
        finally:
            if process is not None:
                try:
                    row.update(process.close())
                except Exception as error:
                    row["cleanup_error"] = repr(error)
        row["elapsed_seconds"] = round(time.monotonic() - started, 3)
        row["success"] = (row.get("exit_code") == 0 and row.get("natural") is True
                          and row.get("job_active_processes") == 0 and row.get("desktop_closed") is True
                          and (evidence / "rounds.json").is_file())
        (evidence / "receipt.json").write_text(json.dumps(row, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        rows.append(row)
        print(json.dumps({k: row.get(k) for k in ("name", "exit_code", "natural", "job_active_processes", "success", "error")}), flush=True)
    result = dict(success=all(r["success"] for r in rows), rows=rows,
                  script_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                  native_process_sha256=hashlib.sha256(Path(__file__).with_name("native_process.py").read_bytes()).hexdigest())
    (args.out / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return 0 if result["success"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
