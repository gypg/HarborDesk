"""Build a labelled music self-check experiment from the exact frozen 836 files.

Only the new experiment tree is writable. Existing outputs are refused.
"""
import sys
sys.dont_write_bytecode = True
import argparse
import datetime
import difflib
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

BASE_MANIFEST_SHA = "3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef"
MEMBER = "crates/music-panel/src/win32.rs"
DEPENDENCIES = "crates/music-panel/Cargo.toml"


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def once(text, before, after):
    if text.count(before) != 1:
        raise ValueError("exact baseline anchor mismatch")
    return text.replace(before, after, 1)


def transform(original, mode, trace):
    text = original
    if mode not in ("stages", "worker", "ime"):
        raise ValueError("unsupported experiment mode")
    if mode != "stages":
        init = ""
        if mode == "ime":
            init = '''
            // This short-lived worker creates only hidden, synthetic self-check
            // controls. The interactive music window never uses this path.
            if unsafe {
                windows_sys::Win32::UI::Input::Ime::ImmDisableIME(
                    windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                )
            } == 0 {
                return Err("无法隔离隐藏音乐自检线程的输入法".into());
            }
'''
        wrapper = '''pub(super) fn self_check() -> Result<(), String> {
    std::thread::Builder::new()
        .name("HarborMusicHiddenCheck".into())
        .spawn(|| {
INIT
            self_check_on_hidden_thread()
        })
        .map_err(|error| format!("无法创建隐藏音乐自检线程：{error}"))?
        .join()
        .map_err(|_| "隐藏音乐自检线程意外退出".to_string())?
}

fn self_check_on_hidden_thread() -> Result<(), String> {'''.replace("INIT", init)
        text = once(text, "pub(super) fn self_check() -> Result<(), String> {", wrapper)
    if not trace:
        return text
    helper = '''fn hidden_stage(enabled: bool, stage: &str) {
    if enabled {
        eprintln!("MUSIC_HIDDEN_STAGE {stage}");
    }
}

'''
    text = once(text, 'unsafe extern "system" fn window_proc(', helper + 'unsafe extern "system" fn window_proc(')
    text = once(text, '''        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            0
        }''', '''        WM_CLOSE => {
            let hidden = with_widget(|widget| widget.test_mode).unwrap_or(false);
            hidden_stage(hidden, "wm_close.destroy.begin");
            unsafe { DestroyWindow(hwnd) };
            hidden_stage(hidden, "wm_close.destroy.end");
            0
        }''')
    text = once(text, '''        WM_DESTROY => {
            unsafe { KillTimer(hwnd, TIMER_POLL) };
            let surface = LYRICS.with(|slot| slot.borrow_mut().take());
            drop(surface);
            with_widget(|widget| {
                widget.media = Default::default();
                widget.queue.close();
            });''', '''        WM_DESTROY => {
            let hidden = with_widget(|widget| widget.test_mode).unwrap_or(false);
            hidden_stage(hidden, "wm_destroy.enter");
            unsafe { KillTimer(hwnd, TIMER_POLL) };
            let surface = LYRICS.with(|slot| slot.borrow_mut().take());
            hidden_stage(hidden, "lyrics_drop.begin");
            drop(surface);
            hidden_stage(hidden, "lyrics_drop.end");
            with_widget(|widget| {
                hidden_stage(hidden, "media_reset.begin");
                widget.media = Default::default();
                hidden_stage(hidden, "media_reset.end");
                hidden_stage(hidden, "queue_close.begin");
                widget.queue.close();
                hidden_stage(hidden, "queue_close.end");
            });''')
    text = once(text, '''        WM_NCDESTROY => {
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            WINDOW.with(|slot| {
                slot.borrow_mut().take();
            });
            MAIN_HWND.with(|slot| slot.set(0));
            result
        }''', '''        WM_NCDESTROY => {
            let hidden = with_widget(|widget| widget.test_mode).unwrap_or(false);
            hidden_stage(hidden, "wm_ncdestroy.default.begin");
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            hidden_stage(hidden, "wm_ncdestroy.default.end");
            hidden_stage(hidden, "widget_drop.begin");
            WINDOW.with(|slot| {
                slot.borrow_mut().take();
            });
            hidden_stage(hidden, "widget_drop.end");
            MAIN_HWND.with(|slot| slot.set(0));
            result
        }''')
    text = once(text, '''    let hwnd = create_window(Some(&profile), true, false)?;''', '''    hidden_stage(true, "window.create.begin");
    let hwnd = create_window(Some(&profile), true, false)?;
    hidden_stage(true, "window.create.end");''')
    text = once(text, '''    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    check?;''', '''    if unsafe { IsWindow(hwnd) } != 0 {
        hidden_stage(true, "close.send.begin");
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        hidden_stage(true, "close.send.end");
    }
    check?;''')
    text = once(text, '''    harbor_music_playback::self_check()?;
    Ok(())''', '''    hidden_stage(true, "playback.self_check.begin");
    harbor_music_playback::self_check()?;
    hidden_stage(true, "playback.self_check.end");
    hidden_stage(true, "self_check.success");
    Ok(())''')
    return text


def build(root, name, mode, trace=True):
    if not name or any(c not in "abcdefghijklmnopqrstuvwxyz0123456789-" for c in name):
        raise ValueError("invalid experiment label")
    now = datetime.datetime.now().time()
    if datetime.time(7, 30) <= now < datetime.time(7, 41):
        raise ValueError("reserved frame-measurement window: no build")
    root = Path(root).resolve(strict=True)
    proof = root / "base31-manifest.json"
    if sha(proof) != BASE_MANIFEST_SHA:
        raise ValueError("frozen manifest SHA mismatch")
    entries = json.loads(proof.read_text("utf-8"))["files"]
    if len(entries) != 836 or any(sha(root / "base31" / e["path"]) != e["sha256"] for e in entries):
        raise ValueError("frozen 836-file baseline mismatch")
    output = root / "variants" / name
    output.mkdir(parents=True, exist_ok=False)
    original = (root / "base31" / MEMBER).read_text("utf-8")
    source = root / "source"
    member = source / MEMBER
    member.write_text(transform(original, mode, trace), "utf-8", newline="\n")
    dependencies_before = (root / "base31" / DEPENDENCIES).read_text("utf-8")
    dependencies_after = dependencies_before
    if mode == "ime":
        dependencies_after = once(dependencies_before, '    "Win32_UI_Input_KeyboardAndMouse",',
                                  '    "Win32_UI_Input_Ime",\n    "Win32_UI_Input_KeyboardAndMouse",')
    (source / DEPENDENCIES).write_text(dependencies_after, "utf-8", newline="\n")
    subprocess.run(["rustfmt", "--edition", "2021", "--config", "skip_children=true", str(member)], check=True)
    after = member.read_text("utf-8")
    patch = "".join(difflib.unified_diff(original.splitlines(keepends=True), after.splitlines(keepends=True),
                                         fromfile="a/" + MEMBER, tofile="b/" + MEMBER))
    patch += "".join(difflib.unified_diff(dependencies_before.splitlines(keepends=True), dependencies_after.splitlines(keepends=True),
                                          fromfile="a/" + DEPENDENCIES, tofile="b/" + DEPENDENCIES))
    with (output / "experiment.patch").open("x", encoding="utf-8", newline="\n") as f:
        f.write(patch)
    source_files = {p.relative_to(source).as_posix(): sha(p) for p in sorted(source.rglob("*")) if p.is_file()}
    changed = [e["path"] for e in entries if source_files.get(e["path"]) != e["sha256"]]
    allowed = {MEMBER, DEPENDENCIES} if mode == "ime" else {MEMBER}
    if len(source_files) != 836 or set(changed) != allowed:
        raise ValueError("experiment changed files outside hidden music module")
    with (output / "source-manifest.json").open("x", encoding="utf-8") as f:
        json.dump(source_files, f, ensure_ascii=False, indent=2)
    command = ["cargo", "build", "--offline", "--locked", "-j2", "-p", "harbor-dock-preview"]
    env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"))
    with (output / "build.log").open("xb") as log:
        subprocess.run(command, cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    for filename in ("HarborDock.exe", "HarborDock.pdb"):
        artifact = root / "target/debug" / filename
        if artifact.exists():
            shutil.copyfile(artifact, output / filename)
    receipt = {"schema": 1, "kind": "hidden-music-diagnostic-development", "mode": mode, "trace": trace,
               "baseline_manifest_sha256": BASE_MANIFEST_SHA, "changed_files": changed,
               "exe_sha256": sha(output / "HarborDock.exe"), "source_manifest_sha256": sha(output / "source-manifest.json"),
               "patch_sha256": sha(output / "experiment.patch"), "command": command, "released": False}
    with (output / "build.json").open("x", encoding="utf-8") as f:
        json.dump(receipt, f, ensure_ascii=False, indent=2)
    return receipt


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--name", required=True)
    p.add_argument("--mode", choices=("stages", "worker", "ime"), required=True)
    p.add_argument("--no-trace", action="store_true")
    a = p.parse_args()
    print(json.dumps(build(a.root, a.name, a.mode, not a.no_trace), ensure_ascii=False))
