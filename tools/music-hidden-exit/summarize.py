"""Read back every retained attempt and write a NEW path-free evidence summary."""
import sys
sys.dont_write_bytecode = True
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re

from replay_fix import MEMBER, DEPENDENCIES, scope_check
from run_hidden import qualifies

PATCH_SHA = "589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73"
ORIGINALS = {
    "30": "0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef",
    "31": "e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e",
}
FINAL = {
    "30": "e5d66ec3c10ad429d7b6d020e85a95046cdfecb218a180fa170557eef9560f42",
    "31": "74ce85d652597391b51f711d90c5b48c346a6c958edb8401fee1c07f3a09744c",
}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def read(path):
    return json.loads(Path(path).read_text("utf-8"))


def linked_file(directory, link):
    name = link["path"]
    p = PurePosixPath(name)
    require(p.parts and not p.is_absolute() and ".." not in p.parts
            and "\\" not in name and ":" not in name, "unsafe evidence link")
    path = directory.joinpath(*p.parts)
    require(path.resolve().is_relative_to(directory.resolve()), "evidence link escapes directory")
    require(sha(path) == link["sha256"], "linked evidence hash mismatch: " + name)
    return path


def receipt(root, name):
    directory = root / name
    path = directory / "result.json"
    r = read(path)
    for link in r.get("logs", []) + r.get("stack_samples", []):
        linked_file(directory, link)
    row = {"case": name, "receipt": name + "/result.json", "receipt_sha256": sha(path)}
    fields = ("result", "exe_sha256", "arguments", "elapsed_seconds", "timeout_seconds",
              "normal_exit", "exit_code", "timed_out", "operation_outcome", "failure",
              "forced_owned_cleanup", "private_desktop_closed", "physical_foreground_unchanged",
              "physical_input_desktop_unchanged", "owned_physical_foreground_seen",
              "native_playback_marker_reached", "interactive_default_ime_window_present",
              "interactive_default_ime_window_still_present", "normal_visible_exit_codes",
              "wav_exclusive_read_after_close", "checks", "stages", "stack_samples", "logs")
    row.update({k: r[k] for k in fields if k in r})
    if "arguments" in r:
        require(r["timeout_seconds"] == 25, "changed hidden timeout: " + name)
        require((r["result"] == "PASS") == qualifies(r), "hidden PASS policy mismatch: " + name)
        if r["result"] == "PASS":
            require(r["elapsed_seconds"] < 25, "hidden operation exceeded deadline: " + name)
    return row


def visible_pass(row, expected):
    return (row.get("result") == "PASS" and row.get("exe_sha256") == expected
            and row.get("normal_visible_exit_codes") == [0]
            and row.get("forced_owned_cleanup") is False
            and row.get("private_desktop_closed") is True
            and row.get("physical_foreground_unchanged") is True
            and row.get("wav_exclusive_read_after_close") is True
            and row.get("interactive_default_ime_window_present") is True
            and row.get("interactive_default_ime_window_still_present") is True
            and any(c.get("action") == "natural_end_advances_queue"
                    and c.get("result") == "PASS" for c in row.get("checks", [])))


def native_test_count(stdout):
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;", stdout)
    require(match is not None, "native test completion/count missing or filtered")
    require("tests::public_window_contract_and_isolated_queue_self_check" in stdout,
            "native hidden self-check test missing")
    return int(match.group(1))


def stack_evidence(root, row):
    result = []
    for link in row.get("stack_samples", []):
        sample = read(linked_file(root / row["case"], link))
        for process in sample["processes"]:
            missing = sum(not isinstance(t.get("stack"), list) for t in process["threads"])
            for thread in process["threads"]:
                frames = thread.get("stack")
                if not isinstance(frames, list):
                    continue
                symbols = [f.get("symbol", "") for f in frames]
                if "CtfImmLastEnabledWndDestroy" not in symbols:
                    continue
                chain = thread.get("wait_chain", [])
                peers = [n for n in chain if n.get("kind") == 8 and n.get("tid") != thread["tid"]]
                result.append({"sample": link["path"], "elapsed_seconds": sample["elapsed_seconds"],
                               "last_ime_window_destroy_wait": True,
                               "other_threads_without_readable_stack": missing,
                               "same_process_wait_peer": bool(peers) and all(n.get("pid") == process["pid"] for n in peers),
                               "wct_cycle_reported": thread.get("cycle")})
    return result


def attempt_rows(root):
    rows = {}
    for path in sorted(root.glob("*/result.json")):
        surface = read(path).get("surface")
        if surface is None:
            continue  # Version/build readbacks are separate from native GUI attempts.
        require(surface in ("private_desktop_never_activated",
                            "visible_windows_on_private_desktop_never_activated"),
                "unknown native evidence surface")
        rows[path.parent.name] = receipt(root, path.parent.name)
    return rows


def build_summary(root):
    root = Path(root).resolve(strict=True)
    rows = attempt_rows(root)
    originals, fixed, tests = {}, {}, {}
    for version in ("30", "31"):
        require(sha(root / ("original" + version) / "HarborDock.exe") == ORIGINALS[version], "original EXE hash mismatch")
        require(sha(root / "variants" / ("fixed" + version + "-final") / "HarborDock.exe") == FINAL[version], "final EXE hash mismatch")
        require(sha(root / "variants" / ("fixed" + version + "-final") / "experiment.patch") == PATCH_SHA, "final patch mismatch")
        replay = read(root / ("replayed" + version + "-replay.json"))
        require(replay["result"] == "PASS" and replay["integration_patch_sha256"] == PATCH_SHA,
                "patch replay failed or mismatched")
        require(replay["changed_files"] == sorted([MEMBER, DEPENDENCIES]), "patch scope mismatch")
        for n, digest in replay["files_after"].items():
            require(sha(root / ("replayed" + version) / n) == digest, "replayed source changed: " + n)
        source = root / ("source" if version == "31" else "replayed30")
        require(all(sha(source / n) == digest for n, digest in replay["files_after"].items()),
                "built source and replay differ")
        hidden = [rows["fixed" + version + "-hidden-r" + str(i)] for i in (1, 2)]
        require(all(r["result"] == "PASS" and r["exe_sha256"] == FINAL[version]
                    and r["arguments"] == ["--music-check"] and not r["stages"] for r in hidden),
                "missing final hidden repeat")
        original_name = "original30-stack-r2" if version == "30" else "original31-stack-r1"
        original = rows[original_name]
        evidence = stack_evidence(root, original)
        require(original["result"] == "FAIL" and original["timed_out"] is True
                and original["exe_sha256"] == ORIGINALS[version] and len(evidence) == 2,
                "missing original full timeout/stack evidence")
        for prefix, expected in (("visible-original", ORIGINALS[version]), ("visible-fixed", FINAL[version])):
            require(visible_pass(rows[prefix + version + "-r1"], expected), "visible regression failed")
        test = rows["fixed" + version + "-native-tests-r1"]
        build = read(root / ("fixed" + version + "-tests-build-r1") / "build.json")
        require(test["result"] == "PASS" and test["exe_sha256"] == build["exe_sha256"]
                and test["arguments"] == ["--test-threads=1", "--nocapture"], "native test identity/policy mismatch")
        count = native_test_count((root / test["case"] / "stdout.log").read_text("utf-8"))
        require(count == (19 if version == "31" else 18), "unexpected native test inventory")
        originals[version] = {"exe_sha256": ORIGINALS[version], "full_timeout_receipt": original["receipt"], "stack_evidence": evidence}
        fixed[version] = {"exe_sha256": FINAL[version], "hidden_repeats_seconds": [r["elapsed_seconds"] for r in hidden],
                          "natural_exit_code": 0, "replay_receipt": "replayed" + version + "-replay.json",
                          "source_files": replay["source_file_count"], "scope": replay["scope"]}
        tests[version] = {"passed": count, "failed": 0, "ignored": 0, "filtered_out": 0,
                          "receipt": test["receipt"], "exe_sha256": test["exe_sha256"]}
    before = {n: (root / "base31" / n).read_text("utf-8") for n in (MEMBER, DEPENDENCIES)}
    after = {n: (root / "source" / n).read_text("utf-8") for n in (MEMBER, DEPENDENCIES)}
    scope = scope_check(before, after)
    require(rows["worker-r1"]["result"] == "FAIL" and rows["worker-r1"]["timed_out"] is True
            and len(stack_evidence(root, rows["worker-r1"])) == 2, "worker-only control missing")
    require(rows["ime-r2"]["result"] == "PASS"
            and "MUSIC_HIDDEN_STAGE self_check.success" in rows["ime-r2"]["stages"], "IME stage control incomplete")
    result = {"schema": 1, "result": "PASS", "kind": "isolated-hidden-music-fix-validation",
              "originals": originals, "fixed_development_builds": fixed, "native_module_tests": tests,
              "patch_sha256": PATCH_SHA, "changed_files": [MEMBER, DEPENDENCIES], "scope": scope,
              "cause": "隐藏自检关闭最后一个 IME 窗口时在 IMM32/MSCTF 等待；专用线程单独对照仍失败，线程首个 HWND 前禁用 IME 后两版原命令均连续两次自然退出。",
              "evidence_boundary": "已定位本机最后 IME 窗口销毁等待；尚无 Windows 内部 COM 初始化停滞的更深层符号证据。",
              "screen": "全部 GUI 在从未切换为输入桌面的私有桌面运行；最终件所有隐藏和可见运行物理前台均保持。",
              "all_attempts": list(rows.values()), "earlier_failures_preserved": True,
              "release_state": "independent_development_fix_original_frozen_bytes_retained"}
    serialized = json.dumps(result, ensure_ascii=False)
    require(not re.search(r"[A-Za-z]:[\\/]|\\\\|/Users/|/home/", serialized), "absolute path leaked into public summary")
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    require(not a.output.exists(), "summary already exists")
    result = build_summary(a.root)
    with a.output.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
        f.write("\n")
    print(json.dumps({"result": result["result"], "attempts": len(result["all_attempts"]),
                      "fixed_development_builds": result["fixed_development_builds"],
                      "native_module_tests": result["native_module_tests"]}, ensure_ascii=False))
