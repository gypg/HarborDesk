"""Validated .51/.50 todo rollback snapshots and edit-preserving upgrade reconciliation."""
from pathlib import Path
import argparse
import contextlib
import ctypes
import hashlib
import json
import os
import subprocess
import time
import uuid

STORE = 'tasks-v1.json'


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def pin(path):
    path = Path(path).resolve(strict=True)
    return {'path': str(path), 'sha256': sha(path.read_bytes()), 'bytes': path.stat().st_size}


def save(path, value):
    data = (json.dumps(value, ensure_ascii=False, indent=2) + '\n').encode('utf8')
    with Path(path).open('xb') as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def local(path):
    path = Path(path)
    require(path.is_absolute(), 'Absolute selected profile/artifact path required')
    require('..' not in path.parts, 'Parent traversal is outside selected profile')
    for ancestor in path.parents:
        if ancestor.exists():
            require(not ancestor.is_symlink() and not getattr(ancestor.stat(), 'st_file_attributes', 0) & 0x400,
                    'Reparse point in selected path')
    return path.resolve()


def document(raw, versions):
    require(len(raw) <= 8 * 1024 * 1024, 'Bounded todo document required')
    value = json.loads(raw)
    require(isinstance(value, dict) and set(value) <= {'version', 'tasks', 'deliveries'}
            and value.get('version') in versions and isinstance(value.get('tasks'), list), 'Todo schema mismatch')
    ids = [t.get('id') for t in value['tasks'] if isinstance(t, dict)]
    require(len(ids) == len(value['tasks']) and all(isinstance(v, str) for v in ids) and len(set(ids)) == len(ids),
            'Unique task identities required')
    require(isinstance(value.get('deliveries', []), list), 'Outbox schema mismatch')
    require(value['version'] != 1 or not value.get('deliveries'), 'Legacy document cannot contain an outbox')
    return value


def reconcile(original_raw, current_legacy_raw):
    """Keep current legacy edits; restore ACK only for exactly unchanged task snapshots."""
    old = document(original_raw, (1, 3))
    current = document(current_legacy_raw, (1,))
    if current['tasks'] == old['tasks']:
        return original_raw, {'exact_original_restored': True, 'retained_deliveries': len(old.get('deliveries', [])),
                              'current_task_identities': len(current['tasks'])}
    previous = {t['id']: t for t in old['tasks']}
    latest = {t['id']: t for t in current['tasks']}
    deliveries = []
    for delivery in old.get('deliveries', []):
        require(isinstance(delivery, dict) and isinstance(delivery.get('key'), dict), 'Outbox key mismatch')
        identity = delivery['key'].get('task_id')
        task = latest.get(identity)
        if task is not None and task == previous.get(identity) and delivery.get('task_revision') == task.get('revision'):
            deliveries.append(delivery)
    result = {'version': 3 if deliveries else 1, 'tasks': current['tasks']}
    if deliveries:
        result['deliveries'] = deliveries
    return (json.dumps(result, ensure_ascii=False, indent=2) + '\n').encode('utf8'), {
        'exact_original_restored': False, 'retained_deliveries': len(deliveries),
        'current_task_identities': len(current['tasks']),
        'changed_or_added_task_ids': sorted(k for k, v in latest.items() if v != previous.get(k)),
        'legacy_removed_task_ids': sorted(set(previous) - set(latest))}


def run_cli(product, args, out, label):
    command = [str(product), *map(str, args)]
    started = time.monotonic()
    result = subprocess.run(command, capture_output=True, timeout=30,
        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    (out / (label + '.stdout.log')).open('xb').write(result.stdout)
    (out / (label + '.stderr.log')).open('xb').write(result.stderr)
    save(out / (label + '.execution.json'), {'command': command, 'product': pin(product), 'exit_code': result.returncode,
        'natural_exit': True, 'elapsed_seconds': round(time.monotonic() - started, 3)})
    require(result.returncode == 0, 'Current product parser/export rejected: ' + label)


def prepare_rollback(product, profile, out):
    product, profile, out = local(product), local(profile), local(out)
    require(product.is_file() and profile.is_dir() and not out.exists() and not out.is_relative_to(profile),
            'New external rollback artifact required')
    current = profile / STORE
    before = current.read_bytes()
    document(before, (1, 3))
    out.mkdir(parents=True)
    (out / 'before.json').open('xb').write(before)
    run_cli(product, ['--todo-store-check', profile], out, 'current-check')
    run_cli(product, ['--todo-legacy-export', profile, out / 'next.json'], out, 'legacy-export')
    legacy = (out / 'next.json').read_bytes()
    require(document(legacy, (1,))['tasks'] == document(before, (1, 3))['tasks'], 'Export changed task identities or fields')
    require(current.read_bytes() == before, 'Profile changed during rollback preparation')
    value = {'schema': 1, 'passed': True, 'kind': 'rollback', 'profile': str(profile), 'product': pin(product),
        'expected_before_sha256': sha(before), 'next': pin(out / 'next.json'), 'snapshot': pin(out / 'before.json'),
        'parser_validated': True, 'profile_preserved': True}
    save(out / 'prepared.json', value)
    return value


def prepare_upgrade(product, profile, snapshot, out):
    product, profile, snapshot, out = map(local, (product, profile, snapshot, out))
    require(not out.exists() and not out.is_relative_to(profile) and not out.is_relative_to(snapshot),
            'New external upgrade artifact required')
    old_meta = json.loads((snapshot / 'prepared.json').read_bytes())
    require(old_meta['passed'] and old_meta['kind'] == 'rollback' and old_meta['profile'] == str(profile)
            and old_meta['snapshot'] == pin(snapshot / 'before.json'), 'Original rollback snapshot changed')
    before = (profile / STORE).read_bytes()
    merged, facts = reconcile((snapshot / 'before.json').read_bytes(), before)
    out.mkdir(parents=True)
    run_cli(product, ['--todo-store-check', profile], out, 'legacy-current-check')
    (out / 'before.json').open('xb').write(before)
    (out / 'next.json').open('xb').write(merged)
    validation = out / 'parser-input'
    validation.mkdir()
    (validation / STORE).open('xb').write(merged)
    run_cli(product, ['--todo-store-check', validation], out, 'merged-current-check')
    require((profile / STORE).read_bytes() == before, 'Legacy profile changed during reconciliation')
    value = {'schema': 1, 'passed': True, 'kind': 'upgrade', 'profile': str(profile), 'product': pin(product),
        'expected_before_sha256': sha(before), 'next': pin(out / 'next.json'), 'snapshot': pin(snapshot / 'before.json'),
        'parser_validated': True, 'profile_preserved': True, **facts}
    save(out / 'prepared.json', value)
    return value


@contextlib.contextmanager
def store_lock(profile):
    """The same persistent file and full-region native lock as Rust StoreLock."""
    path = profile / 'tasks-v1.json.lock'
    descriptor = os.open(path, os.O_CREAT | os.O_RDWR, 0o600)
    acquired = False
    deadline = time.monotonic() + 2
    if os.name == 'nt':
        import msvcrt
        from ctypes import wintypes as w
        class Overlapped(ctypes.Structure):
            _fields_ = [('internal', ctypes.c_size_t), ('internal_high', ctypes.c_size_t),
                ('offset', w.DWORD), ('offset_high', w.DWORD), ('event', w.HANDLE)]
        native = ctypes.WinDLL('kernel32', use_last_error=True)
        lock = native.LockFileEx
        lock.argtypes = [w.HANDLE, w.DWORD, w.DWORD, w.DWORD, w.DWORD, ctypes.POINTER(Overlapped)]
        lock.restype = w.BOOL
        unlock = native.UnlockFileEx
        unlock.argtypes = [w.HANDLE, w.DWORD, w.DWORD, w.DWORD, ctypes.POINTER(Overlapped)]
        unlock.restype = w.BOOL
        handle, overlap = msvcrt.get_osfhandle(descriptor), Overlapped()
        def attempt():
            if lock(handle, 3, 0, 0xffffffff, 0xffffffff, ctypes.byref(overlap)):
                return True
            error = ctypes.get_last_error()
            require(error == 33, 'Native todo writer lock error: ' + str(error))
            return False
        def release():
            require(unlock(handle, 0, 0xffffffff, 0xffffffff, ctypes.byref(overlap)),
                    'Native todo writer unlock error: ' + str(ctypes.get_last_error()))
    else:
        import fcntl
        def attempt():
            try:
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return True
            except BlockingIOError:
                return False
        def release():
            fcntl.flock(descriptor, fcntl.LOCK_UN)
    try:
        while not attempt():
            if time.monotonic() >= deadline:
                raise TimeoutError('Original two-second todo writer lock deadline')
            time.sleep(.01)
        acquired = True
        yield
    finally:
        try:
            if acquired:
                release()
        finally:
            os.close(descriptor)


def atomic_store(profile, data):
    target = profile / STORE
    temporary = profile / (STORE + '.compat-' + uuid.uuid4().hex)
    require(temporary.parent.resolve() == profile.resolve() and target.parent.resolve() == profile.resolve(),
            'Native replacement escaped selected profile')
    with temporary.open('xb') as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    if os.name == 'nt':
        native = ctypes.WinDLL('kernel32', use_last_error=True).MoveFileExW
        native.argtypes = [ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.c_uint32]
        native.restype = ctypes.c_int
        require(native(str(temporary.resolve()), str(profile.resolve() / STORE), 0x1 | 0x8),
                'Native atomic replacement failed: ' + str(ctypes.get_last_error()))
    else:
        os.replace(temporary, target)


def apply_prepared(profile, prepared, out):
    profile, prepared, out = map(local, (profile, prepared, out))
    require(not out.exists() and not out.is_relative_to(profile), 'New external apply receipt required')
    value = json.loads((prepared / 'prepared.json').read_bytes())
    require(value['passed'] and value['parser_validated'] and value['profile'] == str(profile)
            and value['next'] == pin(prepared / 'next.json') and value['product'] == pin(value['product']['path']),
            'Prepared source/product/parser identity changed')
    next_bytes = (prepared / 'next.json').read_bytes()
    with store_lock(profile):
        before = (profile / STORE).read_bytes()
        require(sha(before) == value['expected_before_sha256'], 'Profile changed after prepare; no replacement performed')
        atomic_store(profile, next_bytes)
        require((profile / STORE).read_bytes() == next_bytes, 'Native store readback mismatch')
    out.mkdir(parents=True)
    result = {'schema': 1, 'passed': True, 'kind': value['kind'], 'profile': str(profile),
        'prepared': pin(prepared / 'prepared.json'), 'before_sha256': sha(before), 'after_sha256': sha(next_bytes),
        'source_snapshot_preserved': pin(value['snapshot']['path']) == value['snapshot'],
        'lock_deadline_seconds': 2, 'native_replace_flags': 9, 'task_data': document(next_bytes, (1, 3))}
    save(out / 'verified.json', result)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['prepare-rollback', 'prepare-upgrade', 'apply'])
    for name in ('profile', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    for name in ('product', 'snapshot', 'prepared'):
        parser.add_argument('--' + name, type=Path)
    args = parser.parse_args()
    if args.action == 'prepare-rollback':
        require(args.product is not None, 'Current product required')
        value = prepare_rollback(args.product, args.profile, args.out)
    elif args.action == 'prepare-upgrade':
        require(args.product is not None and args.snapshot is not None, 'Current product and original snapshot required')
        value = prepare_upgrade(args.product, args.profile, args.snapshot, args.out)
    else:
        require(args.prepared is not None, 'Prepared artifact required')
        value = apply_prepared(args.profile, args.prepared, args.out)
    print(json.dumps({k: v for k, v in value.items() if k in ('passed', 'kind', 'exact_original_restored', 'retained_deliveries')}, ensure_ascii=False))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
