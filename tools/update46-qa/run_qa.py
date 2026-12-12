"""Bounded own-process QA. Native controls use a hidden desktop; installation uses an owned temporary tree."""
from __future__ import annotations
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

QA = Path(__file__).resolve().parent
ROOT = QA.parent.parent
FINAL39_SHA256 = "129ebbeb40eeff8e2cb7e563cac2d9dcbb49f46e95ff2d32b4334fe06d40baad"
FINAL_ATTEMPT = QA / "f39b2"

def source_hashes(root=ROOT):
    files = [root / "Cargo.toml", root / "Cargo.lock"]
    for crate in ("app-preferences", "update-catalog", "update-installer", "update-panel"):
        files.extend(p for p in (root / "crates" / crate).rglob("*") if p.is_file())
    return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(files)}

def test_totals(text):
    rows = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", text)
    return {"passed": sum(int(r[0]) for r in rows), "failed": sum(int(r[1]) for r in rows), "ignored": sum(int(r[2]) for r in rows), "test_binaries": len(rows)}

class Job:
    def __init__(self):
        self.k = C.WinDLL("kernel32", use_last_error=True)
        self.k.CreateJobObjectW.argtypes = [C.c_void_p, W.LPCWSTR]
        self.k.CreateJobObjectW.restype = W.HANDLE
        self.k.SetInformationJobObject.argtypes = [W.HANDLE, C.c_int, C.c_void_p, W.DWORD]
        self.k.AssignProcessToJobObject.argtypes = [W.HANDLE, W.HANDLE]
        self.k.QueryInformationJobObject.argtypes = [W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.c_void_p]
        self.k.CloseHandle.argtypes = [W.HANDLE]
        class IO(C.Structure):
            _fields_ = [(n, C.c_ulonglong) for n in ("ro", "wo", "oo", "rt", "wt", "ot")]
        class Basic(C.Structure):
            _fields_ = [("process_time", C.c_longlong), ("job_time", C.c_longlong), ("flags", W.DWORD), ("min_ws", C.c_size_t), ("max_ws", C.c_size_t), ("active_limit", W.DWORD), ("affinity", C.c_size_t), ("priority", W.DWORD), ("scheduling", W.DWORD)]
        class Extended(C.Structure):
            _fields_ = [("basic", Basic), ("io", IO), ("process_mem", C.c_size_t), ("job_mem", C.c_size_t), ("peak_process", C.c_size_t), ("peak_job", C.c_size_t)]
        self.handle = self.k.CreateJobObjectW(None, None)
        if not self.handle:
            raise C.WinError(C.get_last_error())
        limit = Extended()
        limit.basic.flags = 0x2000  # KILL_ON_JOB_CLOSE, owned children only.
        if not self.k.SetInformationJobObject(self.handle, 9, C.byref(limit), C.sizeof(limit)):
            error = C.WinError(C.get_last_error())
            self.close()
            raise error

    def assign(self, process):
        if not self.k.AssignProcessToJobObject(self.handle, W.HANDLE(int(process._handle))):
            raise C.WinError(C.get_last_error())

    def active(self):
        class Accounting(C.Structure):
            _fields_ = [("user", C.c_longlong), ("kernel", C.c_longlong), ("period_user", C.c_longlong), ("period_kernel", C.c_longlong), ("faults", W.DWORD), ("total", W.DWORD), ("active", W.DWORD), ("terminated", W.DWORD)]
        value = Accounting()
        if not self.k.QueryInformationJobObject(self.handle, 1, C.byref(value), C.sizeof(value), None):
            raise C.WinError(C.get_last_error())
        return value.active

    def close(self):
        if self.handle:
            handle, self.handle = self.handle, None
            if not self.k.CloseHandle(handle):
                raise C.WinError(C.get_last_error())

def run(command, name, env, timeout, output_dir=None):
    output_dir = QA if output_dir is None else Path(output_dir).resolve()
    if not output_dir.is_relative_to(QA):
        raise ValueError("QA output outside owned root")
    output_dir.mkdir(parents=True, exist_ok=True)
    before = source_hashes()
    started = time.monotonic()
    record = {"command": command, "timeout_seconds": timeout, "source_hashes": before, "forced_cleanup": False, "natural_exit": False}
    process = None
    job = Job()
    log = output_dir / f"{name}.log"
    stamp=time.time_ns()
    for extension in ("log", "json"):
        old=output_dir/f"{name}.{extension}"
        if old.exists():
            shutil.copyfile(old, output_dir/f"{name}-previous-{stamp}.{extension}")
    try:
        # Real file output avoids inherited pipe handles keeping readers alive.
        with log.open("wb") as output:
            process = subprocess.Popen(command, cwd=ROOT, env=env, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, creationflags=subprocess.CREATE_NO_WINDOW)
            try:
                job.assign(process)
            except Exception:
                process.kill()
                process.wait(timeout=5)
                raise
            try:
                record["exit_code"] = process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                record.update(timeout=True, forced_cleanup=True)
            deadline = time.monotonic() + 3
            active = job.active()
            while active and time.monotonic() < deadline and process.poll() is not None:
                time.sleep(0.05)
                active = job.active()
            record["job_active_before_close"] = active
            if active:
                record["forced_cleanup"] = True
            record["natural_exit"] = process.poll() is not None and active == 0 and not record["forced_cleanup"]
    except Exception as error:
        record.update(error=str(error), forced_cleanup=True)
    finally:
        try:
            job.close()
            record["job_closed"] = True
        except Exception as error:
            record.update(cleanup_error=str(error), job_closed=False)
        if process is not None and process.poll() is None:
            try:
                record["exit_code_after_cleanup"] = process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    record["cleanup_error"] = "owned process did not terminate within bounded cleanup"
        record["elapsed_seconds"] = round(time.monotonic() - started, 3)
        record["source_unchanged"] = before == source_hashes()
    text = log.read_text(encoding="utf-8", errors="replace")
    record["tests"] = test_totals(text)
    python_count = re.search(r"^Ran (\d+) tests? in ", text, re.MULTILINE)
    if python_count:
        record["python_tests"] = {"run": int(python_count[1]), "successful": bool(re.search(r"^OK(?: \(.*\))?$", text, re.MULTILINE))}
    record["log_sha256"] = hashlib.sha256(log.read_bytes()).hexdigest()
    record["native_cases_passed"] = text.count('"native_case":')
    record["status"] = "PASS" if record.get("exit_code") == 0 and record["natural_exit"] and record.get("job_closed") and record["source_unchanged"] and not record.get("cleanup_error") else "FAIL"
    (output_dir / f"{name}.json").write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({k:v for k,v in record.items() if k not in ("source_hashes",)}, ensure_ascii=False), flush=True)
    return record["status"] == "PASS"

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("phase", choices=["catalog", "installer", "panel", "build", "native", "actual-install", "transfer", "helper", "python"])
    parser.add_argument("--attempt", type=Path, default=FINAL_ATTEMPT, help="Owned output for the final .39-2 payload stages")
    args = parser.parse_args()
    attempt = args.attempt.resolve()
    if not attempt.is_relative_to(QA) or attempt == QA:
        raise ValueError("payload attempt must be a child of owned QA root")
    output_dir = attempt if args.phase in ("actual-install", "transfer", "helper") else QA
    if output_dir == attempt:
        attempt.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env.update(RUST_TEST_THREADS="2", CARGO_TARGET_DIR=str(QA / "target"), PYTHONDONTWRITEBYTECODE="1")
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True, timeout=15).strip()
    env["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"] = str(Path(sysroot) / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe")
    env["RUSTFLAGS"] = "-C linker-flavor=lld-link"
    if args.phase in ("catalog", "installer", "panel"):
        crate = "harbor-update-" + args.phase
        command = ["cargo", "test", "--offline", "--locked", "-j2", "-p", crate, "--all-targets", "--", "--test-threads=2", "--nocapture"]
        timeout = 240
    elif args.phase == "build":
        command = ["cargo", "build", "--offline", "--locked", "-j2", "-p", "harbor-update-panel", "-p", "harbor-update-installer", "--features", "harbor-update-panel/qa-loopback", "--bins"]
        timeout = 240
    elif args.phase == "native":
        command = [str(QA / "target/debug/update-panel-self-check.exe")]
        timeout = 50
    elif args.phase == "actual-install":
        frozen = Path(r"F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3")
        final39 = frozen / "product39-2/HarborDock.exe"
        if hashlib.sha256(final39.read_bytes()).hexdigest() != FINAL39_SHA256:
            raise ValueError("final .39-2 payload identity mismatch")
        command = [str(QA / "target/debug/update-installer-qa.exe"), str(frozen / "product38-1/HarborDock.exe"), str(final39), str(attempt)]
        timeout = 180
    elif args.phase == "python":
        command = ["python", "-B", "-m", "unittest", "discover", "-s", str(QA), "-p", "test_*.py", "-v"]
        timeout = 45
    else:
        installations = [p for p in attempt.glob("installation-*") if (p / "actual-install.json").exists()]
        if not installations:
            raise ValueError("a completed actual-install receipt is required")
        installation = max(installations, key=lambda p: p.stat().st_mtime_ns)
        if args.phase == "transfer":
            command = [str(QA / "target/debug/update-download-qa.exe"), str(installation / "controlled39.zip"), str(attempt)]
            timeout = 120
        else:
            command = ["python", "-B", str(QA / "helper_native.py"), str(installation / "helper-plan.json")]
            timeout = 180
    if command[0] == "cargo":
        # Keep full product tests in dev/test while avoiding debug compression
        # and SHA round overhead on the actual 20 MiB sealed EXE payloads.
        command[2:2] = ["--config", "profile.dev.package.sha2.opt-level=3", "--config", "profile.dev.package.miniz_oxide.opt-level=3"]
    return 0 if run(command, args.phase, env, timeout, output_dir) else 1

if __name__ == "__main__":
    raise SystemExit(main())
