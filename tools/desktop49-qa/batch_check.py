"""同一新累计输入的图标/任务栏原生复验，输出全部外置。"""
from __future__ import annotations
import argparse
import ctypes
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil

PASS = "PASS desktop49: current cumulative input, 5 icon and 11 taskbar native checks, exact target binaries and closed private Desktop/Job; original field conditions retained"
EXPECTED = {
    "desktop-icons-manager.exe": [
        "real_GetProp_SetProp_ShowWindow_transaction_restore", "real_ListView_MSAA_item_vs_blank",
        "cross_process_icon_parent_fault_sentinel_restore", "native_policy_buttons_idle_input_item_blank_WM_CLOSE",
        "native_policy_buttons_idle_input_item_blank_SC_CLOSE"],
    "desktop49-taskbar.exe": [
        "default_off_zero_writes", "primary_secondary_GetSetShow_hidden", "exact_restore_readback",
        "autohide_to_fullyhidden_switch", "external_ShowWindow_yield_and_sibling_restore",
        "replacement_HWND_reenroll_not_stale_restore", "saved_enabled_restart_restore_apply_disable",
        "atomic_Job_ready_WM_CLOSE_exit0_empty", "engine_transparency_core_report_switch_stop_restore",
        "cross_process_parent_fault_sentinel_exact_restore", "native_BUTTON_COMBOBOX_apply_WM_CLOSE_SC_CLOSE_restore"],
}


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def check(name, runner, native, digest, closes):
    require(name in EXPECTED, "Unlisted binary")
    require(runner["binary_sha256"] == digest, "Wrong current binary")
    require(runner["exit_code"] == 0 and runner["timeout"] is False and runner["job_active"] == 0,
            "Current native process did not exit naturally with empty Job")
    require(runner["input_desktop_switched"] is False, "Input Desktop switched")
    require(native["desktop"] == runner["desktop"], "Native Desktop mismatch")
    require(native["passed"] == EXPECTED[name], "Current native assertions missing or reordered")
    require(native["actual_explorer_writes"] == runner["actual_explorer_mutations"] == 0,
            "Unexpected actual Explorer mutation")
    require(runner["system_ABM_calls"] == 0, "Unexpected system ABM mutation")
    require(len(closes["desktop"]) == 1 and all(x["ok"] for x in closes["desktop"]), "Private Desktop did not close")
    require(len(closes["handles"]) == 3 and all(x["ok"] for x in closes["handles"]), "Native thread/process/Job handles did not close")
    return True


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--exe", type=Path, required=True)
    args = p.parse_args()
    source = Path(__file__).resolve().parents[2]
    root = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    require(not root.is_relative_to(source) and not target.is_relative_to(source), "QA/target must be external")
    original = Path(__file__).with_name("private-native-original.py")
    spec = importlib.util.spec_from_file_location("desktop49_original_native", original)
    native = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(native)
    closes = {"desktop": [], "handles": []}
    close_desktop, close_handle = native.u.CloseDesktop, native.k.CloseHandle
    def dclose(handle):
        ok = close_desktop(handle)
        closes["desktop"].append({"ok": bool(ok), "error": 0 if ok else ctypes.get_last_error()})
        return ok
    def hclose(handle):
        ok = close_handle(handle)
        closes["handles"].append({"ok": bool(ok), "error": 0 if ok else ctypes.get_last_error()})
        return ok
    native.u.CloseDesktop, native.k.CloseHandle = dclose, hclose
    output = []
    (root / "bin49").mkdir()
    for name in EXPECTED:
        built = target / "debug" / name
        require(built.is_file(), "Missing current compiled native binary")
        copied = root / "bin49" / name
        with copied.open("xb") as out:
            out.write(built.read_bytes())
        digest = sha(copied)
        require(digest == sha(built), "Current target and copied binary differ")
        closes["desktop"].clear(); closes["handles"].clear()
        run_root = root / ("native49-" + name.removesuffix(".exe"))
        okay = native.run(copied, run_root, timeout=45)
        runner = json.loads((run_root / "runner.json").read_bytes())
        assertions = json.loads((run_root / "native-receipt.json").read_bytes())
        check(name, runner, assertions, digest, closes)
        require(okay and sha(copied) == sha(built) == digest, "Native process or binary binding failed")
        output.append({"name": name, "sha256": digest, "built": str(built), "copied": str(copied),
                       "assertions": len(assertions["passed"]), "runner": runner, "closes": json.loads(json.dumps(closes)),
                       "field_pending": assertions["field_pending"]})
    result = {"schema": 1, "passed": True, "current_product": str(args.exe.resolve(strict=True)),
              "product_sha256": sha(args.exe), "source": str(source), "target": str(target),
              "binaries": output, "original_runner_sha256": sha(original),
              "actual_explorer_writes": 0, "system_ABM_calls": 0,
              "physical_and_external_qualification": "pending original conditions"}
    with (root / "desktop49-current-verified.json").open("x", encoding="utf-8", newline="\n") as f:
        json.dump(result, f, ensure_ascii=False, indent=2); f.write("\n")
    print(PASS)


if __name__ == "__main__":
    main()
