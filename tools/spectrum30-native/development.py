"""Prepare/build/read back the isolated .30 development source and patch.

All root/entry-point changes are confined to --root/source. Original .28/.29
files are verified before and after. No Git index is used.
"""
from __future__ import annotations

import argparse
import datetime as dt
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import zipfile

sys.dont_write_bytecode = True
BASE_SHA = "aea8045813457f97d27d394c4b5e4f93487d979eb91fff3bbb305288af84e2a2"


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def files(root: Path) -> dict[str, str]:
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob("*")) if p.is_file()}


def verify_base(root: Path, theme: Path):
    """Bind the copied binary to the final receipt, freeze and exact source."""
    product = root / "baseline29/HarborDock.exe"
    proof = root / "baseline29/freeze.json"
    manifest = root / "base29-source-manifest.json"
    receipt = theme / "theme-native-final.json"
    frozen = json.loads(proof.read_text(encoding="utf-8-sig"))
    observed = json.loads(receipt.read_text(encoding="utf-8-sig"))
    digest = sha(product)
    if not (digest == frozen["binary_sha256"] == observed["candidate_sha256"]
            and frozen["source_manifest_sha256"] == sha(manifest)
            and observed["candidate_proof_sha256"] == sha(proof)
            and observed["passed"] and observed["status"] == "DEVELOPMENT_PASS"):
        raise RuntimeError(".29 binary / final receipt / source manifest pairing differs")
    entries = json.loads(manifest.read_text(encoding="utf-8-sig"))["files"]
    for row in entries:
        path = root / "base29-source" / row["path"]
        if sha(path) != row["sha256"] or path.stat().st_size != row["bytes"]:
            raise RuntimeError("copied .29 baseline source differs from paired manifest")
    shutil.copy2(receipt, root / "baseline29/theme-native-final.json")
    write_json(root / "base-pairing-verified.json", {
        "status": "passed", "binary_sha256": digest,
        "freeze_sha256": sha(proof), "source_manifest_sha256": sha(manifest),
        "receipt_sha256": sha(receipt), "source_files_matched": len(entries),
        "receipt_origin": "theme29-development-1/theme-native-final.json",
        "verified_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
    })


def call(root: Path, label: str, command: list[str], *, cwd=None, env=None, timeout=180):
    logs = root / "logs"
    logs.mkdir(exist_ok=True)
    output, error = logs / (label + ".stdout"), logs / (label + ".stderr")
    if output.exists() or error.exists():
        raise RuntimeError(f"refuse to overwrite existing invocation: {label}")
    start = time.monotonic()
    timed_out = False
    with output.open("wb") as out, error.open("wb") as err:
        process = subprocess.Popen(command, cwd=cwd, env=env, stdout=out, stderr=err,
                                   creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            code = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            process.kill()
            code = process.wait()
    result = {"argv": command, "exit_code": code, "timed_out": timed_out,
              "elapsed_seconds": round(time.monotonic() - start, 4),
              "stdout": str(output.relative_to(root)), "stderr": str(error.relative_to(root))}
    write_json(logs / (label + ".json"), result)
    print(json.dumps(result, ensure_ascii=True), flush=True)
    if code or timed_out:
        raise RuntimeError(f"{label} failed; see retained logs")
    return output.read_text(encoding="utf-8", errors="replace").strip()


def replace(path: Path, before: str, after: str):
    text = path.read_text(encoding="utf-8")
    if text.count(before) != 1:
        raise RuntimeError(f"expected exactly one integration point: {path.name}: {before[:60]}")
    path.write_text(text.replace(before, after), encoding="utf-8", newline="\n")


def check_patch_scope(names):
    existing = {"Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
                "crates/dock-preview/src/actions.rs", "crates/dock-preview/src/main.rs",
                "crates/dock-preview/src/window.rs"}
    prefixes = ("crates/audio-spectrum-core/", "crates/audio-spectrum-panel/", "tools/spectrum30-native/")
    for name in names:
        if name not in existing and not name.startswith(prefixes):
            raise RuntimeError("unrelated file in .30 integration patch: " + name)


def prepare(root: Path, theme: Path, worktree: Path):
    root.mkdir(parents=True, exist_ok=False)
    manifest_path = theme / "source-manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
    candidates = [theme / n / "HarborDock.exe" for n in ("development29", "development29-final", "development29-2")]
    observed = [{"path": str(p), "sha256": sha(p)} for p in candidates if p.is_file()]
    matching = next((Path(r["path"]) for r in observed if r["sha256"] == BASE_SHA), None)
    if matching is None:
        raise RuntimeError("specified .29 product SHA is not present; wait for a ready source-manifest")
    freeze = json.loads(matching.with_name("freeze.json").read_text(encoding="utf-8-sig"))
    if freeze["source_manifest_sha256"] != sha(manifest_path) or freeze["binary_sha256"] != BASE_SHA:
        raise RuntimeError("product freeze does not bind current source-manifest")
    base = root / "base29-source"
    base.mkdir()
    for row in manifest["files"]:
        relative = Path(row["path"])
        if relative.is_absolute() or ".." in relative.parts:
            raise RuntimeError("invalid source manifest path")
        source = theme / "source" / relative
        if sha(source) != row["sha256"] or source.stat().st_size != row["bytes"]:
            raise RuntimeError(f"source-manifest mismatch: {relative}")
        target = base / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
    shutil.copy2(manifest_path, root / "base29-source-manifest.json")
    protected = observed[:]
    previous = theme.parent / "settings28-fixedcapture-1"
    for p in previous.glob("*/HarborDock.exe"):
        protected.append({"path": str(p), "sha256": sha(p)})
    write_json(root / "protection-before.json", protected)
    shutil.copytree(base, root / "source")
    source = root / "source"
    for name in ("audio-spectrum-core", "audio-spectrum-panel"):
        shutil.copytree(worktree / "crates" / name, source / "crates" / name)
    shutil.copytree(worktree / "tools/spectrum30-native", source / "tools/spectrum30-native")
    local = root / "profile-cli" / "local"
    local.mkdir(parents=True)
    env = os.environ.copy()
    env.update(LOCALAPPDATA=str(local), APPDATA=str(local.parent / "roaming"), USERPROFILE=str(local.parent))
    version = call(root, "base29-version", [str(matching), "--version"], env=env, timeout=10)
    if version != "HarborDesk Dock 0.6.0-preview.29":
        raise RuntimeError(f"unexpected baseline --version: {version}")
    baseline = root / "baseline29"
    baseline.mkdir()
    shutil.copy2(matching, baseline / "HarborDock.exe")
    shutil.copy2(matching.with_name("freeze.json"), baseline / "freeze.json")
    verify_base(root, theme)
    write_json(root / "base-verification.json", {
        "status": "passed", "source_files": len(manifest["files"]),
        "source_manifest_sha256": sha(manifest_path), "version": version,
        "selected_product": str(matching), "binary_sha256": BASE_SHA,
        "requested_directory_mismatch": observed[0]["sha256"] != BASE_SHA,
        "observed_products": observed,
    })
    replace(source / "Cargo.toml", '    "crates/almanac-core",',
            '    "crates/audio-spectrum-core",\n    "crates/audio-spectrum-panel",\n    "crates/almanac-core",')
    dock = source / "crates/dock-preview"
    replace(dock / "Cargo.toml", 'version = "0.6.0-preview.29"', 'version = "0.6.0-preview.30"')
    replace(dock / "Cargo.toml", '[dependencies]',
            '[dependencies]\nharbor-audio-spectrum-panel = { path = "../audio-spectrum-panel" }')
    main = dock / "src/main.rs"
    replace(main, '    "--wallpaper | --wallpaper-check | --performance | --performance-check | ",',
            '    "--spectrum | --spectrum-check | --wallpaper | --wallpaper-check | --performance | --performance-check | ",')
    replace(main, '        [a] if a == "--settings" => harbor_settings_panel::run(),',
            '''        [a] if a == "--help" || a == "-h" => { println!("{USAGE}"); Ok(()) }
        [a] if a == "--spectrum" => harbor_audio_spectrum_panel::run(),
        [a] if a == "--spectrum-check" => {
            harbor_audio_spectrum_panel::self_check()?;
            println!("PASS hidden native spectrum: injected gain, zero PCM, no endpoint, pause, release and close; no native audio opened");
            Ok(())
        }
        [a] if a == "--settings" => harbor_settings_panel::run(),''')
    replace(main, '                            | "--performance"', '                            | "--spectrum"\n                            | "--performance"')
    actions = dock / "src/actions.rs"
    replace(actions, '    Performance,', '    Spectrum,\n    Performance,')
    replace(actions, '    (169, "统一设置", Action::Settings),',
            '    (169, "统一设置", Action::Settings),\n    (173, "音频频谱", Action::Spectrum),')
    replace(actions, '        Performance => launch_child("--performance", "系统性能"),',
            '        Spectrum => launch_child("--spectrum", "音频频谱"),\n        Performance => launch_child("--performance", "系统性能"),')
    replace(actions, '163, 164, 165, 168, 169]', '163, 164, 165, 168, 169, 173]')
    replace(actions, '                Action::Settings,', '                Action::Settings,\n                Action::Spectrum,')
    replace(actions, '            assert!(ids.insert(id) && !label.is_empty());',
            '            assert!(ids.insert(id) && !label.is_empty());\n            assert!(!(170..=172).contains(&id), "theme commands are reserved");')
    replace(dock / "src/window.rs", 'F8：贴到屏幕底部，再按一次还原。',
            '面板菜单的“音频频谱”默认不采音，点击开始后才读取默认播放设备；停止、隐藏或最小化会释放采样，恢复后需重新开始。\\n\\nF8：贴到屏幕底部，再按一次还原。')
    write_json(root / "prepared.json", {"status": "prepared", "base_sha256": BASE_SHA,
               "source": "source", "created_utc": dt.datetime.now(dt.timezone.utc).isoformat()})


def build(root: Path, tag: str):
    env = os.environ.copy()
    env.update(CARGO_TARGET_DIR=str(root / "target"), CARGO_BUILD_JOBS="1", CARGO_NET_OFFLINE="true")
    source = root / "source"
    call(root, tag + "-lock", ["cargo", "generate-lockfile", "--offline"], cwd=source, env=env)
    call(root, tag + "-tests", ["cargo", "test", "--offline", "--locked", "-j1", "-p", "harbor-audio-spectrum-core",
         "-p", "harbor-audio-spectrum-panel", "-p", "harbor-dock-preview", "--", "--test-threads=1"],
         cwd=source, env=env, timeout=600)
    call(root, tag + "-build", ["cargo", "build", "--offline", "--locked", "-j1", "-p", "harbor-dock-preview"],
         cwd=source, env=env, timeout=600)
    product = root / tag
    product.mkdir()
    shutil.copy2(root / "target/debug/HarborDock.exe", product / "HarborDock.exe")
    write_json(product / "development.json", {"released": False, "binary_sha256": sha(product / "HarborDock.exe"),
               "version": "0.6.0-preview.30", "source_files": files(source)})


def readback(root: Path):
    base, source = root / "base29-source", root / "source"
    before, after = files(base), files(source)
    patch_lines, changed = [], []
    for name in sorted(before.keys() | after.keys()):
        if before.get(name) == after.get(name):
            continue
        old, new = base / name, source / name
        old_text = old.read_text(encoding="utf-8").splitlines(keepends=True) if old.is_file() else []
        new_text = new.read_text(encoding="utf-8").splitlines(keepends=True) if new.is_file() else []
        patch_lines.append(f"diff --git a/{name} b/{name}\n")
        if not old.is_file():
            patch_lines.append("new file mode 100644\n")
        patch_lines.extend(difflib.unified_diff(old_text, new_text,
            fromfile="a/" + name if old.is_file() else "/dev/null",
            tofile="b/" + name if new.is_file() else "/dev/null"))
        changed.append(name)
    patch = root / "spectrum30.patch"
    check_patch_scope(changed)
    patch.write_text("".join(patch_lines), encoding="utf-8", newline="\n")
    replay = root / "patch-readback-source"
    shutil.copytree(base, replay)
    call(root, "patch-apply-check", ["git", "apply", "--check", str(patch)], cwd=replay)
    call(root, "patch-apply", ["git", "apply", str(patch)], cwd=replay)
    observed = files(replay)
    if observed != after:
        raise RuntimeError("patch readback differs from development source")
    protected = json.loads((root / "protection-before.json").read_text(encoding="utf-8"))
    for row in protected:
        if sha(Path(row["path"])) != row["sha256"]:
            raise RuntimeError("protected original EXE changed")
    write_json(root / "source-manifest.json", {"base_sha256": BASE_SHA,
        "files": [{"path": name, "sha256": digest, "bytes": (source / name).stat().st_size} for name, digest in sorted(after.items())]})
    write_json(root / "patch-readback.json", {"status": "passed", "patch_sha256": sha(patch),
        "changed_files": changed, "matching_files": len(after), "originals_preserved": protected})


def finalize(root: Path, tag: str, reports: list[Path]):
    product = root / tag
    binary = product / "HarborDock.exe"
    digest = sha(binary)
    build = json.loads((product / "development.json").read_text(encoding="utf-8"))
    if build["binary_sha256"] != digest or build["source_files"] != files(root / "source"):
        raise RuntimeError("current source/binary differs from exact completed build")
    replay = json.loads((root / "patch-readback.json").read_text(encoding="utf-8"))
    manifest = json.loads((root / "source-manifest.json").read_text(encoding="utf-8"))
    expected_files = {row["path"]: row["sha256"] for row in manifest["files"]}
    if replay["status"] != "passed" or expected_files != files(root / "source") or expected_files != files(root / "patch-readback-source"):
        raise RuntimeError("exact patch readback required")
    if replay["patch_sha256"] != sha(root / "spectrum30.patch"):
        raise RuntimeError("patch changed after readback")
    if len(reports) < 2:
        raise RuntimeError("two independent complete native reports required")
    checked = []
    observer = root / "source/tools/spectrum30-native/native_smoke.py"
    for path in reports:
        report = json.loads(path.read_text(encoding="utf-8"))
        if not (report["status"] == "DEVELOPMENT_NATIVE_PASS_DEVICE_PENDING"
                and report["binary_sha256"] == report["binary_after_sha256"] == digest
                and report["previous_sha256"] == report["previous_after_sha256"] == BASE_SHA
                and report["input_foreground_unchanged"]
                and report["observer_sha256"] == sha(observer)):
            raise RuntimeError("native report / final binary / observer pairing differs")
        for name, expected in report["helpers"].items():
            if sha(observer.parent / "_support" / name) != expected:
                raise RuntimeError("helper changed after native verification")
        checked.append({"path": path.relative_to(root).as_posix(), "sha256": sha(path),
                        "finished_local": report["finished_local"], "checks": len(report["checks"])})
    testlog = root / "logs" / (tag + "-tests.stdout")
    counts = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored", testlog.read_text(encoding="utf-8"))
    if not counts or any(int(row[1]) for row in counts):
        raise RuntimeError("final build test summary missing")
    archive = root / "spectrum30-source.zip"
    with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as zipped:
        for name in sorted(expected_files):
            zipped.write(root / "source" / name, "HarborDesk/" + name)
    freeze = {"proof_kind": "development-freeze", "released": False, "frozen": True,
        "version": "HarborDesk Dock 0.6.0-preview.30", "binary_sha256": digest,
        "previous_binary_sha256": BASE_SHA, "source_manifest_sha256": sha(root / "source-manifest.json"),
        "base_pairing_sha256": sha(root / "base-pairing-verified.json"),
        "patch_sha256": sha(root / "spectrum30.patch"), "source_zip_sha256": sha(archive),
        "patch_readback_sha256": sha(root / "patch-readback.json"), "native_reports": checked,
        "offline_tests": {"passed": sum(int(row[0]) for row in counts), "ignored": sum(int(row[2]) for row in counts),
                          "log": testlog.relative_to(root).as_posix(), "sha256": sha(testlog)},
        "status": "DEVELOPMENT_NATIVE_PASS_DEVICE_PENDING", "device_qualification": {
            "status": "pending", "reason": "dedicated_endpoint_not_explicitly_selected", "device_streams_opened": 0},
        "frozen_local": dt.datetime.now().astimezone().isoformat()}
    write_json(product / "freeze.json", freeze)
    write_json(root / "summary.json", freeze)
    print(json.dumps({"status": freeze["status"], "binary_sha256": digest,
                      "patch_sha256": freeze["patch_sha256"], "source_files": len(expected_files)}))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["prepare", "build", "readback", "verify-base", "finalize"])
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--theme", type=Path)
    p.add_argument("--worktree", type=Path, default=Path(__file__).resolve().parents[2])
    p.add_argument("--tag", default="development30")
    p.add_argument("--report", action="append", type=Path, default=[])
    a = p.parse_args()
    root = a.root.resolve()
    if a.action in ("prepare", "verify-base"):
        if a.theme is None:
            p.error("prepare requires --theme")
        if a.action == "prepare":
            prepare(root, a.theme.resolve(), a.worktree.resolve())
        else:
            verify_base(root, a.theme.resolve())
    elif a.action == "build":
        build(root, a.tag)
    elif a.action == "finalize":
        finalize(root, a.tag, [path.resolve() for path in a.report])
    else:
        readback(root)


if __name__ == "__main__":
    main()
