"""Keep a scrolled native music queue stationary across playback ticks and an explicit refresh."""

import argparse
import json
import os
import tempfile
import time
from pathlib import Path
from unittest.mock import patch

from field_weather_restart import caption, message
from music_import_smoke import QUEUE, import_audio, profile_env, silence
from music_panel_smoke import CLASS, LIST, MENU, PAUSE, PLAY, REFRESH, STATUS
from native_widget_probe import click, control, digest, from_menu, run_dock, stamp
from p2_actions_smoke import until


def check(exe):
    with tempfile.TemporaryDirectory(prefix='HarborMusicScroll-') as tmp:
        root = Path(tmp).resolve()
        local = root / 'profile'
        audio = root / 'media'
        first = silence(audio / 'first.wav', 12)
        paths = [first, *(silence(audio / f'{n:03}.wav', 0.1) for n in range(64))]
        import_audio(exe, local, paths)
        saved = stamp(local / QUEUE)

        def exercise(dock, desk):
            with from_menu(dock, desk, MENU, CLASS) as (h, _):
                listing, status = control(h, LIST), control(h, STATUS)
                assert message(listing, 0x18B) == 65
                click(control(h, PLAY))
                until(lambda: '正在播放' in caption(status))
                assert message(listing, 0x0197, 32) == 0  # LB_SETTOPINDEX
                assert message(listing, 0x018E) == 32  # LB_GETTOPINDEX
                for _ in range(12):
                    time.sleep(0.1)
                    assert message(listing, 0x018E) == 32, 'a playback poll reset the visible queue'
                click(control(h, REFRESH))
                assert message(listing, 0x018E) == 32
                click(control(h, PAUSE))
                until(lambda: '已暂停' in caption(status))
                assert message(listing, 0x018E) == 32
                assert stamp(local / QUEUE) == saved

        with patch.dict(os.environ, profile_env(local)):
            run_dock(exe, local, exercise)
    return dict(exe_sha256=digest(exe), tracks=65, observed_scroll_anchor=32,
                steady_playback_samples=12, refresh_kept_anchor=True, pause_kept_anchor=True,
                queue_file_unchanged=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    print(json.dumps(check(parser.parse_args().exe), indent=2))
