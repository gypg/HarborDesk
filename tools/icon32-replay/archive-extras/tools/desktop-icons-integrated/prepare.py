"""Build the desktop-icons overlay from exact .31 (or historical .30) archives, outside W.

python -B -X utf8 tools/desktop-icons-integrated/prepare.py --base BASE30
    --module DESKTOP_ICONS_DEVELOPMENT --out NEW_DIRECTORY --baseline 31
No current workspace product source is used or written.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import zipfile

BASE_EXE = "0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef"
BASE_ZIP = "8623b01bdf6cae63ca8c5403a1cbc43933d3dae789356496e3ed6211e691cd6b"
MODULE_ZIP = "baaaa4860e701a0e9292d8e6894b982597483f6a8129b13cd0afa5515a6c37e5"
BASELINES = {
    30: dict(exe="development30-final3/HarborDock.exe", archive="spectrum30-source.zip",
             exe_sha=BASE_EXE, zip_sha=BASE_ZIP, version="0.6.0-preview.30",
             current_version="0.6.0-preview.30", files=None),
    31: dict(exe="development31-final-r2/HarborDock.exe", archive="island31-source.zip",
             exe_sha="e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e",
             zip_sha="566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524",
             manifest_sha="3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef",
             summary_sha="4cef73c7330fdee294e5f132673af9b9a7b63b0c4f1e3b5024c2bd1ce16c3185",
             version="0.6.0-preview.31", current_version="0.6.0-preview.32", files=836),
}


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def require(value, reason):
    if not value:
        raise ValueError(reason)


def extract(archive, target, prefix):
    """Only regular, unique, relative names under the explicitly selected prefix."""
    target = target.resolve()
    entries = {}
    with zipfile.ZipFile(archive) as source:
        for member in source.infolist():
            if member.is_dir() or not member.filename.startswith(prefix):
                continue
            require("\\" not in member.orig_filename, "archive_backslash_name")
            name = member.filename[len(prefix):]
            parts = PurePosixPath(name)
            require(name and not parts.is_absolute() and ".." not in parts.parts
                    and "\\" not in name and ":" not in name, "archive_path_refused")
            require(name.casefold() not in entries, "archive_duplicate_name")
            dest = target.joinpath(*parts.parts)
            require(dest.resolve().is_relative_to(target), "archive_outside_target")
            dest.parent.mkdir(parents=True, exist_ok=True)
            data = source.read(member)
            with dest.open("xb") as stream:
                stream.write(data)
            entries[name.casefold()] = hashlib.sha256(data).hexdigest()
    require(entries, "archive_empty")
    return entries


DESKTOP_ICONS_RS = '''//! Desktop-icon entry is explicit; merely running the Dock never opens the store.
use std::path::{Path, PathBuf};

fn profile(local: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
    let root = Path::new(local.ok_or("LOCALAPPDATA 不可用，桌面图标配置保持不变")?);
    if !root.is_absolute() {
        return Err("LOCALAPPDATA 必须为绝对路径".into());
    }
    Ok(root.join("HarborDesk").join("DesktopIcons"))
}

pub fn run() -> Result<(), String> {
    let local = std::env::var_os("LOCALAPPDATA");
    let dir = profile(local.as_deref())?;
    // Available only in an explicitly fixture-enabled development build. The
    // module verifies the registered never-input desktop before opening a port.
    #[cfg(feature = "desktop-icons-qa")]
    if let Some(fixture) = std::env::var_os("HARBOR_DESKTOP_ICONS_QA_FIXTURE") {
        return harbor_desktop_icon_visibility::run_fixture(&dir, Path::new(&fixture));
    }
    harbor_desktop_icon_visibility::run(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_is_absolute_dedicated_and_does_not_need_to_exist() {
        let p = profile(Some(std::ffi::OsStr::new(r"C:\\Synthetic AppData"))).unwrap();
        assert_eq!(p, PathBuf::from(r"C:\\Synthetic AppData\\HarborDesk\\DesktopIcons"));
        assert!(profile(None).is_err());
        assert!(profile(Some(std::ffi::OsStr::new("relative"))).is_err());
    }
}
'''

REGISTRATION_RS = '''fn registered_test_name(value: &str) -> bool {
    value.strip_prefix("HarborCaptureQA-").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn verify_test_registration(expected: &str, actual: &str, input: &str) -> Result<(), String> {
    if !registered_test_name(expected) || actual != expected || actual == input {
        return Err("拒绝在输入桌面或未登记桌面运行夹具".into());
    }
    Ok(())
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    const OWN: &str = "HarborCaptureQA-0123456789abcdef0123456789abcdef";
    #[test]
    fn only_exact_owned_never_input_desktop_is_accepted() {
        assert!(verify_test_registration(OWN, OWN, "Default").is_ok());
        assert!(verify_test_registration(OWN, OWN, OWN).is_err());
        assert!(verify_test_registration(OWN, "HarborCaptureQA-ffffffffffffffffffffffffffffffff", "Default").is_err());
    }
    #[test]
    fn malformed_and_ordinary_names_are_rejected() {
        for name in ["Default", "HarborCaptureQA-", "HarborCaptureQA-0123456789abcdef0123456789abcdeg",
                     "HarborCaptureQA-0123456789abcdef0123456789abcdef0"] {
            assert!(!registered_test_name(name));
            assert!(verify_test_registration(name, name, "Default").is_err());
        }
    }
}
'''


def overlay(root, baseline=30):
    changed = []

    def edit(name, before, after):
        file = root / name
        text = file.read_text(encoding="utf8")
        require(text.count(before) == 1, "exact_overlay_context_missing:" + name)
        file.write_text(text.replace(before, after), encoding="utf8", newline="\n")
        if name not in changed:
            changed.append(name)

    edit("Cargo.toml", '    "crates/dock-core",',
         '    "crates/desktop-icon-visibility",\n    "crates/dock-core",')
    if baseline == 31:
        edit("crates/dock-preview/Cargo.toml", 'version = "0.6.0-preview.31"',
             'version = "0.6.0-preview.32"')
    edit("crates/dock-preview/Cargo.toml", "[dependencies]\n",
         '[features]\n# Explicit private-desktop file-Shell test port; absent from normal builds.\n'
         'desktop-icons-qa = ["harbor-desktop-icon-visibility/qa-fixture"]\n\n'
         '[dependencies]\nharbor-desktop-icon-visibility = { path = "../desktop-icon-visibility" }\n')
    edit("crates/desktop-icon-visibility/Cargo.toml",
         '# This independent development slice does not edit the parent workspace.\n'
         '# Remove this table when the main workspace integrates the crate.\n[workspace]\n\n', "")
    edit("crates/dock-preview/src/main.rs", "mod edge;", "mod edge;\nmod desktop_icons;")
    edit("crates/dock-preview/src/main.rs", '    "--spectrum | --spectrum-check |',
         '    "--desktop-icons | --desktop-icons-check | --spectrum | --spectrum-check |')
    edit("crates/dock-preview/src/main.rs", '        [a] if a == "--spectrum" =>',
         '        [a] if a == "--desktop-icons" => desktop_icons::run(),\n'
         '        [a] if a == "--desktop-icons-check" => {\n'
         '            harbor_desktop_icon_visibility::self_check()?;\n'
         '            println!("PASS desktop icons: synthetic Shell transaction and clean restoration; no system changes");\n'
         '            Ok(())\n        }\n        [a] if a == "--spectrum" =>')
    edit("crates/dock-preview/src/main.rs", '                            | "--spectrum"',
         '                            | "--spectrum"\n                            | "--desktop-icons"')
    edit("crates/dock-preview/src/actions.rs", "    Spectrum,", "    Spectrum,\n    DesktopIcons,")
    edit("crates/dock-preview/src/actions.rs", '    (173, "音频频谱", Action::Spectrum),',
         '    (173, "音频频谱", Action::Spectrum),\n'
         '    (175, "桌面图标管理", Action::DesktopIcons), // 174 is reserved for the active island.')
    edit("crates/dock-preview/src/actions.rs", '        Spectrum => launch_child("--spectrum", "音频频谱"),',
         '        Spectrum => launch_child("--spectrum", "音频频谱"),\n'
         '        DesktopIcons => launch_child("--desktop-icons", "桌面图标管理"),')
    edit("crates/dock-preview/src/actions.rs",
         "                168, 169, 173\n" if baseline == 31 else "                169, 173\n",
         "                168, 169, 173, 175\n" if baseline == 31 else "                169, 173, 175\n")
    edit("crates/dock-preview/src/actions.rs", "                Action::Spectrum,\n",
         "                Action::Spectrum,\n                Action::DesktopIcons,\n")
    edit("crates/dock-preview/src/actions.rs", "        assert_eq!(panel(113), None);",
         "        assert_eq!(panel(113), None);\n"
         + ("        assert_eq!(panel(174), Some(Action::ActivityIsland));\n" if baseline == 31
            else "        assert_eq!(panel(174), None);\n") +
         "        assert_eq!(panel(175), Some(Action::DesktopIcons));")
    # Prefix the existing help without changing the spectrum/music instructions.
    edit("crates/dock-preview/src/window.rs", 'MessageBoxW(h,wide("面板菜单的',
         'MessageBoxW(h,wide("面板菜单的“桌面图标管理”仅在点击隐藏/显示时更改图标；正常关闭按接管条件恢复。旧恢复记录需明确点击恢复。\\n\\n面板菜单的')
    target = root / "crates/dock-preview/src/desktop_icons.rs"
    require(not target.exists(), "new_entry_already_exists")
    target.write_text(DESKTOP_ICONS_RS, encoding="utf8", newline="\n")
    changed.append("crates/dock-preview/src/desktop_icons.rs")
    # Private native-port degradation also needs a responsive never-input window.
    # Exact registration also makes the normal native-port degradation test
    # responsive; the file-Shell port itself remains compiled out of normal EXEs.
    edit("crates/desktop-icon-visibility/src/window.rs", '    #[cfg(feature = "qa-fixture")]\n    if fixture.is_some() {\n        prepare_fixture_thread()?;\n',
         '    if fixture.is_some() || std::env::var_os("HARBOR_DESKTOP_ICONS_QA_DESKTOP").is_some() {\n'
         '        prepare_fixture_thread()?;\n')
    edit("crates/desktop-icon-visibility/src/window.rs",
         "/// Only the explicitly fixture-enabled manager on the exact registered,\n"
         "/// never-input test desktop isolates its own IME thread. Production and the\n"
         "/// real-Shell manager always retain ordinary input-method behavior.",
         "/// Only an explicitly registered manager on its exact owned, never-input\n"
         "/// desktop isolates its own IME thread, including read-only unavailable-Shell\n"
         "/// tests. Unregistered launches retain ordinary IME behavior.")
    edit("crates/desktop-icon-visibility/src/window.rs",
         '#[cfg(feature = "qa-fixture")]\nfn prepare_fixture_thread()', 'fn prepare_fixture_thread()')
    edit("crates/desktop-icon-visibility/src/window.rs",
         '    if !expected\n        .strip_prefix("HarborCaptureQA-")\n'
         '        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))\n',
         '    if !registered_test_name(&expected)\n')
    edit("crates/desktop-icon-visibility/src/window.rs",
         '        if actual != expected || input_name? == actual {\n'
         '            return Err("拒绝在输入桌面或未登记桌面运行夹具".into());\n        }',
         '        verify_test_registration(&expected, &actual, &input_name?)?;')
    with (root / "crates/desktop-icon-visibility/src/window.rs").open("a", encoding="utf8", newline="\n") as stream:
        stream.write("\n" + REGISTRATION_RS)
    edit("crates/desktop-icon-visibility/README.md",
         "本目录的空 `[workspace]` 和独立 `Cargo.lock` 用于开发，接主线时移除该表并由主控更新根锁文件。",
         f"本副本已在独立 .{baseline} Dock 源码中加入 workspace；入口为 `HarborDock --desktop-icons`、"
         "`--desktop-icons-check` 和面板菜单 175，174 留给活动小岛。配置目录为 "
         "`%LOCALAPPDATA%/HarborDesk/DesktopIcons`。根锁文件只在本副本中更新。")
    edit("crates/desktop-icon-visibility/README.md",
         "正常二进制与真实 Shell 管理窗口保留 IME。QA 工具不切换桌面，不使用全局输入；原始失败单独保留。",
         "本叠加的普通二进制也接受 `HARBOR_DESKTOP_ICONS_QA_DESKTOP` 精确登记，仅在该线程确属登记的 "
         "`HarborCaptureQA-<32 hex>` 且不是输入桌面时隔离本线程 IME，供原生 Shell 不可用路径验收。"
         "未登记的正常启动保留 IME。QA 工具不切换桌面，不使用全局输入；原始失败单独保留。")
    return changed


def prepare(base, module, out, baseline=30):
    base, module, out = map(lambda p: Path(p).resolve(), (base, module, out))
    require(not out.exists(), "output_must_be_new")
    spec = BASELINES[baseline]
    exe = base / spec["exe"]
    archive = base / spec["archive"]
    mod_archive = module / "desktop-icons-source.zip"
    for path, expected in ((exe, spec["exe_sha"]), (archive, spec["zip_sha"]), (mod_archive, MODULE_ZIP)):
        require(sha(path) == expected, "frozen_input_hash_mismatch:" + path.name)
    if baseline == 31:
        for name, key in (("source31-manifest.json", "manifest_sha"), ("summary31.json", "summary_sha")):
            require(sha(base / name) == spec[key], "baseline31_proof_changed:" + name)
        manifest = json.loads((base / "source31-manifest.json").read_text(encoding="utf8"))["files"]
        with zipfile.ZipFile(archive) as source:
            actual = {entry.filename.removeprefix("HarborDesk/"): hashlib.sha256(source.read(entry)).hexdigest()
                      for entry in source.infolist() if not entry.is_dir()}
        require(len(actual) == len(manifest) == spec["files"] and
                actual == {i["path"]: i["sha256"] for i in manifest}, "baseline31_manifest_mismatch")
    out.mkdir(parents=True)
    root = out / "source"
    files = extract(archive, root, "HarborDesk/")
    mod_files = extract(mod_archive, root, "")
    # Keep all original bytes for exact patch readback; never modify frozen inputs.
    before = out / "before"
    for path in root.rglob("*"):
        if path.is_file():
            dest = before / path.relative_to(root)
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(path.read_bytes())
    changed = overlay(root, baseline)
    value = dict(schema_version=1, baseline=spec["version"], baseline_revision=baseline,
                 current_version=spec["current_version"],
                 baseline_exe=str(exe), baseline_exe_sha256=spec["exe_sha"],
                 baseline_source_zip=str(archive), baseline_source_zip_sha256=spec["zip_sha"],
                 module_source_zip_sha256=MODULE_ZIP, baseline_files=len(files),
                 module_files=len(mod_files), modified=changed,
                 evidence_kind=f"development_integration_on_{baseline}", released=False,
                 baseline_manifest_verified=baseline == 31, reserved_island_command=174,
                 desktop_icons_command=175, prepare_script_sha256=sha(__file__))
    (out / "prepared.json").write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf8")
    return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "module", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--baseline", type=int, choices=BASELINES, default=31)
    args = parser.parse_args()
    print(json.dumps(prepare(args.base, args.module, args.out, args.baseline), ensure_ascii=False, indent=2))
