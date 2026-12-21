"""Record exact source locations used for the independent Dock overlay review."""
import argparse
import hashlib
import json
from pathlib import Path


def record(root, relative, terms):
    path = root / relative
    raw = path.read_bytes()
    lines = raw.decode("utf-8-sig").splitlines()
    return dict(path=str(path.resolve()), sha256=hashlib.sha256(raw).hexdigest(),
                matches={term: [i for i, line in enumerate(lines, 1) if term in line] for term in terms})


def review(reference_root, staged_root):
    r = Path(reference_root).resolve()
    lume = r / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild"
    glass = r / "02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard"
    return dict(read_only=True, scope="desktop_icon_entry_disable_exit_and_owned_private_desktop_ime",
                sources=[
                    record(lume, "apps/shell/desktop_icons_session.cpp", ["bool Apply(", "IconsDisable", "bool Shutdown()"]),
                    record(lume, "apps/shell/desktop_service_lifecycle.cpp", ["Shutdown()"]),
                    record(lume, "apps/shell/desktop_application.cpp", ['lifecycle.Add({"desktop-icons"']),
                    record(glass, "Controller.cs", ["case 2:", "DesktopVisibility.ToggleIcons()", "Prefs.HideDesktopIcons = false"]),
                    record(glass, "Program.cs", ["DesktopVisibility.Recover(", "DesktopVisibility.RestoreOriginal("]),
                    record(Path(staged_root), "crates/capture-panel/src/win32/ime.rs",
                           ["CtfImmLastEnabledWndDestroy", "fn prepare_registration(", "ImmDisableIME(GetCurrentThreadId())"]),
                ],
                conclusions={
                    "lume": "IconsDisable stops the runtime; Shutdown participates in service teardown and restore.",
                    "glassboard": "Explicit menu toggles visibility and saves preferences; startup/exit may keep icons hidden.",
                    "same_public_com_profile_wal_contract": False,
                    "adopted": "Explicit manager entry; preserve original visibility and external choices; no automatic startup re-hide.",
                    "private_desktop": "Exact owned/noninput desktop registration before thread-local IME isolation; ordinary launches keep IME.",
                })


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-root", type=Path, required=True)
    parser.add_argument("--staged-root", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    value = review(args.reference_root, args.staged_root)
    with args.out.open("x", encoding="utf8") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
    print(json.dumps(value, ensure_ascii=False, indent=2))
