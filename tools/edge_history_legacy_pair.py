"""Preserve the adjacent .22–.24 native history/rollback suites in the current checkout."""
import argparse
import json
from pathlib import Path

from edge_history_ui_smoke import _version, check


def pair(version, has_history):
    prefix = 'HarborDesk Dock 0.6.0-preview.'
    for number in (22, 23, 24):
        if version == f'{prefix}{number}' and has_history == (number > 22):
            return f'.{number}', f'.{number - 1}'
    raise ValueError('choose the original .22/.21, .23/.22 or .24/.23 menu contract')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe', type=Path)
    p.add_argument('--previous', type=Path, required=True)
    p.add_argument('--previous-has-history', action='store_true')
    a = p.parse_args()
    candidate, previous = pair(_version(a.exe.resolve(strict=True)), a.previous_has_history)
    print(json.dumps(check(a.exe, a.previous, previous, candidate_menu=candidate), ensure_ascii=True))
