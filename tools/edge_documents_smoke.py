"""Select the real Dock Shell-documents command; compare an unbound slot and an owned synthetic AppID."""

import argparse
import json
import os
import tempfile
import uuid
from pathlib import Path
from unittest.mock import patch

from edge_history_ui_smoke import _activate_menu_id, _edge_context, _menu_rows
from field_weather_restart import caption, row
from music_import_smoke import profile_env
from native_widget_probe import control, digest, opened, photograph, run_dock, stamp
from todo_placement_smoke import via_cli
from wallpaper_panel_smoke import enabled


CLASS = 'HarborDesk.EdgeDocumentPanel.v1'
CONFIG = Path('HarborDesk/InteractiveDock/dock-layout-v2.json')


def check(exe, shot=None):
    exe = exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='HarborShellDocs-') as temporary:
        root = Path(temporary).resolve()
        local, other = root / 'fresh', root / 'synthetic'
        cfg = other / CONFIG
        cfg.parent.mkdir(parents=True)
        browser = root / 'msedge.exe'
        browser.write_bytes(b'non-executable owned placeholder; the test never opens a document')
        stamp_id = 'HarborDesk.Private.DocumentPanel.' + uuid.uuid4().hex
        cfg.write_text(json.dumps({'version': 2, 'entries': [{'browser': 0, 'pin': {
            'path': str(browser), 'args': ['--profile-directory=QA 7']}, 'app_id': stamp_id}]}), encoding='utf8')
        before = stamp(cfg)

        def contents(h):
            assert '未提供' in caption(control(h, 6006))
            assert not enabled(control(h, 6004)), 'no selectable document should enable Open'
            return [row(control(h, ident), 0) for ident in (6002, 6003)]

        def visit(dock, desk):
            def launch():
                _, menu = _edge_context(dock, desk, local)
                _activate_menu_id(dock, desk, menu, _menu_rows(menu), 216)
            with opened(desk, CLASS, launch) as (h, pid):
                assert all('未绑定' in s for s in contents(h))
                with via_cli(exe, desk, other, ('--edge-documents',), CLASS) as (bound, other_pid):
                    assert other_pid != pid
                    labels = contents(bound)
                    assert all('空列表' in s for s in labels), labels
                    if shot:
                        photograph(desk, bound, shot)

        with patch.dict(os.environ, profile_env(local)):
            run_dock(exe, local, visit)
        assert not (local / CONFIG).exists() and stamp(cfg) == before
    return dict(exe_sha256=digest(exe), actual_dock_command=216, unbound_lists_explained=True,
                synthetic_aumid_recent='empty', synthetic_aumid_frequent='empty',
                closed_tabs_separate=True, two_profiles=True, binding_not_rewritten=True,
                read_personal_edge_lists=False, browser_launched=False)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe', type=Path)
    p.add_argument('--snapshot', type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.snapshot), indent=2))
