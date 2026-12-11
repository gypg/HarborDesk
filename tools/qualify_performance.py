"""Run the 28 native .25 cases with the released .24 as the adjacent rollback."""

import argparse
import json
from pathlib import Path

from qualify_appearance import APPEARANCE_CASE, INHERITED_CASES, _read_version, _sha256
from qualify_desktop import suite as desktop_suite


REQUIRED = INHERITED_CASES | {APPEARANCE_CASE, 'performance_panel'}
PREVIOUS_PROOF = Path(__file__).resolve().parents[1] / 'docs/validation/preview-24.json'


def suite(exe, previous, out):
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    candidate_sha, previous_sha = _sha256(exe), _sha256(previous)
    if previous_sha != json.loads(PREVIOUS_PROOF.read_bytes())['binary_sha256']:
        raise ValueError('rollback is not the qualified .24 executable')
    if (_read_version(exe), _read_version(previous)) != (
        'HarborDesk Dock 0.6.0-preview.25', 'HarborDesk Dock 0.6.0-preview.24',
    ) or candidate_sha == previous_sha:
        raise ValueError('expected the .25 candidate and distinct .24 rollback')
    extra = {
        'performance_panel': ('performance_panel_smoke.py', '--previous', previous),
        'appearance': ('dock_appearance_smoke.py', '--previous', previous, '--previous-has-appearance'),
        'music_lyrics': ('music_lyrics_ui_smoke.py', '--previous', previous,
                       '--previous-has-lyrics', '--previous-preview', '24'),
        'music_transport': ('music_transport_smoke.py',),
    }
    result = desktop_suite(exe, previous, out, previous_has_desktop=True,
                           previous_edge_menu='.24', additional=extra)
    if (set(result['cases']) != REQUIRED or result['exe_sha256'] != candidate_sha
            or result['previous_sha256'] != previous_sha):
        raise ValueError('incomplete native suite or executable changed during regression')
    if result['passed']:
        from preview25_evidence import summarize
        summarize(candidate_sha, previous_sha, out)
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'previous', 'out'):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if suite(args.exe, args.previous, args.out)['passed'] else 1)
