"""D07 recovery stages: immutable inputs, external target/profile/logs and private Job/Desktop."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CRATES = ["harbor-control-center", "harbor-tray-bridge", "harbor-tray-favorites", "harbor-radio-panel"]


def inventory(root):
    return {p.relative_to(root).as_posix(): {"sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "bytes": p.stat().st_size}
            for p in sorted(root.rglob("*")) if p.is_file() and "__pycache__" not in p.parts}


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", type=Path, default=ROOT)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--target", type=Path, required=True)
    parser.add_argument("--stage", dest="action", required=True, choices=["tests", "docs", "build", "native", "observe", "bridge", "replay", "production", "default-build"])
    parser.add_argument("--features", action="store_true")
    args = parser.parse_args()
    source, out, target = (p.resolve() for p in (args.source, args.out, args.target))
    assert source.is_dir() and source != out and source != target
    assert not out.is_relative_to(source) and not target.is_relative_to(source)
    out.mkdir(parents=True, exist_ok=False)
    before = inventory(source)
    local_runner = source / "tools/group2-device-qa/private_process.py"
    spec = importlib.util.spec_from_file_location("d07_private_desktop", local_runner)
    private = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(private)
    env = {"CARGO_HOME": r"C:\Users\GYP\.cargo", "RUSTUP_HOME": r"C:\Users\GYP\.rustup"}
    toolchain = Path(subprocess.check_output(["rustc", "--print", "sysroot"], env={**os.environ, **env}, text=True, timeout=30).strip())
    linker = toolchain / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
    assert linker.is_file()
    env.update({"CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": str(linker), "CARGO_BUILD_JOBS": "1", "CARGO_INCREMENTAL": "0", "RUSTFLAGS": "-C linker-flavor=lld-link",
                "RUSTUP_TOOLCHAIN": toolchain.name, "RUSTC": str(toolchain / "bin/rustc.exe"), "RUSTDOC": str(toolchain / "bin/rustdoc.exe")})
    cargo = str(toolchain / "bin/cargo.exe")
    command = [cargo, "test", "--offline", "--locked", "-j1"]
    for crate in CRATES:
        command += ["-p", crate]
    if args.features:
        command += ["--features", "harbor-control-center/d07-qa,harbor-tray-bridge/d07-qa"]
    if args.action == "tests":
        command += ["--all-targets", "--", "--test-threads=2"]
    elif args.action == "docs":
        command += ["--doc", "--", "--test-threads=2"]
    elif args.action == "build":
        command = [cargo, "build", "--offline", "--locked", "-j1", "-p", "harbor-control-center", "--features", "d07-qa", "--example", "d07-device"]
    elif args.action == "default-build":
        command = [cargo, "build", "--offline", "--locked", "-j1"]
        for crate in CRATES:
            command += ["-p", crate]
    else:
        executable = target / "debug/examples/d07-device.exe"
        assert executable.is_file()
        command = [str(executable), "--" + args.action, str(out / "observation.json")]
    extra = {"read_only_host": True} if args.action == "observe" else {}
    execution = private.run(source, target, out, 600 if args.action in ("tests", "docs", "build", "default-build") else 60,
                            command=command, extra_env=env, idle_timeout=180, **extra)
    after = inventory(source)
    changed = [n for n in sorted(set(before) | set(after)) if before.get(n) != after.get(n)]
    result = {"schema": 1, "source": str(source), "source_tree_sha256": digest(before), "source_files": len(before),
              "target": str(target), "action": args.action, "features": args.features, "command": command,
              "linker": str(linker), "linker_sha256": hashlib.sha256(linker.read_bytes()).hexdigest(),
              "execution": execution, "changed_during_execution": changed}
    result["passed"] = bool(execution.get("exit_code") == 0 and execution.get("natural_exit")
                            and execution.get("job_empty_before_close") and execution.get("isolation_checks_passed")
                            and not execution.get("cleanup_errors") and not changed)
    (out / "receipt.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf8")
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
