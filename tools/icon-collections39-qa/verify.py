""".39 专属 Job 构建/测试入口；每次执行产生独占目录，保存完整首失败日志。"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import time

from run import run


def compile_inputs(copy: Path) -> dict[str, str]:
    return {path.relative_to(copy).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(copy.rglob("*")) if path.is_file()
            and (path.relative_to(copy).parts[0] == "crates" or path.name in ("Cargo.toml", "Cargo.lock"))}


def verify(context: Path, phase: str, attempt: str) -> dict:
    config = json.loads(context.read_text("utf-8-sig"))
    root = Path(config["run"]).resolve(strict=True)
    copy = Path(config["copy"]).resolve(strict=True)
    compiler = Path(config["compiler"]).resolve(strict=True)
    linker = compiler.parents[1] / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
    if not linker.is_file():
        raise ValueError(f"缺少 bundled LLD：{linker}")
    if not re.fullmatch(r"[a-zA-Z0-9_-]+", attempt):
        raise ValueError("attempt 须为普通名称")
    output = root / f"{phase}-{attempt}"
    env = os.environ.copy()
    env.update(CARGO_HOME=config["cargo_home"], CARGO_TARGET_DIR=config["target"],
               CARGO_BUILD_JOBS="2", RUST_TEST_THREADS="2", RUSTC=str(compiler),
               RUSTDOC=str(compiler.with_name("rustdoc.exe")),
               CARGO_ENCODED_RUSTFLAGS="\x1f".join(["-C", f"linker={linker}", "-C", "linker-flavor=lld-link"]),
               VSCMD_SKIP_SENDTELEMETRY="1", CARGO_TERM_COLOR="never")
    for name in ("RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"):
        env.pop(name, None)
    if phase in ("native", "dock-native"):
        exe = Path(config["target"]) / ("debug/organizer39.exe" if phase == "native" else "debug/HarborDock.exe")
        arguments = None
        timeout = 90
    else:
        exe = Path(config["cargo"])
        common = ["--locked", "--offline", "-j2"]
        commands = {
            "test": ["test", *common, "-p", "harbor-icon-collections", "--", "--test-threads=2"],
            "build": ["build", *common, "-p", "harbor-icon-collections", "--bin", "organizer39"],
            "dock-test": ["test", *common, "-p", "harbor-dock-preview", "actions::tests::native_panels_have_unique_stable_commands", "--", "--exact", "--test-threads=2"],
            "dock-build": ["build", *common, "-p", "harbor-dock-preview"],
        }
        arguments = commands[phase]
        timeout = 900
    before_inputs = compile_inputs(copy)
    started = time.monotonic()
    result = run(exe, output, timeout, arguments=arguments, cwd=copy if arguments else None, env=env)
    after_inputs = compile_inputs(copy)
    (output / "compile_inputs.json").write_text(json.dumps(before_inputs, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    result.update(phase=phase, attempt=attempt, elapsed_seconds=round(time.monotonic()-started, 3),
                  compile_inputs_preserved=before_inputs == after_inputs,
                  compile_inputs_sha256=hashlib.sha256("".join(f"{name}\0{digest}\n" for name, digest in before_inputs.items()).encode("utf-8")).hexdigest(),
                  compiler_sha256=hashlib.sha256(compiler.read_bytes()).hexdigest(),
                  linker_sha256=hashlib.sha256(linker.read_bytes()).hexdigest(),
                  selected_env={key: env[key] for key in ("CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_BUILD_JOBS", "RUST_TEST_THREADS", "RUSTC", "CARGO_ENCODED_RUSTFLAGS")})
    result["passed"] = result["passed"] and result["compile_inputs_preserved"]
    stdout = (output / "stdout.txt").read_text("utf-8", errors="replace")
    results = re.findall(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored;", stdout)
    result["rust_test_summaries"] = [dict(status=status, passed=int(passed), failed=int(failed), ignored=int(ignored)) for status, passed, failed, ignored in results]
    (output / "verification.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--context", type=Path, required=True)
    parser.add_argument("--phase", choices=["test", "build", "native", "dock-test", "dock-build", "dock-native"], required=True)
    parser.add_argument("--attempt", required=True)
    args = parser.parse_args()
    result = verify(args.context, args.phase, args.attempt)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    raise SystemExit(0 if result["passed"] else 1)
