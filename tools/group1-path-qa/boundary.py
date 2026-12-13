"""Real Dock WM_CLOSE and SettingsCheck at the recorded ordinary path boundaries."""
from pathlib import Path
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import importlib.util
import json
import os
import subprocess
import time
import uuid


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_new(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def extended(path):
    value = str(path.resolve())
    if value.startswith("\\\\?\\"):
        return value
    return "\\\\?\\UNC\\" + value[2:] if value.startswith("\\\\") else "\\\\?\\" + value


def exact_root(base, label, length):
    name = label + "-" + "p" * (length - len(str(base)) - len(label) - 2)
    path = base / name
    assert len(str(path)) == length, (str(path), length)
    path.mkdir(parents=True, exist_ok=False)
    return path


def clock_case(H, exe, out, root_base, label, length, use_extended):
    base = root_base / "clock-data"
    base.mkdir(exist_ok=True)
    # Fresh externally-owned cases retain the original ordinary 202-character profile.
    profile = exact_root(base, label, length)
    sentinel = profile / "sentinel.bin"
    sentinel.write_bytes(b"owned clock boundary sentinel")
    original = sha(sentinel)
    name = "HarborClockG1Boundary-" + uuid.uuid4().hex
    desktop = process = None
    started = time.monotonic()
    record = {"label": label, "profile": str(profile), "profile_length": len(str(profile)),
              "extended_environment": use_extended, "close_wait_ms": 10000,
              "natural_exit": False, "forced_cleanup": False, "desktop_closed": False}
    try:
        desktop = H.checked(H.U.CreateDesktopW(name, None, None, 0, 0x0002 | 0x0001 | 0x0040 | 0x0080, None))
        env = os.environ.copy()
        value = extended(profile) if use_extended else str(profile)
        env.update(LOCALAPPDATA=value, APPDATA=value, PYTHONUTF8="1")
        process = H.spawn(exe, ["--clock"], name, env)
        record["pid"] = process.pid
        H.wait_until(lambda: H.windows(desktop, process.pid), 10, "owned current Dock clock did not appear")
        handles = H.windows(desktop, process.pid)
        record["window_count_before_close"] = len(handles)
        record["actual_image"] = H.image(process)
        record["close_results"] = []
        for hwnd in handles:
            value = C.c_size_t()
            C.set_last_error(0)
            sent = bool(H.U.SendMessageTimeoutW(hwnd, 0x10, 0, 0, 0x3, 1000, C.byref(value)))
            record["close_results"].append({"delivered": sent, "error": 0 if sent else C.get_last_error(), "result": value.value})
        status = H.K.WaitForSingleObject(process.process, 10000)
        record["wait_status"] = status
        record["window_count_after_close"] = len(H.windows(desktop, process.pid))
        if status == 0:
            code = W.DWORD()
            H.checked(H.K.GetExitCodeProcess(process.process, C.byref(code)))
            record.update(natural_exit=True, exit_code=code.value)
    except Exception as error:
        record["error"] = type(error).__name__ + ": " + str(error)
    finally:
        if process:
            if H.K.WaitForSingleObject(process.process, 0) != 0:
                record["forced_cleanup"] = True
                H.checked(H.K.TerminateProcess(process.process, 1))
                H.checked(H.K.WaitForSingleObject(process.process, 3000) == 0)
            for handle in (process.thread, process.process):
                H.checked(H.K.CloseHandle(handle))
        if desktop:
            record["desktop_closed"] = bool(H.U.CloseDesktop(desktop))
        record["elapsed_seconds"] = round(time.monotonic() - started, 3)
        record["sentinel_preserved"] = sha(sentinel) == original
        record["clock_json_files"] = [str(p.relative_to(profile)) for p in profile.rglob("clock*.json")]
        record["native_errors"] = [json.loads(p.read_bytes()) for p in sorted(out.glob(f"clock-*-{record.get('pid')}.json"))]
    record["passed"] = bool(record["natural_exit"] and record.get("exit_code") == 0
                            and not record["forced_cleanup"] and record.get("window_count_after_close") == 0
                            and record["desktop_closed"] and record["sentinel_preserved"])
    write_new(out / (label + ".json"), record)
    return record


def settings_case(exe, out, root_base, label, length):
    root = exact_root(root_base, label + "[50]&w", length)
    mapping = {"LOCALAPPDATA": "local", "APPDATA": "roaming", "PROGRAMDATA": "common",
               "TMP": "temp", "TEMP": "temp", "USERPROFILE": "home", "HOME": "home"}
    for name in set(mapping.values()):
        (root / "profile" / name).mkdir(parents=True, exist_ok=True)
    sentinel = root / "profile/local/untouched-neighbor.bin"
    sentinel.write_bytes(b"owned settings boundary sentinel")
    before = sha(sentinel)
    request = out / (label + "-request.json")
    write_new(request, {"exe": str(exe), "root": str(root), "diagnostic": str(out),
                        "stdout": str(out / (label + ".stdout.log")), "stderr": str(out / (label + ".stderr.log")),
                        "receipt": str(out / (label + "-process.json"))})
    host = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    command = [str(host), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
               str(Path(__file__).with_name("settings_boundary_process-2.ps1")), "-Request", str(request)]
    started = time.monotonic()
    with (out / (label + "-host.stdout.log")).open("xb") as stdout, (out / (label + "-host.stderr.log")).open("xb") as stderr:
        execution = subprocess.run(command, stdout=stdout, stderr=stderr, creationflags=subprocess.CREATE_NO_WINDOW, timeout=220,
            env={**os.environ, 'PSModuleAnalysisCachePath': str(out / (label + '-ModuleAnalysisCache.bin'))})
    process = json.loads((out / (label + "-process.json")).read_bytes())
    std = (out / (label + ".stdout.log")).read_text("utf8").splitlines()
    err = (out / (label + ".stderr.log")).read_text("utf8").strip()
    cases = []
    for line in std:
        if line.startswith("{"):
            cases.append(json.loads(line))
    native = [row for row in cases if "native_case" in row]
    life = [row for row in cases if "native_case" not in row]
    passed = bool(execution.returncode == 0 and process["natural_exit"] and process["exit_code"] == 0
                  and not process["forced_cleanup"] and not err and len(native) == 13
                  and all(row["status"] == "PASS" for row in native)
                  and len(life) == 1 and life[0]["private_desktop_closed"]
                  and life[0]["original_thread_desktop_restored"] and life[0]["foreground_unchanged"]
                  and life[0]["temporary_profile_removed"] and life[0]["real_run_written"] is False
                  and std[-1] == "PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves"
                  and sha(sentinel) == before)
    record = {"label": label, "passed": passed, "root": str(root), "extraction_root_length": length,
              "host": str(host), "host_exit_code": execution.returncode, "process": process,
              "settings_wait_ms": 180000, "native_cases": native, "lifecycle": life,
              "stderr": err, "sentinel_preserved": sha(sentinel) == before,
              "elapsed_seconds": round(time.monotonic() - started, 3),
              "native_errors": [json.loads(p.read_bytes()) for p in sorted(out.glob(f"layout-*-{process['pid']}.json"))]}
    write_new(out / (label + ".json"), record)
    return record


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--product", type=Path, required=True)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--root-base", type=Path, required=True)
    parser.add_argument("--kind", choices=("diagnose", "verify"), required=True)
    args = parser.parse_args()
    out = args.out.resolve(strict=True)
    exe = args.product.resolve(strict=True)
    before = sha(exe)
    os.environ["HARBOR_G1_PATH_DIAGNOSTIC"] = str(out)
    spec = importlib.util.spec_from_file_location("g1_path_helper", args.source / "tools/update46-qa/helper_native.py")
    H = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(H)
    args.root_base.mkdir(parents=True, exist_ok=False)
    rows = [clock_case(H, exe, out, args.root_base, "deep_plain", 202, False),
            clock_case(H, exe, out, args.root_base, "deep_extended", 202, True),
            clock_case(H, exe, out, args.root_base, "short_plain", 104, False),
            settings_case(exe, out, args.root_base, "settings109", 109),
            settings_case(exe, out, args.root_base, "settings96", 96)]
    if args.kind == "verify":
        okay = all(row["passed"] for row in rows)
    else:
        okay = bool(not rows[0]["passed"] and rows[0]["native_errors"] and all(row["passed"] for row in rows[1:3])
                    and not rows[3]["passed"] and rows[3]["native_errors"] and rows[4]["passed"])
    result = {"schema": 1, "kind": args.kind, "passed": bool(okay and sha(exe) == before),
              "product": str(exe), "product_sha256": before, "product_preserved": sha(exe) == before, "cases": rows}
    write_new(out / "path-boundary-result.json", result)
    print(json.dumps({"kind": args.kind, "passed": result["passed"], "cases": [
        {"label": r["label"], "passed": r["passed"], "errors": r["native_errors"]} for r in rows]}, ensure_ascii=False), flush=True)
    raise SystemExit(0 if result["passed"] else 1)


if __name__ == "__main__":
    main()
