"""Real visible music playback/close on a never-activated private desktop."""
import sys
sys.dont_write_bytecode = True
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import time

from native_session import Session, MUSIC, profile, require, save_new, sha, synthetic_wav, base


def run(exe, expected, output):
    exe, output = Path(exe).resolve(strict=True), Path(output).resolve()
    require(len(expected) == 64 and all(v in "0123456789abcdef" for v in expected), "explicit_sha256_required")
    require(sha(exe) == expected, "visible_executable_sha256_mismatch")
    output.mkdir(parents=True, exist_ok=False)
    fixtures = output / "fixtures"
    fixtures.mkdir()
    first, second = fixtures / "音乐自检-silent-alpha.wav", fixtures / "音乐自检-silent-beta.wav"
    synthetic_wav(first, 16)
    synthetic_wav(second, 1.25)
    env = profile(output / "profile")
    report = {"schema": 1, "result": "FAIL", "exe_sha256": expected, "checks": [],
              "surface": "visible_windows_on_private_desktop_never_activated", "silent_generated_wav_only": True}
    current = None
    started = time.monotonic()
    try:
        with Session(exe, ["--music-add", str(first), str(second)], env,
                     (output / "seed.stdout", output / "seed.stderr")) as s:
            current = s
            require(s.native.WaitForSingleObject(s.proc.process, 10000) == 0, "seed_cli_did_not_exit_naturally")
            code = w.DWORD()
            require(s.native.GetExitCodeProcess(s.proc.process, c.byref(code)) and code.value == 0,
                    "seed_cli_nonzero")
        with Session(exe, ["--music"], env) as s:
            current = s
            music = s.ready(MUSIC)
            require(s.send(s.control(music, 5801), 0x18b) == 2, "visible_queue_missing_two_real_wavs")
            get_ime = base.bind(c.WinDLL("imm32", use_last_error=True), "ImmGetDefaultIMEWnd", w.HWND, w.HWND)
            ime = get_ime(music)
            report["interactive_default_ime_window_present"] = bool(ime and s.native.IsWindow(ime))
            report["initial_resources"] = s.resources()
            def state(label, title=None):
                s.wait(lambda: label in s.child_text(music, 5809)
                       and (title is None or title in s.child_text(music, 5809)), "visible_status_missing:" + label)
                report["checks"].append({"action": label, "status": s.child_text(music, 5809)})
            s.click(music, 5805)
            state("正在播放", "alpha")
            s.click(music, 5806)
            state("已暂停", "alpha")
            s.click(music, 5806)
            state("继续播放", "alpha")
            s.click(music, 5808)
            state("正在播放", "beta")
            state("正在播放", "alpha")  # real 1.25 s EOF advances the existing queue
            report["checks"].append({"action": "natural_end_advances_queue", "result": "PASS"})
            report["playing_resources"] = s.resources()
            report["interactive_default_ime_window_still_present"] = bool(get_ime(music))
            require(report["interactive_default_ime_window_present"] == report["interactive_default_ime_window_still_present"],
                    "visible_input_method_window_changed")
            s.close_window(music)
            s.files_released((first, second))
            require(s.closed_codes == [0], "visible_close_did_not_exit_zero")
            report["normal_visible_exit_codes"] = s.closed_codes[:]
            report["wav_exclusive_read_after_close"] = True
        report.update(result="PASS", forced_owned_cleanup=False, private_desktop_closed=True,
                      physical_foreground_unchanged=True)
    except BaseException as error:
        report["failure"] = str(error)
        if current:
            report.update(forced_owned_cleanup=bool(current.forced_cleanup), private_desktop_closed=current.desktop is None,
                          physical_foreground_unchanged=current.native.GetForegroundWindow() == current.foreground)
    finally:
        report["elapsed_seconds"] = round(time.monotonic() - started, 3)
        save_new(output / "result.json", report)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--exe-sha256", required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    report = run(a.exe, a.exe_sha256, a.output)
    print(json.dumps(report, ensure_ascii=False))
    raise SystemExit(0 if report["result"] == "PASS" else 1)
