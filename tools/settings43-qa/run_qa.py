"""Bounded own-process QA. Native checks use a hidden desktop and a temporary HKCU key."""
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

def source_hashes(root=ROOT):
    files = [root / "Cargo.toml", root / "Cargo.lock"]
    for crate in ("app-preferences", "settings-panel"):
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

def run(command, name, env, timeout):
    before = source_hashes()
    started = time.monotonic()
    record = {"command": command, "timeout_seconds": timeout, "source_hashes": before, "forced_cleanup": False, "natural_exit": False}
    process = None
    job = Job()
    log = QA / f"{name}.log"
    stamp=time.time_ns()
    for extension in ("log", "json"):
        old=QA/f"{name}.{extension}"
        if old.exists():
            shutil.copyfile(old, QA/f"{name}-previous-{stamp}.{extension}")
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
    record["log_sha256"] = hashlib.sha256(log.read_bytes()).hexdigest()
    record["native_cases_passed"] = text.count('"native_case":')
    record["status"] = "PASS" if record.get("exit_code") == 0 and record["natural_exit"] and record.get("job_closed") and record["source_unchanged"] and not record.get("cleanup_error") else "FAIL"
    (QA / f"{name}.json").write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({k:v for k,v in record.items() if k not in ("source_hashes",)}, ensure_ascii=False), flush=True)
    return record["status"] == "PASS"

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("phase", choices=["preferences", "panel", "build", "native"])
    args = parser.parse_args()
    env = os.environ.copy()
    env.update(RUST_TEST_THREADS="2", CARGO_TARGET_DIR=str(QA / "target"), PYTHONDONTWRITEBYTECODE="1")
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True, timeout=15).strip()
    env["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"] = str(Path(sysroot) / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe")
    env["RUSTFLAGS"] = "-C linker-flavor=lld-link"
    if args.phase in ("preferences", "panel"):
        crate = "harbor-app-preferences" if args.phase == "preferences" else "harbor-settings-panel"
        command = ["cargo", "test", "--offline", "--locked", "-j2", "-p", crate, "--all-targets", "--", "--test-threads=2", "--nocapture"]
        timeout = 180
    elif args.phase == "build":
        command = ["cargo", "build", "--offline", "--locked", "-j2", "-p", "harbor-settings-panel", "--bin", "settings-panel-self-check"]
        timeout = 180
    else:
        command = [str(QA / "target/debug/settings-panel-self-check.exe")]
        timeout = 45
    return 0 if run(command, args.phase, env, timeout) else 1

if __name__ == "__main__":
    raise SystemExit(main())
