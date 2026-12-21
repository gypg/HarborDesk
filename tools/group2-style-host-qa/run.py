"""Same-source D08-host build, complete Rust and owned native stages for cumulative51."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
PACKAGES = ("harbor-settings-panel", "harbor-clock-widget", "harbor-widget-style", "harbor-widget-layout")


def inventory(source):
    return {p.relative_to(source).as_posix(): {"sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "bytes": p.stat().st_size}
            for p in sorted(source.rglob("*")) if p.is_file() and "__pycache__" not in p.parts and p.suffix != ".pyc"}


def save(path, data):
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def cargo_path(explicit):
    if explicit:
        return str(Path(explicit).resolve(strict=True))
    # Cumulative QA redirects USERPROFILE; RUSTUP_HOME retains the toolchain.
    root = os.environ.get("RUSTUP_HOME")
    if root:
        candidate = Path(root) / "toolchains/stable-x86_64-pc-windows-msvc/bin/cargo.exe"
        if candidate.is_file():
            return str(candidate)
    resolved = shutil.which("cargo")
    if resolved:
        return resolved
    raise RuntimeError("cargo executable missing; supply --cargo or RUSTUP_HOME")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("build", "regression", "docs", "native", "root-tests"))
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--target", type=Path)
    parser.add_argument("--cargo")
    parser.add_argument("--product", type=Path)
    parser.add_argument("--mode", choices=("actions", "restore", "clock", "contract", "settings", "dock", "cas", "instances"))
    args = parser.parse_args()
    source = args.source.resolve(strict=True)
    stage_directory = os.environ.get("HARBOR_BATCH_STAGE_DIRECTORY")
    out = args.out or (Path(stage_directory)/"host-current-1" if stage_directory else None)
    if out is None:
        parser.error("--out or HARBOR_BATCH_STAGE_DIRECTORY is required")
    out = out.resolve()
    target = args.target or (Path(os.environ["CARGO_TARGET_DIR"]) if "CARGO_TARGET_DIR" in os.environ else None)
    if target is None:
        parser.error("--target or external CARGO_TARGET_DIR is required")
    target = target.resolve()
    if out.is_relative_to(source) or target.is_relative_to(source):
        parser.error("QA output and target must be outside source")
    out.mkdir(parents=True, exist_ok=False)
    before = inventory(source)
    save(out/"source-before.json", before)
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_BUILD_JOBS="1", RUST_TEST_THREADS="2", PYTHONDONTWRITEBYTECODE="1")
    row = {"stage":args.stage,"mode":args.mode,"source":str(source),"target":str(target),"cargo_jobs":1,"test_threads":2}
    started = time.monotonic()
    try:
        if args.stage == "native":
            from native_process import Native
            if args.mode is None:
                raise RuntimeError("native requires --mode")
            exe = target/"debug/harbor-d08-host-qa.exe"
            if args.mode == "dock":
                if args.product is None:
                    raise RuntimeError("dock requires --product with current assembled Dock")
                env["HARBOR_HOST_DOCK_EXE"] = str(args.product.resolve(strict=True))
                row["product_sha256"] = hashlib.sha256(args.product.read_bytes()).hexdigest()
            temp = out/"runtime"
            temp.mkdir()
            env.update(LOCALAPPDATA=str(temp/"profile"), TEMP=str(temp), TMP=str(temp), HARBOR_BATCH_STAGE_DIRECTORY=str(out))
            command = [str(exe), args.mode, str(out/"native.json")]
            row.update(command=command, executable_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), timeout_seconds=120)
            process = None
            try:
                process = Native(command, source, env=env, log=out/"stdout-stderr.log", hidden=False)
                row["exit_code"] = process.wait(120)
            finally:
                if process:
                    row.update(process.close())
            row["success"] = (row.get("exit_code") == 0 and row.get("natural") is True
                and row.get("job_active_processes") == 0 and row.get("desktop_closed") is True and (out/"native.json").is_file())
        else:
            cargo = cargo_path(args.cargo)
            packages = [part for name in PACKAGES for part in ("-p", name)]
            manifest = source/"Cargo.toml"
            command = [cargo, "build", "--manifest-path", str(source/"tools/group2-style-host-qa/Cargo.toml"), "--offline", "--locked", "--jobs", "1"]
            if args.stage in ("regression", "root-tests"):
                command = [cargo,"test","--manifest-path",str(manifest),"--offline","--locked","--jobs","1","--no-run","--all-targets","--message-format=json", *(packages if args.stage=="regression" else ["-p","harbor-dock-preview"])]
            elif args.stage == "docs":
                command = [cargo,"test","--manifest-path",str(manifest),"--offline","--locked","--jobs","1","--doc",*packages,"--","--test-threads=2"]
            row["command"] = command
            with (out/"cargo.log").open("xb") as log:
                row["exit_code"] = subprocess.run(command,cwd=source,env=env,stdout=log,stderr=subprocess.STDOUT,check=False).returncode
            row["success"] = row["exit_code"] == 0
            if row["success"] and args.stage in ("regression", "root-tests"):
                tests = [sys.executable,"-B",str(HERE/"artifacts.py"),"--cargo-log",str(out/"cargo.log"),"--workspace",str(source),"--out",str(out/"tests")]
                row["test_runner_exit_code"] = subprocess.run(tests,cwd=source,env=env,check=False).returncode
                details = json.loads((out/"tests/result.json").read_bytes())
                row.update(tests={k:details[k] for k in ("passed","failed","ignored","artifacts")})
                row["success"] = row["test_runner_exit_code"] == 0 and details["success"]
            if row["success"] and args.stage == "build":
                row["executable_sha256"] = hashlib.sha256((target/"debug/harbor-d08-host-qa.exe").read_bytes()).hexdigest()
    except Exception as error:
        row.update(error=repr(error), success=False)
    after = inventory(source)
    row.update(source_unchanged=before==after, source_files=len(before), elapsed_seconds=round(time.monotonic()-started,3))
    row["success"] = row.get("success",False) and row["source_unchanged"]
    save(out/"receipt.json",row)
    print(json.dumps(row,ensure_ascii=False),flush=True)
    return 0 if row["success"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
