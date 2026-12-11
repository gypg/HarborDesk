"""Run only offline tests and an owned non-input desktop fixture, with custody."""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import uuid

from native import Win32, bind


HERE = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write(path, report):
    with Path(path).open("x", encoding="utf-8", newline="\n") as output:
        json.dump(report, output, indent=2, ensure_ascii=False, allow_nan=False)
        output.write("\n")


class Job:
    def __init__(self):
        k = c.WinDLL("kernel32", use_last_error=True)

        class Basic(c.Structure):
            _fields_ = [("process_time", c.c_int64), ("job_time", c.c_int64), ("flags", w.DWORD),
                        ("min_ws", c.c_size_t), ("max_ws", c.c_size_t), ("limit", w.DWORD),
                        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD)]

        class Io(c.Structure):
            _fields_ = [(name, c.c_uint64) for name in ("read", "write", "other", "rb", "wb", "ob")]

        class Extended(c.Structure):
            _fields_ = [("basic", Basic), ("io", Io), ("process_memory", c.c_size_t),
                        ("job_memory", c.c_size_t), ("peak_process", c.c_size_t), ("peak_job", c.c_size_t)]

        self.close_handle = bind(k, "CloseHandle", w.BOOL, w.HANDLE)
        self.attach_proc = bind(k, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
        self.handle = bind(k, "CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR)(None, None)
        limits = Extended()
        limits.basic.flags = 0x2000  # KILL_ON_JOB_CLOSE, only our Popen handles
        if not self.handle or not bind(k, "SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                                       w.DWORD)(self.handle, 9, c.byref(limits), c.sizeof(limits)):
            self.close()
            raise RuntimeError("owned_job_creation_failed")

    def attach(self, child):
        if not self.attach_proc(self.handle, int(child._handle)):
            child.kill()
            child.wait(timeout=5)
            raise RuntimeError("owned_job_assignment_failed")

    def close(self):
        if self.handle:
            self.close_handle(self.handle)
            self.handle = None


class Desktop:
    def __init__(self, api):
        self.api = api
        self.close = bind(api.u, "CloseDesktop", w.BOOL, w.HANDLE)
        self.name = "HarborRoiFixture-" + uuid.uuid4().hex
        self.handle = bind(api.u, "CreateDesktopW", w.HANDLE, w.LPCWSTR, c.c_void_p, c.c_void_p,
                           w.DWORD, w.DWORD, c.c_void_p)(self.name, None, None, 0, 0x10000000, None)
        if not self.handle:
            raise RuntimeError("private_desktop_creation_failed")

    def finish(self):
        count = [0]
        callback_type = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)

        @callback_type
        def visit(_hwnd, _param):
            # Count only; don't query these windows.
            count[0] += 1
            return True

        c.set_last_error(0)
        enumerated = bool(bind(self.api.u, "EnumDesktopWindows", w.BOOL, w.HANDLE, callback_type,
                               w.LPARAM)(self.handle, visit, 0))
        error = c.get_last_error()
        closed = bool(self.close(self.handle))
        self.handle = None
        return {"remaining_owned_desktop_windows": count[0], "desktop_closed": closed,
                "enumeration_returned_true": enumerated, "enumeration_error": error,
                "passed": not count[0] and closed and (enumerated or error == 0)}


def input_context(api):
    handle = bind(api.u, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)(0, False, 1)
    if not handle:
        raise RuntimeError("input_desktop_query_failed")
    try:
        name, size = c.create_unicode_buffer(256), w.DWORD()
        if not bind(api.u, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD,
                    c.POINTER(w.DWORD))(handle, 2, name, c.sizeof(name), c.byref(size)):
            raise RuntimeError("input_desktop_identity_failed")
        return name.value, bind(api.u, "GetForegroundWindow", w.HWND)()
    finally:
        bind(api.u, "CloseDesktop", w.BOOL, w.HANDLE)(handle)


def invoke_fixture(out, *, timeout=35, child_script=None):
    api = Win32()
    before = input_context(api)
    desktop, job, child = None, None, None
    result = {"result": "failed", "timed_out": False, "exit_code": None,
              "physical_context_unchanged": False}
    try:
        desktop = Desktop(api)
        job = Job()
        env = os.environ.copy()
        env.update(HARBOR_ROI_DESKTOP=desktop.name, LOCALAPPDATA=str(out / "local"),
                   APPDATA=str(out / "roaming"), PYTHONDONTWRITEBYTECODE="1")
        script = child_script or HERE / "fixture.py"
        with (out / "native.stdout").open("xb") as stdout, (out / "native.stderr").open("xb") as stderr:
            child = subprocess.Popen([sys.executable, "-B", "-X", "utf8", str(script), "--report",
                                      str(out / "native.json")], stdout=stdout, stderr=stderr,
                                     stdin=subprocess.DEVNULL, env=env,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
            job.attach(child)
            try:
                result["exit_code"] = child.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                result["timed_out"] = True
        if not result["timed_out"] and result["exit_code"] == 0:
            native = json.loads((out / "native.json").read_bytes())
            if (native.get("result") == "fixture_pass_cleanup_pending" and native.get("cases")
                    and all(r.get("qa_pass") is True for r in native["cases"])):
                result.update(result="fixture_pass_cleanup_pending", case_count=len(native["cases"]))
    except Exception as exc:
        result["error_type"] = type(exc).__name__
    finally:
        if job:
            job.close()
        if child and child.poll() is None:
            child.wait(timeout=5)
        result["final_exit_code"] = child.returncode if child else None
        if desktop:
            result["cleanup"] = desktop.finish()
        result["physical_context_unchanged"] = input_context(api) == before
        if (result["result"] == "fixture_pass_cleanup_pending" and result.get("cleanup", {}).get("passed")
                and result["physical_context_unchanged"]):
            result["result"] = "fixture_pass"
        else:
            result["result"] = "failed"
        write(out / "custody.json", result)
    return result


def enclosing_worktree(tool):
    # A portable extraction can be anywhere, not necessarily <repo>/tools/<name>.
    tool = Path(tool).resolve(strict=True)
    for directory in (tool, *tool.parents):
        if (directory / '.git').exists() or ((directory / 'Cargo.toml').is_file()
                and (directory / 'tools' / 'p7_visible' / 'probe.cpp').is_file()):
            return directory
    return None


def evidence_path(out, *inputs):
    out = Path(out).resolve()
    for path in inputs:
        if path is not None:
            source = Path(path).resolve()
            if out.is_relative_to(source) or source.is_relative_to(out):
                raise ValueError('evidence_must_be_outside_inputs')
    return out


def run(out, *, frozen=None, lume=None, glass=None, repo=None):
    worktree = enclosing_worktree(HERE)
    repo = Path(repo).resolve(strict=True) if repo is not None else worktree
    if frozen is not None and (repo is None or not (repo / '.git').exists()):
        raise ValueError('frozen_audit_requires_a_repository_with_history')
    out = evidence_path(out, HERE, worktree, frozen, lume, glass, repo)
    out.mkdir(parents=True, exist_ok=False)
    source = out / "tool-source"
    source.mkdir()
    for path in sorted(HERE.iterdir()):
        if path.is_file():
            shutil.copyfile(path, source / path.name)
    receipt = {"schema": 1, "result": "failed", "physical_screen_capture": False,
               "dock_launched": False, "composition_provenance": "not_tested", "r2_attribution": "unresolved",
               "host": {"python": platform.python_version(), "windows_build": sys.getwindowsversion().build,
                        "pointer_bits": c.sizeof(c.c_void_p) * 8},
               "tool_sha256": {p.name: digest(p) for p in source.iterdir()}}
    stage = "offline_tests"
    try:
        with (out / "unit-tests.log").open("xb") as log:
            tests = subprocess.run([sys.executable, "-B", "-X", "utf8", "-m", "unittest", "discover", "-s",
                                    str(HERE), "-p", "test_*.py", "-v"], stdout=log, stderr=subprocess.STDOUT,
                                   cwd=HERE, timeout=35)
        receipt["offline_exit_code"] = tests.returncode
        if tests.returncode:
            raise ValueError("offline_tests_failed")
        if frozen is not None:
            stage = "source_and_historical_audit"
            from audit import audit
            write(out / "source-audit.json", audit(frozen, lume, glass, repo))
        stage = "native_private_desktop"
        custody = invoke_fixture(out)
        receipt["native"] = custody
        if custody["result"] != "fixture_pass":
            raise ValueError("native_fixture_failed")
        # The frozen/raw inputs are rehashed by audit() before it returns.
        receipt["result"] = "private_fixture_and_offline_tests_pass"
    except Exception as exc:
        receipt.update(failed_stage=stage, error_type=type(exc).__name__)
    write(out / "summary.json", receipt)
    print(json.dumps({k: receipt[k] for k in ("result", "composition_provenance", "r2_attribution")}))
    return 0 if receipt["result"] == "private_fixture_and_offline_tests_pass" else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--frozen-root", type=Path)
    parser.add_argument("--lume-root", type=Path)
    parser.add_argument("--glass-root", type=Path)
    parser.add_argument("--repo", type=Path, help="HarborDesk checkout with .26 history for an external frozen audit")
    args = parser.parse_args()
    if args.frozen_root and (not args.lume_root or not args.glass_root):
        parser.error("--frozen-root requires both reference roots")
    raise SystemExit(run(args.output_dir, frozen=args.frozen_root, lume=args.lume_root, glass=args.glass_root, repo=args.repo))
