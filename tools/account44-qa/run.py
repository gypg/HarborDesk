"""Account .44 isolated QA: offline Cargo, native Windows evidence, strict source whitelist."""
from __future__ import annotations
import argparse, concurrent.futures, ctypes, hashlib, json, os, pathlib, re, subprocess, sys, time
from ctypes import wintypes

QA = pathlib.Path(__file__).resolve().parent
ROOT = QA.parent.parent
FROZEN = ROOT.parents[3] / "GitHub/qa-next/resume-ci34-24cdbac3/product38-1/source"
OUT = QA / "artifacts/final"
TARGET = ROOT / "target/account44"
HIDDEN = getattr(subprocess, "CREATE_NO_WINDOW", 0)
ENV = dict(os.environ, CARGO_TARGET_DIR=str(TARGET), CARGO_BUILD_JOBS="2", RUST_TEST_THREADS="2",
           RUSTFLAGS="-C linker=rust-lld -C linker-flavor=lld-link")

def sha(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def write(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    data = json.dumps(obj, ensure_ascii=False, indent=2) + "\n"
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(data, encoding="utf-8")
    os.replace(tmp, path)

def execute(args, name, timeout=240):
    started = time.time()
    result = subprocess.run([str(x) for x in args], cwd=ROOT, env=ENV, capture_output=True,
                            creationflags=HIDDEN, timeout=timeout)
    raw = b"$ " + " ".join(map(str, args)).encode("utf-8") + b"\n" + result.stdout + result.stderr
    log = OUT / (name + ".log")
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_bytes(raw)
    print(f"{name}: exit={result.returncode}, {time.time()-started:.2f}s", flush=True)
    if result.returncode:
        write(OUT / "results.json", {"passed":False,"status":"failed","stage":name,"exit_code":result.returncode,"log":str(log.relative_to(ROOT)),"external_platform":"pending"})
        print(raw.decode("utf-8", "replace"), flush=True)
        raise RuntimeError(f"{name} failed; see {log}")
    return result, log

def native_external_close(panel, process_root, mode):
    """The QA Python process sends a real Win32 message to an independent hidden GUI process."""
    ready_path = process_root / (mode + "-ready.json")
    lifecycle_path = process_root / (mode + "-lifecycle.json")
    args = [str(panel), "--hidden", "--storage", str(process_root / mode),
            "--ready-report", str(ready_path), "--lifecycle-report", str(lifecycle_path)]
    process = subprocess.Popen(args, cwd=ROOT, env=ENV, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               creationflags=HIDDEN)
    evidence = {"mode": mode, "sender_pid": os.getpid(), "target_pid": process.pid,
                "sender": "external QA Python process", "forced_termination": False, "passed": False}
    started = time.monotonic()
    try:
        while not ready_path.is_file():
            assert process.poll() is None, f"native panel exited before ready: {process.returncode}"
            assert time.monotonic() - started < 10, "native panel ready report timed out"
            time.sleep(0.02)
        ready = json.loads(ready_path.read_text(encoding="utf-8"))
        hwnd = ready["real_hwnd"]
        api = ctypes.WinDLL("user32", use_last_error=True)
        api.IsWindow.argtypes = [wintypes.HWND]
        api.IsWindow.restype = wintypes.BOOL
        api.IsWindowVisible.argtypes = [wintypes.HWND]
        api.IsWindowVisible.restype = wintypes.BOOL
        api.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
        api.GetWindowThreadProcessId.restype = wintypes.DWORD
        api.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        api.PostMessageW.restype = wintypes.BOOL
        owner = wintypes.DWORD()
        assert api.IsWindow(hwnd) and not api.IsWindowVisible(hwnd), ready
        assert api.GetWindowThreadProcessId(hwnd, ctypes.byref(owner)) and owner.value == process.pid
        message, wparam = (0x10, 0) if mode == "wm-close" else (0x112, 0xF060)
        assert mode in {"wm-close", "sc-close"}
        # SC_CLOSE is sent unchanged. Only Windows DefWindowProc may convert it to WM_CLOSE.
        assert api.PostMessageW(hwnd, message, wparam, 0), ctypes.get_last_error()
        stdout, stderr = process.communicate(timeout=15)
        evidence.update({"real_hwnd": hwnd, "window_visible": False, "message": hex(message),
                         "wparam": hex(wparam), "exit_code": process.returncode,
                         "stdout": stdout.decode("utf-8", "replace"), "stderr": stderr.decode("utf-8", "replace")})
        assert process.returncode == 0, evidence
        lifecycle = json.loads(lifecycle_path.read_text(encoding="utf-8"))
        expected = ["WM_CLOSE", "WM_DESTROY", "WM_NCDESTROY", "WM_NCDESTROY:DefWindowProc"]
        if mode == "sc-close": expected.insert(0, "SC_CLOSE:DefWindowProc")
        assert lifecycle["events"] == expected, lifecycle
        assert lifecycle["passed"] and lifecycle["window_destroyed"] and not api.IsWindow(hwnd), lifecycle
        assert lifecycle["default_dispatches"] > 0 and lifecycle["default_borrow_failures"] == 0, lifecycle
        evidence.update({"passed": True, "lifecycle": lifecycle, "natural_exit": True})
        print(f"native-external-{mode}: exit=0, natural exit, HWND={hwnd}", flush=True)
        return evidence
    finally:
        if process.poll() is None:
            process.kill()
            stdout, stderr = process.communicate(timeout=5)
            evidence.update({"forced_termination": True, "stderr": stderr.decode("utf-8", "replace")})
        evidence["elapsed_seconds"] = round(time.monotonic() - started, 3)
        write(OUT / ("native-external-" + mode + ".json"), evidence)
        (OUT / ("native-external-" + mode + ".log")).write_text(json.dumps(evidence, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

def whitelist_audit():
    baseline = json.loads((QA / "baseline.json").read_text(encoding="utf-8"))["files"]
    assert FROZEN.is_dir(), FROZEN
    frozen_changed = [p for p, expected in baseline.items() if not (FROZEN / p).is_file() or sha(FROZEN / p) != expected]
    assert not frozen_changed, ("frozen source changed", frozen_changed)
    allowed = lambda p: p in {"Cargo.toml", "Cargo.lock"} or any(p.startswith(a) for a in (
        "crates/account-core/", "crates/account-panel/", "tools/account44-qa/"))
    changed, outside = [], []
    for p, expected in baseline.items():
        path = ROOT / p
        actual = sha(path) if path.is_file() else None
        if actual != expected:
            changed.append(p)
            if not allowed(p): outside.append(p)
    for path in ROOT.rglob("*"):
        if not path.is_file(): continue
        p = path.relative_to(ROOT).as_posix()
        if p.startswith(("target/", ".git/")): continue
        if p not in baseline and not allowed(p): outside.append(p)
    assert not outside, ("outside whitelist", outside)
    report = {"frozen_files_verified": len(baseline), "frozen_changed": frozen_changed,
              "outside_whitelist": outside, "existing_files_changed": changed,
              "source": str(FROZEN), "copy": str(ROOT)}
    write(OUT / "whitelist-audit.json", report)
    return report

def run():
    OUT.mkdir(parents=True, exist_ok=True)
    write(OUT / "results.json", {"passed":False,"status":"running","started_unix":time.time(),"external_platform":"pending"})
    execute(["rustc", "-vV"], "toolchain")
    execute(["cargo", "fmt", "-p", "harbor-account-core", "-p", "harbor-account-panel", "--", "--check"], "format")
    test_result, _ = execute(["cargo", "test", "--offline", "-j2", "-p", "harbor-account-core", "-p", "harbor-account-panel", "--", "--test-threads=2"], "tests")
    execute(["cargo", "build", "--offline", "-j2", "-p", "harbor-account-core", "-p", "harbor-account-panel", "--bins"], "build")
    probe = TARGET / "debug/account44-probe.exe"
    panel = TARGET / "debug/harbor-account-panel.exe"
    process_root = OUT / ("process-data-" + str(time.time_ns()))
    shared = process_root / "shared"
    command = [probe, "reserve", "--storage", shared, "--count", "5"]
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda i: execute(command, f"process-{i}"), range(2)))
    result, _ = execute([probe, "quota", "--storage", shared], "process-quota")
    q = json.loads(result.stdout)["quota"]
    assert q["total"] == 10 and q["accounts"]["account44-owned-process-qa"] == 10 and not q["pending"], q
    result, _ = execute([probe, "dpapi", "--storage", process_root / "dpapi"], "native-dpapi")
    assert json.loads(result.stdout)["native_dpapi"] is True
    report_path = process_root / "native-entry.json"
    execute([panel, "--hidden", "--storage", process_root / "native-entry", "--smoke-report", report_path], "native-entry", timeout=30)
    entry = json.loads(report_path.read_text(encoding="utf-8"))
    assert entry["passed"] and entry["window_visible"] is False and entry["snapshot"]["status"] == "signed-out", entry
    closures = {mode: native_external_close(panel, process_root, mode) for mode in ("wm-close", "sc-close")}
    tests_passed = sum(map(int, re.findall(rb"test result: ok\. (\d+) passed;", test_result.stdout)))
    assert tests_passed > 0
    audit = whitelist_audit()
    bins = {p.name: {"path": str(p.relative_to(ROOT)), "sha256": sha(p), "bytes": p.stat().st_size} for p in (probe, panel)}
    write(OUT / "results.json", {"passed": True, "tests_passed": tests_passed, "native_external_close": closures, "cargo_jobs": 2, "libtest_threads": 2,
                                "linker": "Rust toolchain rust-lld / lld-link", "network": "owned 127.0.0.1 only",
                                "external_platform_login": "pending", "external_platform_refresh": "pending",
                                "external_platform_callback": "pending", "native_dpapi": "passed",
                                "native_hidden_entry": entry, "cross_process_quota_total": q["total"],
                                "audit": audit, "binaries": bins})
    print(json.dumps({"passed": True, "binaries": bins}, ensure_ascii=False), flush=True)

if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("--audit-only", action="store_true")
    args.add_argument("--native-close-only", action="store_true")
    options = args.parse_args()
    if options.audit_only: whitelist_audit()
    elif options.native_close_only:
        root = OUT / ("close-data-" + str(time.time_ns()))
        for mode in ("wm-close", "sc-close"):
            native_external_close(TARGET / "debug/harbor-account-panel.exe", root, mode)
    else: run()
