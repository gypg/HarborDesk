"""Open both real Dock versions on a private desktop. Never press a system wallpaper setter."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import sys
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from edge_fullscreen_smoke import MONITORINFO, get_monitor, get_monitor_info
from field_weather_restart import caption, child
from music_import_smoke import profile_env
from native_widget_probe import control, digest, from_menu, getpid, photograph, rect, run_dock, stamp
from p1_window_smoke import bind, U
from wallpaper_panel_smoke import CLASS, MENU, JOURNAL, enabled

BASE = 'HarborDesk Dock 0.6.0-preview.29'
DEV = BASE + '+wallpaper-target.1'
BUTTONS = (5903, 5907, 5904, 5905, 5906)


def require(condition, label):
    if not condition:
        raise ValueError(label)


def cli(exe, args, env, code=0):
    p = subprocess.run([str(exe), *args], env=env, capture_output=True, timeout=30,
                       creationflags=subprocess.CREATE_NO_WINDOW)
    require(p.returncode == code, 'process did not return expected status')
    return p.stdout.decode('utf8').strip()


def physical_bounds(hwnd):
    set_context = bind(U, 'SetThreadDpiAwarenessContext', w.HANDLE, w.HANDLE)
    old = set_context(-4)
    require(old, 'cannot select physical coordinates')
    try:
        h = get_monitor(hwnd, 0)
        info = MONITORINFO(); info.cbSize = c.sizeof(info)
        require(h and get_monitor_info(h, c.byref(info)), 'cannot resolve monitor for owned window')
        r = info.rcMonitor
        return [r.left, r.top, r.right, r.bottom]
    finally:
        require(set_context(old), 'cannot restore caller DPI context')


def valid_record():
    def state(right):
        return {'placement': 4, 'monitors': [
            {'monitor_id': 'QA-LEFT', 'path': 'C:\\QA\\left.bmp'},
            {'monitor_id': 'QA-RIGHT', 'path': 'C:\\QA\\' + right}]}
    return {'version': 1, 'transaction_id': 'qa-one-claim', 'phase': 'applied',
            'original': state('right.bmp'), 'candidate': state('chosen.bmp'),
            'ownership': [{'component': {'kind': 'monitor', 'monitor_id': 'QA-RIGHT'}, 'status': 'owned'}]}


def run(new, old, probe, out, *, expected_new=DEV, expected_old=BASE):
    new, old, probe = [p.resolve(strict=True) for p in (new, old, probe)]
    out = out.resolve(); out.mkdir(parents=True, exist_ok=False)
    base_env = {k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_')}
    base_env.update(profile_env(out/'commands')); checks = []
    def ok(condition,name):
        require(condition, name); checks.append(name)
    ok(cli(new,['--version'],base_env) == expected_new, 'development version with distinct build label')
    ok(cli(old,['--version'],base_env) == expected_old, 'unmodified previous Dock')
    require(digest(new) != digest(old), 'identical executables')
    hashes = {p: digest(p) for p in (new, old, probe)}
    fresh = out/'fresh'; protected = out/'protected'; recovery = out/'recovery'
    fixtures = [(protected,b'{"version":99,"private_fixture":"preserve"}'),
                (recovery,json.dumps(valid_record(),separators=(',',':')).encode())]
    previous_stamps = {}
    for local, data in fixtures:
        wal = local/JOURNAL; wal.parent.mkdir(parents=True); wal.write_bytes(data); previous_stamps[wal] = stamp(wal)
    for executable, local, tag in [(new,fresh,'fresh'),(new,recovery,'new-pending'),(old,recovery,'old-pending'),
                                    (new,recovery,'new-again'),(old,protected,'old-future'),(new,protected,'new-future')]:
        def visit(dock, desk):
            with from_menu(dock, desk, MENU, CLASS) as (h, pid):
                found = w.DWORD(); getpid(h,c.byref(found))
                require(found.value == pid and pid != 0, 'wrong panel owner')
                target = child(h,5907)
                ok(bool(target) == (executable == new), tag + ': correct button for this binary')
                status = caption(control(h,5901))
                if local == fresh:
                    ok('选择本机图片' in status and caption(target)=='预览此屏幕' and caption(target) in status
                       and caption(control(h,5904)) in status, 'fresh explains both actual preview buttons')
                    btns = [control(h,k) for k in BUTTONS]; bounds = [rect(b) for b in btns]
                    ok(all(r[2]>r[0] and r[3]>r[1] for r in bounds) and
                       all(a[2]<=b[0] for a,b in zip(bounds,bounds[1:])), 'five action buttons have distinct bounds')
                    ok([bool(enabled(b)) for b in btns] == [True,False,False,False,True], 'no preview before selecting an image')
                    next_tab = bind(U,'GetNextDlgTabItem',w.HWND,w.HWND,w.HWND,w.BOOL)
                    ok(next_tab(h,btns[0],False)==btns[-1] and next_tab(h,btns[-1],True)==btns[0], 'enabled Tab and reverse Tab order')
                    b = physical_bounds(h)
                    ok(cli(probe,list(map(str,b)),base_env)=='unique_display','real window and COM agree on one physical target')
                    b[0]+=1
                    ok(cli(probe,list(map(str,b)),base_env,3)=='no_unique_display', 'one-pixel-mismatched physical bounds do not match')
                    photograph(desk,h,out/'fresh-panel.png')
                else:
                    complete = local == recovery
                    ok(('发现未完成' if complete else '损坏或版本较新') in status and not enabled(control(h,5903))
                       and not enabled(control(h,5904)) and bool(enabled(control(h,5905)))==complete
                       and (not target or not enabled(target)),tag+': recovery controls match journal')
            if local != fresh:
                ok(stamp(local/JOURNAL)==previous_stamps[local/JOURNAL], tag+': unchanged journal after natural close')
        with patch.dict(os.environ,dict(base_env,**profile_env(local)),clear=True):
            run_dock(executable,local,visit)
    ok(not (fresh/JOURNAL).exists(), 'fresh open and close left no journal')
    ok(all(digest(p)==v for p,v in hashes.items()), 'all three tested binaries unchanged')
    report = dict(scope='private_desktop_real_dock_and_readonly_single_monitor_COM', developer_sha256=hashes[new],
                  previous_sha256=hashes[old], probe_sha256=hashes[probe], checks=checks, normal_dock_panel_pairs=6,
                  screenshot_sha256=digest(out/'fresh-panel.png'), system_setter_requested=False,
                  physical_mixed_dpi='not_tested', physical_wallpaper_apply_restore='not_tested')
    (out/'result.json').open('x',encoding='utf8',newline='\n').write(json.dumps(report,indent=2)+'\n')
    print('PASS',len(checks),'checks;',report['normal_dock_panel_pairs'],'Dock/panel pairs')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('new','old','probe','out'): p.add_argument(key,type=Path)
    args=p.parse_args(); run(args.new,args.old,args.probe,args.out)
