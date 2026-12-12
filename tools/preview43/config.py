"""Pinned cumulative settings43 delivery and preview42 rollback identities."""
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
Q = Path(r"F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3")
VERSION = "0.6.0-preview.43"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.42"
NEW_SHA = "8ed152e2015483f96e99fcdc0036861c5154957ea46e3ac9adcd4d3573faba76"
OLD_SHA = "0b7ffe231346c0ba8bef7ef1d105eced436de300498da4eaeeb1e2f0b16f22eb"
TREE = "d541256d57b054b0787eb996db44db29f43c27e13bb781519b6095ef977c2dec"
CLASS = "HarborDesk.SettingsPanel.v1"
GENERAL_CLASS = "HarborDesk.ApplicationSettings.v2"
CONTROL_IDS = (*range(6800, 6805), *range(6810, 6815), *range(6820, 6829),
               *range(6830, 6833), *range(6900, 6907))
OLD_CONTROL_IDS = tuple(i for i in CONTROL_IDS if i != 6832)
STYLE_LINES = ("calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed",
               "countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed",
               "PASS widget-style42 native matrices and lifecycle")
SETTINGS_CASES = {
    'controls_hidden_tab_order', 'edit_focus_cancel_reload_zero_write',
    'explicit_save_all_fields_and_qa_startup', 'english_dark_scale_actual_consumer',
    'traditional_simplified_and_light_actual_consumer', 'five_scales_and_native_scroll_reachability',
    'invalid_draft_save_failure_reverts_ui', 'qa_disable_and_neighbor_preservation',
    'external_file_guard_and_reload_recovery', 'foreign_startup_preserved_and_failure_visible',
    'original_settings_consume_shared_language_theme_scale', 'escape_cancel_fonts_brush_released',
    'qa_key_cleanup'}
CHECKS = {
    "Clock": ("--clock-check", "PASS clock rules, native controls and in-window expiry"),
    "Performance": ("--performance-check", "PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume"),
    "Calendar": ("--calendar-check", "PASS calendar rules and hidden native controls"),
    "Capture": ("--capture-check", "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"),
    "Countdown": ("--countdown-days-check", "PASS countdown-days rules, storage and hidden native controls"),
    "Taskbar": ("--taskbar-check", "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"),
    "Organizer": ("--icon-collections-check", "图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }"),
    "WidgetStyle": ("--widget-style-check", "\n".join(STYLE_LINES)),
    "Settings": ("--settings-check", "PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves"),
}
OLD_SETTINGS_CHECK = "PASS hidden unified settings panel: explicit grouped saves, cancel, rollback-compatible preferences and close"
ROUTES = {"Clock": "--clock", "Performance": "--performance", "Calendar": "--calendar", "Capture": "--capture", "Countdown": "--countdown-days", "Taskbar": "--taskbar", "Organizer": "--icon-collections", "Settings": "--settings"}


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_json(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def inventory(root):
    result = {}
    for path in sorted(Path(root).rglob("*")):
        need(not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400, "source_reparse_point")
        if path.is_file():
            result[path.relative_to(root).as_posix()] = sha(path)
    return result


def tree_digest(files):
    return digest(json.dumps(sorted(files.items()), ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


def expected_check(name, version):
    return OLD_SETTINGS_CHECK if name == "Settings" and str(version) == "42" else CHECKS[name][1]


def check_output(name, version, output):
    lines = output.strip().splitlines()
    if name != "Settings" or str(version) != "43":
        need("\n".join(lines) == expected_check(name, version), "check_output_mismatch:" + name)
        return {"summary": "\n".join(lines)}
    need(len(lines) == 15 and lines[-1] == CHECKS[name][1], "settings43_output_shape")
    rows = [json.loads(line) for line in lines[:-1]]
    cases, life = rows[:13], rows[13]
    need({r.get('native_case') for r in cases} == SETTINGS_CASES
         and all(r.get('status') == 'PASS' for r in cases), "settings43_cases_failed")
    need(all(life.get(k) is True for k in ('private_desktop_closed', 'original_thread_desktop_restored',
              'foreground_unchanged', 'temporary_profile_removed'))
         and life.get('real_run_written') is False, "settings43_lifecycle_failed")
    cleanup = next(r for r in cases if r['native_case'] == 'qa_key_cleanup')
    need(cleanup.get('temporary_hkcu') is True and cleanup.get('neighbor_preserved') is True
         and cleanup.get('real_run_written') is False
         and cleanup.get('key', '').startswith('Software\\HarborDesk.Settings43QA-'), "settings43_HKCU_guard_failed")
    return {"native_cases": 13, "lifecycle": life, "temporary_HKCU_cleanup": cleanup}
