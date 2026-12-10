"""Exercise Moments on an isolated native desktop using owned media and two concurrent profiles."""

import argparse
import ctypes as c
import json
import shutil
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from clock_restart_smoke import get_menu
from field_weather_restart import caption, message, row
from native_widget_probe import (
    CMD,
    click,
    control,
    digest,
    from_edge_panel,
    from_menu,
    read,
    rect,
    run_dock,
    stamp,
    windows,
)
from p1_window_smoke import getpid, wait
from p2_actions_smoke import until
from pomodoro_position_smoke import completed_move
from todo_placement_smoke import via_cli
from upgrade_drop import _DropFiles, _alloc
from widget_layout_smoke import _locked_move_inputs, _unlocked_system_move
from widget_profile_isolation import direct

CLASS, MENU = "HarborDesk.Moments.v1", 160
BASE = Path("HarborDesk/Moments")
LIB, POS, PREF = (
    BASE / n
    for n in (
        "moments-library-v1.json",
        "position-v1.json",
        "WidgetLayout/moments-v1.json",
    )
)
PREV, NEXT, PAUSE, REMOVE, LIST, STATUS = range(5602, 5608)
FIXTURES = Path(__file__).resolve().parents[1] / "crates/moments-media/tests/fixtures"


class _CopyData(c.Structure):
    _fields_ = [("tag", c.c_size_t), ("length", w.DWORD), ("data", c.c_void_p)]


def drop_own_files(desk, hwnd, pid, temp, paths):
    """Marshal only media owned by this test to the Moments window it just opened."""
    owner = w.DWORD()
    assert (
        getpid(hwnd, c.byref(owner))
        and owner.value == pid
        and hwnd in windows(desk, CLASS)
    )
    assert temp.parent == Path(
        tempfile.gettempdir()
    ).resolve() and temp.name.startswith("HarborMomentsFlow-")
    assert paths and all(
        p.resolve(strict=True).is_relative_to(temp / "media") for p in paths
    )
    data = bytes(_DropFiles(c.sizeof(_DropFiles), w.POINT(5, 5), False, True))
    data += ("\0".join(map(str, paths)) + "\0\0").encode("utf-16-le")
    handle = _alloc(0x40, len(data))
    assert handle
    c.memmove(handle, data, len(data))
    # The window manager transfers the sending allocation to the receiver.
    received = message(hwnd, 0x49, len(data), handle)
    assert received, "Windows did not marshal the test shell drop"
    message(hwnd, 0x233, received)


def check(exe, previous):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = {"exe_sha256": digest(exe), "previous_sha256": digest(previous)}
    with tempfile.TemporaryDirectory(prefix="HarborMomentsFlow-") as tmp:
        root = Path(tmp).resolve()
        a, b = root / "profile A", root / "配置 B"

        def fixture(name, source="quadrants.png"):
            target = root / "media" / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(FIXTURES / source, target)
            return target

        p, q = fixture("甲/同 名.png"), fixture("乙/同 名.png")
        v, only_b = fixture("短片.avi", "color-bars.avi"), fixture("B/照片.png")
        extra = [fixture(f"更多/{i:02}.png") for i in range(61)]
        files = [p, q, v, only_b, *extra]
        initial = [stamp(path) for path in files]

        def count(h):
            return message(control(h, LIST), 0x18B)

        def current(h):
            return message(control(h, LIST), 0x188)

        def forward(desk, profile, paths):
            with direct(
                exe, desk, profile, args=("--moments", *map(str, paths)), cls=CLASS
            ) as second:
                assert wait(second.hProcess, 6500) == 0, (
                    "second launch did not exit after handing files to owner"
                )

        def exercise(dock, desk):
            with from_menu(dock, desk, MENU, CLASS) as (h, pid):
                assert count(h) == 0 and not (a / LIB).exists()
                click(
                    control(h, PAUSE)
                )  # freeze photo auto-advance during the workflow
                drop_own_files(desk, h, pid, root, [p, q, p])
                assert count(h) == 2 and current(h) == 0
                labels = [row(control(h, LIST), i) for i in range(2)]
                assert labels[0] != labels[1] and all(
                    "同 名.png" in x for x in labels
                ), labels
                assert read(a / LIB)["items"] == [str(p), str(q)]
                with via_cli(exe, desk, b, ("--moments", str(only_b)), CLASS) as (
                    other,
                    opid,
                ):
                    click(control(other, PAUSE))
                    assert opid != pid and count(other) == 1
                    b_before = stamp(b / LIB)
                    forward(desk, a, [v, q])
                    assert set(windows(desk, CLASS)) == {h, other}
                    assert (
                        count(h) == 3 and current(h) == 2 and stamp(b / LIB) == b_before
                    )
                    a_before = stamp(a / LIB)
                    forward(desk, b, [q])
                    assert (
                        read(b / LIB)["current"] == str(q)
                        and stamp(a / LIB) == a_before
                    )
                    forward(desk, a, [q, v])
                    assert stamp(a / LIB) == a_before and current(h) == 2
                    bad = _CopyData(0x1234, 0, None)
                    assert (
                        message(h, 0x4A, 0, c.addressof(bad)) == 0
                        and stamp(a / LIB) == a_before
                    )
                    assert count(other) == 2 and set(windows(desk, CLASS)) == {h, other}
                click(control(h, REMOVE))
                assert count(h) == 2 and read(a / LIB)["current"] == str(q)
                assert stamp(v) == initial[2]
                drop_own_files(desk, h, pid, root, extra)
                assert count(h) == 60 and read(a / LIB)["items"] == list(
                    map(str, [p, q, *extra[:58]])
                )
                click(control(h, PREV))
                assert current(h) == 1 and read(a / LIB)["current"] == str(q)
                before = stamp(a / LIB)
                completed_move(h, 180, 380)
                moved = _unlocked_system_move(h)
                until(
                    lambda: (
                        (a / POS).is_file()
                        and read(a / POS)["origin"] == list(moved[:2])
                    )
                )
                message(h, CMD, 4700)
                _locked_move_inputs(h)
                message(h, CMD, 4714)
                bounds = rect(h)
                assert bounds[1] < moved[1] and read(a / POS)["origin"] == bounds[:2]
                assert (
                    read(a / PREF)["prefs"] == {"locked": True, "scale": 200}
                    and stamp(a / LIB) == before
                )
                proof.update(
                    restored_rect=bounds,
                    namesakes_visible=True,
                    native_multifile_drop=True,
                    duplicates_preserve_selection_and_disk=True,
                    distinct_same_desktop_profiles=2,
                    handoff_to_correct_profile_in_both_directions=True,
                    refused_wrong_message=True,
                    cap=60,
                    selected_index_before_close=1,
                )

        run_dock(exe, a, exercise)
        stamps = [stamp(a / n) for n in (LIB, POS, PREF)]

        def legacy(dock, desk):
            with from_menu(dock, desk, 159, "HarborDesk.Almanac.v1") as (h, _):
                assert h

        run_dock(previous, a, legacy)
        assert stamps == [stamp(a / n) for n in (LIB, POS, PREF)]

        def reopen(dock, desk):
            message(dock, 0x0100, 0x77, 1)
            assert not get_menu(dock)
            with from_edge_panel(dock, desk, MENU, CLASS) as (h, _):
                click(control(h, PAUSE))
                assert (
                    current(h) == 1
                    and count(h) == 60
                    and rect(h) == proof["restored_rect"]
                )
                _locked_move_inputs(h)

        run_dock(exe, a, reopen)
        assert stamps == [stamp(a / n) for n in (LIB, POS, PREF)]
        assert [stamp(path) for path in files] == initial
        proof.update(
            old_almanac_used_and_three_moments_sidecars_unchanged=True,
            edge_keyboard_popup_opened=True,
            source_files_byte_identity_and_mtime_unchanged=len(files),
        )

        for name, raw in [
            ("damaged", b"{broken"),
            ("future", b'{"version":9,"keeper":"do not rewrite"}'),
        ]:
            local = root / name
            conf = local / LIB
            conf.parent.mkdir(parents=True)
            conf.write_bytes(raw)
            original = stamp(conf)

            def broken(dock, desk):
                with from_menu(dock, desk, MENU, CLASS) as (h, pid):
                    assert count(h) == 0 and "只读" in caption(control(h, STATUS))
                    drop_own_files(desk, h, pid, root, [q])
                    click(control(h, REMOVE))
                    assert count(h) == 0 and stamp(conf) == original

            run_dock(exe, local, broken)
            assert stamp(conf) == original
            proof[name + "_library_preserved"] = True
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", type=Path, required=True)
    args = p.parse_args()
    print(json.dumps(check(args.exe, args.previous), ensure_ascii=False, indent=2))
