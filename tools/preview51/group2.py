"""Execute current frozen G2 tools; publish only derived receipts with actual execution."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import os
import re
import sys


def load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


def require(value, message):
    if not value:
        raise RuntimeError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, value):
    with Path(path).open('x', encoding='utf8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def sanitize(value):
    if isinstance(value, dict):
        clean = {}
        for key, item in value.items():
            if re.search(r'token|secret', key, re.I):
                if isinstance(item, str) and re.fullmatch('[0-9a-f]{64}', item):
                    clean[key if key.endswith('sha256') else key + '_sha256'] = item
                else:
                    encoded = item.encode('utf8') if isinstance(item, str) else json.dumps(item, sort_keys=True).encode()
                    clean[key + '_sha256'] = hashlib.sha256(encoded).hexdigest()
            else:
                clean[key] = sanitize(item)
        return clean
    if isinstance(value, list):
        clean = []
        protect_next = False
        for item in value:
            if protect_next and isinstance(item, str):
                clean.append('sha256:' + hashlib.sha256(item.encode()).hexdigest())
                protect_next = False
            else:
                clean.append(sanitize(item))
                protect_next = isinstance(item, str) and item.lower() in ('--token', '--secret')
        return clean
    return value


def invocation(args, builder, command, label, timeout=180, idle=120):
    out = args.stage / label
    require(not out.exists(), 'New exact inner execution required: ' + str(out))
    out.mkdir()
    before = builder.inventory(args.source)
    execution = builder.run(args.source, args.target, out, timeout,
        command=list(map(str, command)), idle_timeout=idle,
        extra_env={'CARGO_HOME': os.environ.get('CARGO_HOME', r'C:\Users\GYP\.cargo'),
                   'RUSTUP_HOME': os.environ.get('RUSTUP_HOME', r'C:\Users\GYP\.rustup')})
    preserved = builder.inventory(args.source) == before
    ok = execution['exit_code'] == 0 and execution['natural_exit'] and execution['job_empty_before_close'] \
        and execution['isolation_checks_passed'] and preserved
    save(out / 'inner-execution.json', {'passed': bool(ok), 'execution': execution,
        'source_tree': builder.tree_digest(before), 'source_preserved': preserved})
    require(ok, 'Inner execution failed; original preserved: ' + label)
    return out, execution


def cargo_build(args, builder, manifest, package=None, features=None):
    command = [builder.SHARED.tool('cargo'), 'build', '--offline', '--locked', '-j1']
    if manifest is not None:
        command += ['--manifest-path', str(args.source / manifest)]
    if package:
        command += ['-p', package]
    if features:
        command += ['--features', features]
    return invocation(args, builder, command, 'current-build-1', 1200, 360)


def result(args, builder, execution, details, raw_files, leaf='group2-current-verified.json'):
    inventory = builder.inventory(args.source)
    verified = {'schema': 1, 'passed': True, 'kind': args.kind,
        'product_sha256': sha(args.product), 'source': str(args.source), 'source_files': len(inventory),
        'source_tree': builder.tree_digest(inventory), 'manifest_sha256': sha(args.manifest),
        'execution': execution, 'source_preserved': True, 'runner_sha256': sha(Path(__file__)),
        'private_raw_sha256': {str(p.relative_to(args.stage)): sha(p) for p in raw_files},
        'details': sanitize(details)}
    save(args.stage / leaf, verified)
    print('PASS group2 current ' + args.kind + ': exact source/product and natural owned execution', flush=True)


def browser(args, builder):
    command = [sys.executable, '-B', '-X', 'utf8', args.source / 'tools/group2-browser-qa/run.py',
        '--kind', args.action, '--product', args.product, '--source', args.source, '--target', args.target,
        '--browser', args.browser, '--out', args.stage / 'current-native-1']
    out, execution = invocation(args, builder, command, 'current-native-1', 240, 180)
    raw = out / 'browser51-current-verified.json'
    details = json.loads(raw.read_bytes())
    require(details['passed'] and details['product_sha256'] == sha(args.product) and details['source_preserved'],
            'Browser private replay was not current-input successful')
    result(args, builder, execution, details, [raw], 'browser51-current-verified.json')


def compatibility(args, builder):
    require(args.old is not None, 'Exact original .50 product required')
    command = [sys.executable, '-B', '-X', 'utf8', args.source / 'tools/group2-compat-qa/native.py',
        '--product', args.product, '--old', args.old, '--source', args.source, '--out', args.stage / 'current-native-1']
    out, execution = invocation(args, builder, command, 'current-native-1', 240, 180)
    raw = out / 'group2-current-native-verified.json'
    details = json.loads(raw.read_bytes())
    require(details['passed'] and details['product_sha256'] == sha(args.product) and details['old_sha256'] == sha(args.old),
            'Compatibility private replay did not use exact current/old products')
    result(args, builder, execution, details, [raw, out / 'owned-native-1/processes.json'])


def style(args, builder):
    cargo_build(args, builder, 'tools/group2-style-qa/Cargo.toml')
    executable = args.target / 'debug/harbor-d08-production-qa.exe'
    require(executable.is_file(), 'Current compiled D08 production carrier required')
    command = [sys.executable, '-B', '-X', 'utf8', args.source / 'tools/group2-style-qa/production.py',
        '--executable', executable, '--workspace', args.source,
        '--out', args.stage / 'current-native-1/native6', '--temp', args.stage / 'current-native-1/profiles']
    out, execution = invocation(args, builder, command, 'current-native-1', 900, 360)
    raw = out / 'native6/result.json'; details = json.loads(raw.read_bytes())
    rows = details['rows']
    require(details['success'] and len(rows) == 6 and all(
        row['success'] and row['exit_code'] == 0 and row['natural'] and row['job_active_processes'] == 0
        and row['desktop_closed'] for row in rows), 'All six current D08 real consumers must naturally pass')
    rounds = {}
    for row in rows:
        file = out / 'native6' / row['name'] / 'rounds.json'
        rounds[row['name']] = json.loads(file.read_bytes())
    result(args, builder, execution, {'native6': details, 'rounds': rounds,
        'carrier_sha256': sha(executable)}, [raw])


def reminder_child(args):
    native = load_module('current_native_d09', args.source / 'tools/group2-reminder-qa/native.py')
    compat = load_module('current_native_compat', args.source / 'tools/group2-compat-qa/native.py')
    base_session, original_read = native.Session, Path.read_bytes
    roots = []
    class Session(base_session):
        def __init__(self, out):
            super().__init__(out)
            roots.append((self.root / 'HarborDesk/Todo/tasks-v1.json').resolve())
        def capture(self, hwnd, label):
            return compat.capture_native(self, hwnd, label)
    def read(path):
        if path.resolve() in roots:
            return compat.shared_bytes(path)
        return original_read(path)
    native.Session, Path.read_bytes = Session, read
    previous = sys.argv
    try:
        sys.argv = [str(args.source / 'tools/group2-reminder-qa/native.py'), args.action,
            '--out', str(args.stage / 'native'), '--exe', str(args.target / 'debug/harbor-group2-reminder-qa.exe')]
        native.main()
    finally:
        sys.argv = previous
        Path.read_bytes = original_read


def reminder(args, builder):
    cargo_build(args, builder, 'tools/group2-reminder-qa/Cargo.toml')
    command = [sys.executable, '-B', '-X', 'utf8', Path(__file__), '--kind', 'reminder-child',
        '--action', args.action, '--product', args.product, '--source', args.source,
        '--target', args.target, '--manifest', args.manifest, '--stage', args.stage / 'current-native-1']
    out, execution = invocation(args, builder, command, 'current-native-1', 240, 180)
    raw = out / 'native/receipt.json'; receipt = json.loads(raw.read_bytes())
    processes = out / 'native/processes.json'; jobs = json.loads(processes.read_bytes())
    require(receipt['success'] and not receipt['forced_cleanup'] and not jobs['forced_cleanup'] and jobs['active'] == 0
        and all(p['exit'] == 0 for p in jobs['processes']), 'Current D09 native processes did not all naturally finish')
    details = {'receipt': receipt, 'processes': jobs}
    files = [raw, processes]
    evidence = out / 'native/native-evidence.json'
    if evidence.is_file():
        details['native'] = json.loads(evidence.read_bytes()); files.append(evidence)
    if args.action == 'style':
        details['styles'] = {}
        for kind in ('all', 'today', 'date'):
            file = out / 'native' / (kind + '-style-evidence.json')
            details['styles'][kind] = json.loads(file.read_bytes()); files.append(file)
    result(args, builder, execution, details, files)


def device(args, builder):
    command = [sys.executable, '-B', '-X', 'utf8', args.source / 'tools/group2-device-qa/run.py',
        '--source', args.source, '--target', args.target, '--out', args.stage / 'current-native-1/device',
        '--stage', args.action, '--features']
    out, execution = invocation(args, builder, command, 'current-native-1', 240, 180)
    raw = out / 'device/receipt.json'; receipt = json.loads(raw.read_bytes())
    require(receipt['passed'], 'Current D07 stage did not pass')
    files = [raw]; details = {'receipt': receipt}
    observation = out / 'device/observation.json'
    if observation.is_file():
        details['native'] = json.loads(observation.read_bytes()); files.append(observation)
    result(args, builder, execution, details, files)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--kind', choices=['browser', 'compat', 'style', 'reminder', 'reminder-child', 'device'], required=True)
    parser.add_argument('--action', default='native')
    for name in ('source', 'product', 'target', 'manifest'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--browser', type=Path)
    parser.add_argument('--old', type=Path)
    parser.add_argument('--stage', type=Path)
    args = parser.parse_args()
    args.source, args.product, args.target, args.manifest = (getattr(args, n).resolve(strict=True)
        for n in ('source', 'product', 'target', 'manifest'))
    args.stage = (args.stage or Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'])).resolve(strict=True)
    require(args.stage.is_dir() and args.source not in args.stage.parents and args.source not in args.target.parents,
            'External current target and existing stage required')
    if args.kind == 'reminder-child':
        reminder_child(args)
        return 0
    builder = load_module('group2_frozen_builder', args.source / 'tools/cumulative-batch/build.py')
    functions = {'browser': browser, 'compat': compatibility, 'style': style, 'reminder': reminder, 'device': device}
    if args.kind == 'browser':
        require(args.browser is not None and args.browser.is_file() and args.action in ('edge', 'chrome', 'firefox', 'dock'),
                'Explicit browser file and native scope required')
    functions[args.kind](args, builder)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
