"""Execute exact Cargo artifacts on owned Desktop/Job, preserving every attempt."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import re
import time
from native_process import Native


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cargo-log", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--filter", default="")
    args = parser.parse_args()
    args.cargo_log = args.cargo_log.resolve(strict=True)
    args.workspace = args.workspace.resolve(strict=True)
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    hashes = {p.relative_to(args.workspace).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
              for p in sorted(args.workspace.rglob("*")) if p.is_file() and p.suffix in (".rs", ".toml", ".lock")}
    artifacts = []
    for line in args.cargo_log.read_text(encoding="utf-8-sig").splitlines():
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if record.get("reason") == "compiler-artifact" and record.get("profile", {}).get("test") and record.get("executable"):
            item = (record["target"]["name"], Path(record["executable"]))
            if item not in artifacts:
                artifacts.append(item)
    if args.filter:
        artifacts = [(name, exe) for name, exe in artifacts if name.startswith("harbor_") and name not in ("harbor_widget_layout", "harbor_countdown_days", "harbor_calendar_widget")]
    if not artifacts:
        raise RuntimeError("No exact test artifacts in Cargo output")
    results = []
    for index, (name, exe) in enumerate(artifacts):
        evidence = args.out / f"{index:02}-{name}"
        evidence.mkdir()
        runtime_home = os.environ.get("RUSTUP_HOME") or os.environ.get("CARGO_HOME")
        if not runtime_home:
            raise RuntimeError("Owned short QA TEMP requires the installed toolchain/cache home")
        runtime_owner = Path(runtime_home).resolve(strict=True).parent / ".harbor-qa" / "h51"
        if runtime_owner.is_relative_to(args.workspace) or args.workspace.is_relative_to(runtime_owner):
            raise RuntimeError("Owned QA TEMP must remain outside frozen source")
        runtime_temp = runtime_owner / hashlib.sha256(str(args.out).encode("utf-8")).hexdigest()[:16] / str(index)
        if len(str(runtime_temp).encode("utf-16le")) // 2 > 90:
            raise RuntimeError("Owned QA TEMP carrier is too long for original deep ShellLink fixtures")
        runtime_temp.mkdir(parents=True, exist_ok=False)
        env = dict(os.environ, LOCALAPPDATA=str(evidence / "profile"),
                   TEMP=str(runtime_temp), TMP=str(runtime_temp),
                   HARBOR_D08_EVIDENCE=str(evidence), HARBOR_BATCH_STAGE_DIRECTORY=str(evidence), HARBOR_STYLE42_OUTPUT=str(evidence / "pixels"))

        command = [str(exe), "--test-threads=2", "--nocapture"]
        if args.filter:
            command.append(args.filter)
        started = time.monotonic()
        row = dict(name=name, executable=str(exe), sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
                   command=command, log=str(evidence / "stdout-stderr.log"), timeout_seconds=120)
        process = None
        try:
            process = Native(command, args.workspace, env=env, prefix="HarborAlmanacQA-", log=evidence / "stdout-stderr.log")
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
        log = (evidence / "stdout-stderr.log").read_text(encoding="utf-8", errors="replace") if (evidence / "stdout-stderr.log").exists() else ""
        matches = re.findall(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored", log)
        if matches:
            match = matches[-1]
            row.update(test_result=match[0], passed=int(match[1]), failed=int(match[2]), ignored=int(match[3]))
        row["success"] = row.get("exit_code") == 0 and row.get("natural") is True and row.get("job_active_processes") == 0 and row.get("desktop_closed") is True and row.get("failed", 1) == 0
        (evidence / "receipt.json").write_text(json.dumps(row, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        results.append(row)
        print(json.dumps({key: row.get(key) for key in ("name", "passed", "failed", "ignored", "exit_code", "natural", "job_active_processes", "success", "error")}), flush=True)
        if not row["success"]:
            print(log[-5000:], flush=True)
    after = {p.relative_to(args.workspace).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
             for p in sorted(args.workspace.rglob("*")) if p.is_file() and p.suffix in (".rs", ".toml", ".lock")}
    result = dict(source_hashes=hashes, source_unchanged=hashes == after, results=results,
                  passed=sum(r.get("passed", 0) for r in results), failed=sum(r.get("failed", 0) for r in results),
                  ignored=sum(r.get("ignored", 0) for r in results), artifacts=len(results),
                  success=hashes == after and all(r["success"] for r in results))
    (args.out / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return 0 if result["success"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
