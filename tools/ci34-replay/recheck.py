"""Repeat a byte-verified prepared tree with its own Job, profile and new logs."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path

from audit_counts import summarize
from private_desktop import run
from replay import inventory, passed, public_audit, sha, tool, tree_digest, write_json


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--prepared', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--timeout', type=float, default=300)
    parser.add_argument('--doc', action='store_true', help='Run workspace doctests separately.')
    args = parser.parse_args()
    if not 0 < args.timeout <= 1200:
        parser.error('Timeout must be 1..1200s.')
    prepared = args.prepared.resolve(strict=True)
    prior = json.loads((prepared / 'receipt.json').read_text('utf-8'))
    before = inventory(prepared / 'source')
    if tree_digest(before) != prior['tested_tree']:
        raise ValueError('Prepared source differs from its original run.')
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    cargo = tool('cargo')
    started = datetime.now(timezone.utc).isoformat()
    execution = run(prepared / 'source', prepared / 'target', out, args.timeout,
        command=[cargo, 'test', '--offline', '--locked', '--workspace',
                 '--doc' if args.doc else '--all-targets', '-j2'],
        extra_env={'CARGO_HOME': str(prepared / 'cargo-home'), 'RUSTC': tool('rustc'),
                   'RUSTDOC': tool('rustdoc'), 'CARGO_NET_OFFLINE': 'true',
                   'PATH': str(Path(cargo).parent) + os.pathsep + os.environ['PATH']},
        idle_timeout=120, test_idle_only=True)
    audit = summarize(out)
    write_json(out / 'count-audit.local.json', audit)
    unchanged = inventory(prepared / 'source') == before
    result = {'schema': 1, 'kind': 'workspace_doctests' if args.doc else 'warm_prepared_tree_recheck',
              'version': prior['version'], 'tested_tree': prior['tested_tree'],
              'tested_files': len(before), 'prior_receipt_sha256': sha(prepared / 'receipt.json'),
              'started_utc': started, 'finished_utc': datetime.now(timezone.utc).isoformat(),
              'tested_tree_preserved': unchanged, 'execution': execution,
              'audit': public_audit(audit),
              'logs': {name: sha(out / name) for name in ('stdout.log', 'stderr.log')},
              'passed': passed(execution, audit, unchanged)}
    write_json(out / 'receipt.json', result)
    print(json.dumps(result, ensure_ascii=False))
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
