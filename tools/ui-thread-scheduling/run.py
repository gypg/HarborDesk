"""Build and run a small windowless owned-thread fixture; never launches Dock."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from analyze import read, write

HERE = Path(__file__).resolve().parent


def run(out):
    out = out.resolve()
    if out.is_relative_to(HERE.parents[1]):
        raise ValueError("fixture artifacts must be outside the working tree")
    out.mkdir(parents=True, exist_ok=False)
    tool_source = out / "tool-source"
    tool_source.mkdir()
    for name in ("fixture.cpp", "analyze.py", "run.py", "summarize.py", "test_scheduling.py", "README.md"):
        shutil.copyfile(HERE / name, tool_source / name)
    shutil.copyfile(HERE / "fixture.cpp", out / "fixture.cpp")
    stage = "toolchain"
    try:
        vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
        install = subprocess.check_output([str(vswhere), "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"], text=True, timeout=15).strip()
        if not install:
            raise ValueError("local MSVC toolchain not found")
        dev = Path(install) / "Common7/Tools/VsDevCmd.bat"
        # Pass cmd's command line directly: list2cmdline backslash-escapes quotes,
        # whereas cmd /s /c needs the literal nested quote pair around the batch path.
        command = f'cmd.exe /d /s /c ""{dev}" -no_logo -arch=x64 -host_arch=x64 >nul && set"'
        setup = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=25, check=True)
        env = {name.upper(): value for name, value in os.environ.items()}
        for line in setup.stdout.decode("mbcs", errors="strict").splitlines():
            name, sep, value = line.partition("=")
            if name and sep:
                env[name.upper()] = value
        compiler = shutil.which("cl.exe", path=env.get("PATH"))
        if not compiler:
            raise ValueError("MSVC compiler missing from local toolchain environment")
        stage = "compile"
        with (out / "build.log").open("xb") as log:
            subprocess.run([compiler, "/nologo", "/O2", "/EHsc", "/std:c++17", "/W4", "/D_WIN32_WINNT=0x0A00", "fixture.cpp", "/Fe:fixture.exe", "/Fo:fixture.obj", "/link", "/INCREMENTAL:NO"], cwd=out, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=60, check=True)
        stage = "native_fixture"
        with (out / "native.jsonl").open("xb") as stdout, (out / "native.err").open("xb") as stderr:
            native = subprocess.run([str(out / "fixture.exe")], cwd=out, stdout=stdout, stderr=stderr, timeout=20)
        if native.returncode:
            raise ValueError(f"fixture returned {native.returncode}")
        stage = "strict_readback"
        report = read(out / "native.jsonl")
        write(out / "report.json", report)
        stage = "offline_tests"
        with (out / "unit-tests.log").open("xb") as log:
            tests = subprocess.run([sys.executable, "-B", "-X", "utf8", "-m", "unittest", "discover", "-s", str(HERE), "-p", "test_scheduling.py", "-v"], cwd=HERE, stdout=log, stderr=subprocess.STDOUT, timeout=20)
        if tests.returncode:
            raise ValueError("offline tests failed")
        receipt = {"schema": 1, "result": report["result"], "native_exit_code": native.returncode, "offline_test_exit_code": tests.returncode,
                   "fixture_sha256": hashlib.sha256((out / "fixture.exe").read_bytes()).hexdigest(),
                   "source_sha256": hashlib.sha256((out / "fixture.cpp").read_bytes()).hexdigest(),
                   "physical_screen_used": False, "dock_launched": False, "etw_sessions_started": 0,
                   "source_files": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in tool_source.iterdir()}}
        write(out / "receipt.json", receipt)
        print(json.dumps({"result": report["result"], "capabilities": report["capabilities"], "native_exit_code": native.returncode}))
        return 0
    except Exception as exc:
        write(out / "failure.json", {"schema": 1, "stage": stage, "error_type": type(exc).__name__, "returncode": getattr(exc, "returncode", None), "passed": False})
        print(json.dumps({"result": "FAILED", "stage": stage, "error_type": type(exc).__name__}), file=sys.stderr)
        return 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    raise SystemExit(run(args.new_output))
