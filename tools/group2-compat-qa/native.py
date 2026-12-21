"""Current Dock reminder owner, native .50 rollback and edit-preserving .51 upgrade."""
from pathlib import Path
import argparse
import ctypes as c
import hashlib
import importlib.util
import json
import os
import sys
import time
import traceback
import uuid


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


def require(value, message):
    if not value:
        raise RuntimeError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def inventory(source):
    return {p.relative_to(source).as_posix(): sha(p) for p in sorted(source.rglob('*')) if p.is_file()}


def write_json(path, value):
    with Path(path).open('x', encoding='utf8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


READ_EVENTS = []


def shared_bytes(path):
    from ctypes import wintypes as w
    kernel = c.WinDLL('kernel32', use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p, w.DWORD, w.DWORD, w.HANDLE]
    create.restype = w.HANDLE
    close = kernel.CloseHandle
    close.argtypes = [w.HANDLE]; close.restype = w.BOOL
    size = kernel.GetFileSizeEx
    size.argtypes = [w.HANDLE, c.POINTER(c.c_int64)]; size.restype = w.BOOL
    read = kernel.ReadFile
    read.argtypes = [w.HANDLE, c.c_void_p, w.DWORD, c.POINTER(w.DWORD), c.c_void_p]; read.restype = w.BOOL
    deadline = time.monotonic() + .25
    while True:
        handle = create(str(path), 0x80000000, 7, None, 3, 0x80, None)
        if handle != c.c_void_p(-1).value:
            break
        error = c.get_last_error()
        READ_EVENTS.append({'path': str(path), 'operation': 'CreateFileW', 'error': error, 'share': 7})
        require(error in (32, 33) and time.monotonic() < deadline, 'Native shared reader error: ' + str(error))
        time.sleep(.01)
    try:
        length = c.c_int64()
        require(size(handle, c.byref(length)) and 0 <= length.value <= 8 * 1024 * 1024, 'Bounded task snapshot size unavailable')
        data = c.create_string_buffer(length.value or 1); actual = w.DWORD()
        require(read(handle, data, length.value, c.byref(actual), None) and actual.value == length.value, 'Native stable task snapshot read failed')
        return data.raw[:actual.value]
    finally:
        close(handle)


def shared_json(path):
    return json.loads(shared_bytes(path))


def visible_control(session, hwnd, control_id):
    from ctypes import wintypes as w
    child = session.control(hwnd, control_id)
    get_rect = session.n.u.GetWindowRect
    get_rect.argtypes = [w.HWND, c.POINTER(w.RECT)]
    get_rect.restype = w.BOOL
    rect, parent = w.RECT(), w.RECT()
    require(get_rect(child, c.byref(rect)) and get_rect(hwnd, c.byref(parent)), 'Native bounds unavailable')
    require(session.n.IsWindowVisible(child), 'Native task title is hidden')
    require(parent.left <= rect.left < rect.right <= parent.right and parent.top <= rect.top < rect.bottom <= parent.bottom,
            'Native task title is outside its owner')
    return {'id': control_id, 'visible': True, 'rect': [rect.left, rect.top, rect.right, rect.bottom]}


def capture_native(session, hwnd, label):
    from ctypes import wintypes as w
    import struct, zlib
    rect = w.RECT(); get_rect = session.n.u.GetWindowRect
    get_rect.argtypes = [w.HWND, c.POINTER(w.RECT)]; get_rect.restype = w.BOOL
    require(get_rect(hwnd, c.byref(rect)), 'Native raster bounds unavailable')
    width, height = rect.right - rect.left, rect.bottom - rect.top
    require(0 < width <= 4096 and 0 < height <= 2160, 'Native raster dimensions invalid')
    n = session.n; source = n.GetDC(hwnd); dc = n.CreateCompatibleDC(source)
    support = sys.modules['win_panel']; bitmap_info = support.Bitmap()
    bitmap_info.size = c.sizeof(bitmap_info)
    bitmap_info.width, bitmap_info.height = width, -height
    bitmap_info.planes, bitmap_info.bits = 1, 32
    bits = c.c_void_p(); bitmap = n.CreateDIBSection(source, c.byref(bitmap_info), 0, c.byref(bits), None, 0)
    require(bitmap and bits.value, 'Native raster allocation failed'); previous = n.SelectObject(dc, bitmap)
    attempts = []
    try:
        for method in ('PrintWindow-full', 'WM_PRINT-owned-client'):
            if method == 'PrintWindow-full': ok = bool(n.PrintWindow(hwnd, dc, 3))
            else: session.send(hwnd, 0x317, dc, 0x1c); ok = True
            raw = c.string_at(bits.value, width * height * 4)
            colors = len({raw[i:i + 3] for i in range(0, len(raw), 4)})
            attempts.append({'method': method, 'api_success': ok, 'distinct_colors': colors})
            rgb = bytearray(width * height * 3)
            rgb[0::3], rgb[1::3], rgb[2::3] = raw[2::4], raw[1::4], raw[0::4]
            scanlines = b''.join(b'\0' + rgb[y * width * 3:(y + 1) * width * 3] for y in range(height))
            def chunk(kind, data): return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data) & 0xffffffff)
            png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(scanlines)) + chunk(b'IEND', b'')
            path = session.out / (label + '-' + method + '.png'); path.open('xb').write(png)
            if ok and colors > 4:
                write_json(session.out / (label + '-raster.json'), attempts)
                return {'width': width, 'height': height, 'sha256': sha(path), 'path': str(path), 'method': method, 'attempts': attempts}
        write_json(session.out / (label + '-raster.json'), attempts)
        raise RuntimeError('Native raster is blank')
    finally:
        n.SelectObject(dc, previous); n.DeleteObject(bitmap); n.DeleteDC(dc); n.ReleaseDC(hwnd, source)


def original_gui(session, product, title, label):
    row = session.spawn([product, '--todo'], label)
    hwnd = session.ready('HarborDesk.Todo.v1', row)
    session.wait(lambda: any(title in text for text in session.list_text(hwnd, 0x5101)),
                 'Original .50 Todo parser/native list did not read the legacy task', 10)
    return row, hwnd


def run_case(args, native, compat):
    session = native.Session(args.out / 'owned-native-1')
    error = None
    facts = {}
    try:
        profile = session.root / 'HarborDesk/Todo'
        profile.mkdir(parents=True)
        store = profile / 'tasks-v1.json'
        sentinel = profile / 'unrelated.original'
        sentinel.write_bytes(b'group2 unrelated profile bytes')
        task_id = str(uuid.uuid4())
        task_title = 'G2 Dock 后台原生提醒 ' + task_id[:8]
        task = {'id': task_id, 'revision': 1, 'fields': {
            'title': task_title, 'notes': '编辑器关闭后由实际 Dock owner 投递',
            'due_date': '2026-12-14', 'reminder_at_ms': int(time.time() * 1000) + 1500},
            'completed': False, 'deleted': False, 'reminder_claimed_at_ms': None}
        write_json(store, {'version': 1, 'tasks': [task]})
        owner = session.spawn([args.product, '--windowed'], 'current-dock-background-owner')
        dock = session.ready('HarborDesk.IndependentDock.Interactive', owner)
        session.wait(lambda: bool(shared_json(store).get('deliveries')),
                     'Actual Dock did not publish with Todo/Calendar editors closed', 10)
        published = session.snapshot('dock-background-before-editors')
        require(published['version'] == 3 and len(published['deliveries']) == 1,
                'Actual Dock must publish one v3 delivery')
        require(published['deliveries'][0]['key']['task_id'] == task_id
                and not published['deliveries'][0]['acknowledged'], 'Dock delivery identity changed')
        require(not session.windows('HarborDesk.Todo.v1') and not session.windows('HarborDesk.Calendar.v1'),
                'Background scenario unexpectedly had an editor')
        island = session.spawn([args.product, '--activity-island'], 'current-product-island')
        hwnd = session.ready('HarborDesk.ActivityIsland.v1', island)
        session.wait(lambda: session.text(hwnd, 7403) == task_title,
                     'Actual product island did not display same task', 10)
        session.wait(lambda: shared_json(store)['deliveries'][0]['acknowledged'],
                     'Actual product visible island ACK not persisted', 10)
        facts['native_island'] = {'task_id': task_id, 'title': session.text(hwnd, 7403),
            'details': session.text(hwnd, 7406), 'title_control': visible_control(session, hwnd, 7403),
            'raster': capture_native(session, hwnd, 'current-product-island')}
        require(task_id in facts['native_island']['details'], 'Island details lost stable task UUID')
        session.close_window(hwnd, island)
        session.close_window(dock, owner)
        original = store.read_bytes()
        write_json(session.out / 'current-ack.original.json', json.loads(original))
        require(all(session.exited(p) for p in session.processes), 'Stop all owners before rollback')

        rollback = session.out / 'rollback-exact-1'
        compat.prepare_rollback(args.product, profile, rollback)
        compat.apply_prepared(profile, rollback, session.out / 'rollback-exact-apply-1')
        legacy = shared_json(store)
        require(legacy['version'] == 1 and legacy['tasks'] == json.loads(original)['tasks'],
                'Typed rollback must preserve all task fields')
        old, old_hwnd = original_gui(session, args.old, task_title, 'original50-legacy-read')
        facts['original50_rows'] = session.list_text(old_hwnd, 0x5101)
        session.close_window(old_hwnd, old)
        upgrade = session.out / 'upgrade-exact-1'
        meta = compat.prepare_upgrade(args.product, profile, rollback, upgrade)
        require(meta['exact_original_restored'], 'Unchanged tasks must select exact original bytes')
        compat.apply_prepared(profile, upgrade, session.out / 'upgrade-exact-apply-1')
        require(store.read_bytes() == original, 'Unchanged .51/.50/.51 did not restore exact v3 bytes')
        facts['unchanged_roundtrip_exact_bytes'] = True

        rollback_edit = session.out / 'rollback-edits-1'
        compat.prepare_rollback(args.product, profile, rollback_edit)
        compat.apply_prepared(profile, rollback_edit, session.out / 'rollback-edits-apply-1')
        old, old_hwnd = original_gui(session, args.old, task_title, 'original50-native-edit')
        session.send(session.control(old_hwnd, 0x5101), 0x186, 0)
        session.send(old_hwnd, 0x111, 0x5101 | (1 << 16))
        edited_title = task_title + ' · 旧版真实编辑'
        session.set(old_hwnd, 0x5102, edited_title)
        session.click(old_hwnd, 0x5111)
        session.wait(lambda: shared_json(store)['tasks'][0]['fields']['title'] == edited_title,
                     'Original .50 native Save did not persist the edit', 10)
        session.click(old_hwnd, 0x5110)
        added_title = 'G2 旧版真实新增 ' + task_id[:8]
        session.set(old_hwnd, 0x5102, added_title)
        session.click(old_hwnd, 0x5111)
        session.wait(lambda: any(t['fields']['title'] == added_title for t in shared_json(store)['tasks']),
                     'Original .50 native Save did not persist the added task', 10)
        session.close_window(old_hwnd, old)
        old_tasks = shared_json(store)['tasks']
        require(len(old_tasks) == 2, 'Native old edit/add task count mismatch')
        upgrade_edit = session.out / 'upgrade-edits-1'
        meta = compat.prepare_upgrade(args.product, profile, rollback_edit, upgrade_edit)
        require(not meta['exact_original_restored'] and meta['retained_deliveries'] == 0,
                'Changed old task cannot retain a stale ACK')
        compat.apply_prepared(profile, upgrade_edit, session.out / 'upgrade-edits-apply-1')
        require(shared_json(store)['tasks'] == old_tasks, 'Upgrade lost native old edits or new task')
        current = session.spawn([args.product, '--todo'], 'current-product-read-old-edits')
        current_hwnd = session.ready('HarborDesk.Todo.v1', current)
        session.wait(lambda: all(any(title in line for line in session.list_text(current_hwnd, 0x5101))
                                for title in (edited_title, added_title)), 'Current native list lost legacy changes', 10)
        facts['current_native_rows_after_old_edits'] = session.list_text(current_hwnd, 0x5101)
        session.close_window(current_hwnd, current)
        facts['edit_roundtrip'] = meta

        cas = session.out / 'rollback-cas-1'
        compat.prepare_rollback(args.product, profile, cas)
        latest = shared_json(store)
        latest['tasks'][0]['revision'] += 1
        latest['tasks'][0]['fields']['notes'] += ' · 独立写者'
        changed = (json.dumps(latest, ensure_ascii=False, indent=2) + '\n').encode('utf8')
        store.write_bytes(changed)
        refused = False
        try:
            compat.apply_prepared(profile, cas, session.out / 'rollback-cas-must-not-write')
        except ValueError as failure:
            refused = 'Profile changed after prepare' in str(failure)
            facts['cas_rejection'] = str(failure)
        require(refused and store.read_bytes() == changed and not (session.out / 'rollback-cas-must-not-write').exists(),
                'CAS refusal must preserve independent writer bytes')
        require(sentinel.read_bytes() == b'group2 unrelated profile bytes', 'Unrelated profile data changed')
        require((rollback / 'before.json').read_bytes() == original
                and (rollback_edit / 'before.json').read_bytes() == original, 'Failure or roundtrip changed original snapshots')
        facts.update(actual_dock_owner=True, native_current_island_ack=True,
            old50_parser_and_native_read_edit_add=True, independent_writer_cas=True,
            original_snapshots_preserved=True, unrelated_data_preserved=True,
            product_sha256=sha(args.product), old_sha256=sha(args.old))
        write_json(session.out / 'native-evidence.json', facts)
    except BaseException as failure:
        error = str(failure)
        (session.out / 'failure.txt').write_text(traceback.format_exc(), encoding='utf8')
    finally:
        write_json(session.out / 'native-read-events.json', READ_EVENTS)
        forced = session.close()
        write_json(session.out / 'receipt.json', {'passed': error is None and not forced,
            'error': error, 'forced_cleanup': forced, 'product_sha256': sha(args.product), 'old_sha256': sha(args.old)})
    require(error is None and not forced, 'Current-product native compatibility failed: ' + str(error))
    return facts


def main():
    parser = argparse.ArgumentParser()
    for name in ('product', 'old', 'source'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    args.product, args.old, args.source = (getattr(args, n).resolve(strict=True) for n in ('product', 'old', 'source'))
    args.out = (args.out or Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'])).resolve(strict=True)
    require(args.out.is_dir() and args.source not in args.out.parents, 'External existing stage required')
    before = inventory(args.source)
    native = module('group2_main_native_session', args.source / 'tools/group2-reminder-qa/native.py')
    local_compat = Path(__file__).with_name('todo_compat51.py')
    compat = module('group2_todo_compat', local_compat)
    facts = run_case(args, native, compat)
    preserved = inventory(args.source) == before
    write_json(args.out / 'group2-current-native-verified.json', {'schema': 1, 'passed': preserved,
        'source_files': len(before), 'source_preserved': preserved, 'product_sha256': sha(args.product),
        'old_sha256': sha(args.old), 'runner_sha256': sha(Path(__file__)), 'facts': facts,
        'native_receipt_sha256': sha(args.out / 'owned-native-1/receipt.json')})
    require(preserved, 'Frozen current source changed during native compatibility')
    print('PASS group2 current Dock background/island and native .51/.50/.51 exact and edited data roundtrips', flush=True)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
