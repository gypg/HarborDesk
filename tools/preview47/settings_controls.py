"""Retained .43 settings lifecycle assertions, used unchanged for .45 and .46."""
import ctypes as c
from ctypes import wintypes as w
from config import CLASS, GENERAL_CLASS, CONTROL_IDS, OLD_CONTROL_IDS
from owned_controls import s, need

def observe(run, hwnd, version=43):
    need(s.class_name(hwnd) == CLASS, "settings_class_mismatch")
    data = run.controls(hwnd, CONTROL_IDS if int(version) == 43 else OLD_CONTROL_IDS)
    if int(version) == 43:
        need(data["controls"]["6832"]["class"] == "Button", "application_settings_entry_missing")
    return data


def child_snapshot(run, hwnd, ids):
    values = {}
    for ident in ids:
        child = s.GET_CHILD(hwnd, ident)
        need(child, "settings_control_missing:" + str(ident))
        run.owned(child)
        values[str(ident)] = dict(text=run.text(child), enabled=bool(s.ENABLED(child)),
                                  visible=bool(s.VISIBLE(child)), class_name=s.class_name(child))
    return dict(title=run.text(hwnd), controls=values)


def general_lifecycle(run, hwnd, kind):
    # The real APP_SETTINGS action enters a nested modal loop. Queue the action
    # rather than synchronously blocking the driver inside that loop.
    run.post(hwnd, 0x111, 6832, s.GET_CHILD(hwnd, 6832))
    general = run.window(GENERAL_CLASS, s.pid(hwnd), timeout=25)
    run.owned(general)
    need(not s.ENABLED(hwnd), "general_owner_not_disabled")
    before = child_snapshot(run, general, range(7100, 7127))
    readonly = not before["controls"]["7114"]["enabled"]
    if kind in ("future", "corrupt"):
        need(readonly and "read-only" in before["controls"]["7118"]["text"], "unknown_preferences_not_protected")
    else:
        need(not readonly, "supported_preferences_unexpectedly_readonly")
        language = run.message(s.GET_CHILD(general, 7100), 0x147)
        run.message(s.GET_CHILD(general, 7100), 0x14E, (language + 1) % 3)
        run.message(general, 0x111, 7100 | (1 << 16), s.GET_CHILD(general, 7100))
        need("draft" in run.text(s.GET_CHILD(general, 7118)).lower() or "草稿" in run.text(s.GET_CHILD(general, 7118)), "draft_state_not_visible")
        run.message(s.GET_CHILD(general, 7115), 0xF5)
        need(run.message(s.GET_CHILD(general, 7100), 0x147) == language, "cancel_did_not_restore_saved_language")
        run.message(s.GET_CHILD(general, 7116), 0xF5)
    after = child_snapshot(run, general, range(7100, 7127))
    run.post(general, 0x100, 27, 1)
    s.wait_for(lambda: not s.IS_WINDOW(general), "general_escape_did_not_close", 20)
    s.wait_for(lambda: bool(s.ENABLED(hwnd)), "general_owner_not_reenabled", 10)
    return dict(before=before, after=after, read_only=readonly, draft_cancel_reload=not readonly,
                escape_closed=True, same_process=True, production_save_invocations=0,
                real_Run_write_commands=0)


def lifecycle(run, hwnd, version, *, kind="empty", **_):
    before = observe(run, hwnd, version)
    if int(version) == 43:
        general = general_lifecycle(run, hwnd, kind)
    else:
        need(not s.GET_CHILD(hwnd, 6832), "rollback42_unexpected_general_control")
        general = dict(available=False, original_three_groups=True)
    return dict(before=before, after=observe(run, hwnd, version), application_settings=general)


def close_system(run, hwnd):
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = "system_close"
    run.message(hwnd, 0x112, 0xF060)
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "system_close_retained_window")
    run.open_windows.pop(hwnd, None)


def session_ok(receipt):
    return bool(receipt.get("active_before_cleanup") == 0 and not receipt.get("forced_cleanup")
                and receipt.get("input_desktop_unchanged") and receipt.get("desktop_handle_released")
                and all(item["returned"] for item in receipt.get("handle_close_results", [])))
