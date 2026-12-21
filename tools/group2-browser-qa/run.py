"""Run a pinned current-input production browser replay; retain private raw originals."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import os
import sys

HERE = Path(__file__).resolve().parent


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def inventory(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob('*')) if p.is_file()}


def sanitize(value):
    if isinstance(value, dict):
        result = {}
        for key, item in value.items():
            if key.lower() in ('token', 'secret') and isinstance(item, str):
                result[key + '_sha256'] = hashlib.sha256(item.encode('utf8')).hexdigest()
            else:
                result[key] = sanitize(item)
        return result
    if isinstance(value, list):
        return [sanitize(item) for item in value]
    return value


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--kind', choices=['edge', 'chrome', 'firefox', 'dock'], required=True)
    for name in ('product', 'source', 'target', 'browser'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    product, source, target, browser = (getattr(args, n).resolve(strict=True) for n in ('product', 'source', 'target', 'browser'))
    stage = Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY']).resolve() if args.out is None else args.out.resolve()
    if not stage.is_dir() or source in stage.parents or source in target.parents or target in source.parents:
        raise RuntimeError('External stage/target required')
    before = inventory(source)
    raw_root = stage / ('HarborEdgeHistoryUI-raw-' + args.kind)
    script = HERE / ('replay_dock.py' if args.kind == 'dock' else 'replay_firefox.py' if args.kind == 'firefox' else 'replay_chromium.py')
    server = target / 'debug/examples/browser51.exe'
    command = [str(script), '--out', str(raw_root), '--extension', str(HERE / 'extension')]
    if args.kind == 'dock':
        command += ['--product', str(product), '--edge', str(browser)]
    else:
        if not server.is_file():
            raise RuntimeError('Current-input Cargo example is required')
        command += ['--server', str(server), '--harness-product', str(product)]
        if args.kind == 'firefox':
            command += ['--firefox', str(browser)]
        else:
            command += ['--browser', args.kind, '--edge', str(browser)]
    spec = importlib.util.spec_from_file_location('current_browser_' + args.kind, script)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    old = sys.argv
    try:
        sys.argv = command
        exit_code = module.main()
    finally:
        sys.argv = old
    raw = json.loads((raw_root / 'verified.json').read_bytes())
    result = sanitize(raw)
    result.update(source=str(source), source_files=len(before), source_preserved=inventory(source) == before,
        product=str(product), product_sha256=sha(product), runner_sha256=sha(Path(__file__)),
        script_sha256=sha(script), original_private_receipt_sha256=sha(raw_root / 'verified.json'))
    if args.kind != 'dock':
        result['current_target_server_sha256'] = sha(server)
    result['passed'] = bool(exit_code == 0 and raw['passed'] and result['source_preserved'] and raw['job_active_before_close'] == 0)
    with (stage / 'browser51-current-verified.json').open('x', encoding='utf8') as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write('\n')
    if not result['passed']:
        raise RuntimeError('Original browser replay failed; private raw evidence retained')
    print('PASS browser51 ' + args.kind + ': actual native session identity and restored page; current source preserved; natural empty Job', flush=True)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
