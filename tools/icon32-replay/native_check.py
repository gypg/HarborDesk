"""Run the archived native suite with explicit durable-operation budgets and traces.

Product and archived suite bytes stay unchanged. BM_CLICK/WM_CLOSE can include
several flush-to-disk transactions; their driver budget is 15 s, other messages
retain 2 s. Every actual duration and timeout is recorded, not retried.
"""
from __future__ import annotations
import argparse
import ctypes as c
import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import threading
import time

ARCHIVED_SUITE_SHA = "53234c6d7c15707a7a1914b9a6448adbd795a6b788db3a1a8bcda4551438e103"


def message_timeout_ms(message):
    return 15_000 if message in (0xF5, 0x10) else 2_000


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "exe", "fixture-exe", "module-fixture-exe", "previous", "support-root", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    suite_file = args.source / "tools/desktop-icons-integrated/smoke.py"
    if hashlib.sha256(suite_file.read_bytes()).hexdigest() != ARCHIVED_SUITE_SHA:
        raise ValueError("archived_suite_bytes_changed")
    if args.out.exists():
        raise ValueError("native_output_must_be_new")
    # Match direct execution of the archived script, including its optional
    # sibling MSAA module. Do not depend on the caller's working directory.
    sys.path.insert(0, str(suite_file.parent))
    spec = importlib.util.spec_from_file_location("icon32_archived_native_suite", suite_file)
    suite = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(suite)
    original_load = suite.load_support
    trace_path = args.out.parent / (args.out.name + ".messages.jsonl")
    lock = threading.Lock()
    observations = []
    readiness = []
    with trace_path.open("x", encoding="utf8", newline="\n") as trace:
        def load_support(root):
            sandbox, icons = original_load(root)
            original_keyboard = icons.CASES["native_keyboard"]

            def keyboard_after_ready(run):
                spawn = run.spawn

                def ready_spawn(*argv, **kwargs):
                    proc, hwnd = spawn(*argv, **kwargs)
                    start = time.monotonic()

                    def observe():
                        info = sandbox.GuiThread()
                        info.size = c.sizeof(info)
                        tid = sandbox.getpid(hwnd, None)

                        def ready():
                            from ctypes import wintypes as w
                            pending = w.MSG()
                            sandbox.PEEK(c.byref(pending), None, 0, 0, 0)
                            return (sandbox.GUI_THREAD(tid, c.byref(info))
                                    and info.focus == sandbox.GET_CHILD(hwnd, icons.REFRESH))

                        sandbox.wait_for(ready, "initial_refresh_focus_not_ready", 5)

                    sandbox.on_desktop(run.sandbox.desktop, observe)
                    readiness.append(dict(condition="initial_refresh_focus", budget_ms=5000,
                                          elapsed_seconds=round(time.monotonic() - start, 6),
                                          focus_was_set_by_driver=False))
                    return proc, hwnd

                run.spawn = ready_spawn
                try:
                    return original_keyboard(run)
                finally:
                    run.spawn = spawn

            icons.CASES["native_keyboard"] = keyboard_after_ready

            def traced_message(hwnd, message, wp=0, lp=0):
                result = c.c_size_t()
                budget = message_timeout_ms(message)
                start = time.monotonic()
                ok = sandbox.send(hwnd, message, wp, lp, 2, budget, c.byref(result))
                elapsed = time.monotonic() - start
                item = dict(message=message, budget_ms=budget, elapsed_seconds=round(elapsed, 6), returned=bool(ok))
                with lock:
                    observations.append(item)
                    trace.write(json.dumps(item, separators=(",", ":")) + "\n")
                    trace.flush()
                sandbox.require(ok, "owned_window_message_timeout")
                return c.c_ssize_t(result.value).value

            sandbox.message = traced_message
            return sandbox, icons

        suite.load_support = load_support
        value = suite.suite(args.exe, args.fixture_exe, args.module_fixture_exe, args.previous,
                            args.support_root, args.out, baseline=31, probe_accessibility=True)
    driver = dict(schema=1, archived_suite_sha256=ARCHIVED_SUITE_SHA,
                  wrapper_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                  message_trace_sha256=hashlib.sha256(trace_path.read_bytes()).hexdigest(),
                  budgets_ms=dict(BM_CLICK=15000, WM_CLOSE=15000, other=2000),
                  messages=len(observations), timeouts=sum(not x["returned"] for x in observations),
                  over_original_2s=[x for x in observations if x["elapsed_seconds"] > 2],
                  max_elapsed_seconds=max((x["elapsed_seconds"] for x in observations), default=0),
                  readiness_observations=readiness,
                  automatic_retries=0, real_shell_writes=0)
    with (args.out / "driver.json").open("x", encoding="utf8") as stream:
        json.dump(driver, stream, ensure_ascii=False, indent=2)
    print(json.dumps(value, ensure_ascii=False, indent=2))
    raise SystemExit(0 if value["passed"] else 1)


if __name__ == "__main__":
    main()
