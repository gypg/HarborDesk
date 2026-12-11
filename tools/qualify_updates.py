"""组合 .26 的 29 项原生回归，回退件必须匹配公开封存的 .25 SHA。"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

from qualify_appearance import APPEARANCE_CASE, INHERITED_CASES, _read_version, _sha256
from qualify_desktop import suite as desktop_suite


REQUIRED = INHERITED_CASES | {APPEARANCE_CASE, 'performance_panel', 'update_panel'}
PREVIOUS_PROOF = Path(__file__).resolve().parents[1] / 'docs/validation/preview-25.json'
PREVIOUS_VERSION = 'HarborDesk Dock 0.6.0-preview.25'
CANDIDATE_VERSION = 'HarborDesk Dock 0.6.0-preview.26'


def extra_cases(previous: Path, *, previous_preview=25) -> dict:
    """供相邻组合复用的五项命令；suite() 保持固定的 .26/.25 封存协议。"""
    if type(previous_preview) is not int or previous_preview not in (25, 26):
        raise ValueError('expected explicit previous preview 25 or 26')
    preview = str(previous_preview)
    updates = () if previous_preview == 25 else ('--previous-preview', preview)
    return {
        'performance_panel': ('performance_panel_smoke.py', '--previous', previous,
                              '--previous-preview', preview),
        'appearance': ('dock_appearance_smoke.py', '--previous', previous,
                       '--previous-has-appearance', '--previous-preview', preview),
        'music_lyrics': ('music_lyrics_ui_smoke.py', '--previous', previous,
                         '--previous-has-lyrics', '--previous-preview', preview),
        'music_transport': ('music_transport_smoke.py',),
        'update_panel': ('update_panel_smoke.py', '--previous', previous, *updates),
    }


def suite(exe: Path, previous: Path, out: Path) -> dict:
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    candidate_sha, previous_sha = _sha256(exe), _sha256(previous)
    public = json.loads(PREVIOUS_PROOF.read_bytes())
    if public.get('version') != PREVIOUS_VERSION or previous_sha != public.get('binary_sha256'):
        raise ValueError('rollback is not the qualified .25 executable')
    if candidate_sha == previous_sha:
        raise ValueError('candidate and rollback must have distinct bytes')
    if (_read_version(exe), _read_version(previous)) != (CANDIDATE_VERSION, PREVIOUS_VERSION):
        raise ValueError('expected the exact .26 candidate and actual .25 rollback')
    extra = extra_cases(previous)
    result = desktop_suite(exe, previous, out, previous_has_desktop=True,
                           candidate_edge_menu='.26', previous_edge_menu='.25', additional=extra)
    if (set(result['cases']) != REQUIRED or result['exe_sha256'] != candidate_sha
            or result['previous_sha256'] != previous_sha
            or (_sha256(exe), _sha256(previous)) != (candidate_sha, previous_sha)):
        raise ValueError('incomplete native suite or executable changed during regression')
    return result


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'previous', 'out'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args(argv)
    result = suite(args.exe, args.previous, args.out)
    print(json.dumps(result, ensure_ascii=True))
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
