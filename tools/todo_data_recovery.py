"""Exercise hot replacement, bad/future store handling and recovery in two normal todo windows."""

import argparse
import datetime as dt
import json
import os
import re
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from native_widget_probe import control, digest, from_menu, run_dock, stamp
from p1_window_smoke import U, bind
from p2_actions_smoke import until
from todo_views_smoke import ALL, ALL_MENU, TODAY, TODAY_MENU, SAVE, STATUS, TASKS, create, press, rows, text

enabled = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)


def replace(path, data, *, keep_mtime=False):
    old = path.stat() if keep_mtime else None
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        stream.write(data)
        name = stream.name
    if old:
        os.utime(name, ns=(old.st_atime_ns, old.st_mtime_ns))
    os.replace(name, path)
    if old:
        new = path.stat()
        assert new.st_size == old.st_size and new.st_mtime_ns == old.st_mtime_ns and new.st_ino != old.st_ino


def wait_for(fn, label):
    try:
        return until(fn)
    except RuntimeError as exc:
        raise AssertionError(label) from exc


def check(exe):
    proof = {"exe_sha256": digest(exe)}
    with tempfile.TemporaryDirectory(prefix="HarborTaskData-") as td:
        root = Path(td)
        cfg = root / TASKS
        def hot(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (a, _), from_menu(dock, desk, TODAY_MENU, TODAY) as (b, _):
                create(a, "协作甲", dt.date.today().isoformat())
                wait_for(lambda: rows(a) == rows(b), "initial view propagation")
                raw = cfg.read_bytes()
                assert raw.count("协作甲".encode()) == 1
                good, n = re.subn(rb'("revision"\s*:\s*)1\b', rb'\g<1>2', raw.replace("协作甲".encode(), "协作乙".encode()))
                assert n == 1 and len(good) == len(raw)
                replace(cfg, good, keep_mtime=True)
                wait_for(lambda: all(any(s.endswith("  协作乙") for s in rows(h)) for h in (a, b)),
                         "same-size, same-mtime atomic replacement was not picked up by both views")
                proof["new_file_id_observed_at_identical_size_and_mtime"] = True

                for key, bad in (("damaged", b"{broken"), ("future", b'{"version":22,"tasks":[]}')):
                    replace(cfg, bad)
                    bad_stamp = stamp(cfg)
                    wait_for(lambda: all(not enabled(control(h, SAVE)) for h in (a, b)),
                             f"{key}: Save stayed enabled on unreadable task data")
                    assert all(rows(h) and "协作乙" in rows(h)[0] for h in (a, b)), (key, rows(a), rows(b))
                    notice = [text(h, STATUS) for h in (a, b)]
                    assert all("只读" in s or "无法读取" in s or "不可用" in s for s in notice), notice
                    press(a, SAVE); press(b, SAVE)
                    assert stamp(cfg) == bad_stamp
                    replace(cfg, good)
                    wait_for(lambda: all(bool(enabled(control(h, SAVE))) for h in (a, b)),
                             f"{key}: repaired file did not re-enable editing")
                    assert all(rows(h) and "协作乙" in rows(h)[0] for h in (a, b))
                    proof[key + "_read_only_preserved_and_recovered"] = True
        run_dock(exe, root, hot)

        cold_bytes = b'{"version":99,"tasks":[]}'
        replace(cfg, cold_bytes)
        before = stamp(cfg)
        def cold(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (h, _):
                assert not rows(h) and not enabled(control(h, SAVE))
                assert text(h, STATUS), "missing read-only status"
                press(h, SAVE)
        run_dock(exe, root, cold)
        assert stamp(cfg) == before
        proof["cold_future_file_preserved_on_open_and_close"] = True
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    print(json.dumps(check(p.parse_args().exe), ensure_ascii=False, indent=2))
