from pathlib import Path
import copy
import json
import tempfile
import unittest
import os, subprocess, sys, threading, time
from todo_compat51 import reconcile, document, apply_prepared, sha, pin, save, store_lock


def encoded(value):
    return json.dumps(value, ensure_ascii=False).encode('utf8')


class Contracts(unittest.TestCase):
    def base(self):
        tasks = [{'id': 'one', 'revision': 2, 'fields': {'title': '原任务'}, 'completed': False},
                 {'id': 'two', 'revision': 3, 'fields': {'title': '保留任务'}, 'completed': False}]
        deliveries = [{'key': {'task_id': 'one'}, 'task_revision': 2, 'acknowledged': True},
                      {'key': {'task_id': 'two'}, 'task_revision': 3, 'acknowledged': True}]
        return {'version': 3, 'tasks': tasks, 'deliveries': deliveries}

    def test_unchanged_tasks_restore_exact_original_bytes(self):
        old = self.base(); raw = b' \n' + encoded(old) + b'\n'
        merged, facts = reconcile(raw, encoded({'version': 1, 'tasks': old['tasks']}))
        self.assertEqual(merged, raw); self.assertTrue(facts['exact_original_restored'])

    def test_edited_task_does_not_restore_old_ack(self):
        old = self.base(); current = copy.deepcopy(old['tasks']); current[0]['revision'] += 1
        current[0]['fields']['title'] = '旧版实际编辑后的内容'
        raw, facts = reconcile(encoded(old), encoded({'version': 1, 'tasks': current}))
        merged = json.loads(raw); self.assertEqual(merged['tasks'], current)
        self.assertEqual([d['key']['task_id'] for d in merged['deliveries']], ['two'])
        self.assertEqual(facts['retained_deliveries'], 1)

    def test_same_revision_changed_fields_is_not_trusted(self):
        old = self.base(); current = copy.deepcopy(old['tasks']); current[0]['fields']['title'] = '被改字段'
        raw, _ = reconcile(encoded(old), encoded({'version': 1, 'tasks': current}))
        self.assertEqual([d['key']['task_id'] for d in json.loads(raw)['deliveries']], ['two'])

    def test_new_and_removed_tasks_keep_legacy_snapshot(self):
        old = self.base(); current = [old['tasks'][1], {'id': 'new', 'revision': 1, 'fields': {'title': '新增'}}]
        raw, facts = reconcile(encoded(old), encoded({'version': 1, 'tasks': current}))
        self.assertEqual(json.loads(raw)['tasks'], current); self.assertEqual(facts['legacy_removed_task_ids'], ['one'])

    def test_no_retained_outbox_returns_compatible_v1(self):
        old = self.base(); current = [{'id': 'new', 'revision': 1, 'fields': {'title': '新增'}}]
        raw, _ = reconcile(encoded(old), encoded({'version': 1, 'tasks': current}))
        self.assertEqual(json.loads(raw), {'version': 1, 'tasks': current})

    def test_duplicate_unknown_and_legacy_outbox_rejected(self):
        for bad in ({'version': 1, 'tasks': [{'id': 'one'}, {'id': 'one'}]},
                    {'version': 2, 'tasks': []}, {'version': 1, 'tasks': [], 'unknown': True},
                    {'version': 1, 'tasks': [], 'deliveries': [{}]}):
            with self.assertRaises(ValueError): document(encoded(bad), (1, 3))

    def test_cas_rejects_concurrent_edit_and_preserves_neighbor(self):
        root = Path(tempfile.mkdtemp(prefix='harbor-compat-contract-')).resolve()
        profile, prepared, out = root / 'profile', root / 'prepared', root / 'apply'
        profile.mkdir(); prepared.mkdir(); product = root / 'product.exe'; product.write_bytes(b'not executed contract fixture')
        store = profile / 'tasks-v1.json'; before = encoded({'version': 1, 'tasks': []}); store.write_bytes(before)
        neighbor = profile / 'neighbor.bin'; neighbor.write_bytes(b'neighbor original')
        (prepared / 'next.json').write_bytes(before); (prepared / 'before.json').write_bytes(before)
        save(prepared / 'prepared.json', {'passed': True, 'parser_validated': True, 'profile': str(profile),
            'next': pin(prepared / 'next.json'), 'product': pin(product), 'snapshot': pin(prepared / 'before.json'),
            'expected_before_sha256': sha(before), 'kind': 'rollback'})
        concurrent = encoded({'version': 1, 'tasks': [{'id': 'edited'}]}); store.write_bytes(concurrent)
        with self.assertRaisesRegex(ValueError, 'Profile changed'): apply_prepared(profile, prepared, out)
        self.assertEqual(store.read_bytes(), concurrent); self.assertEqual(neighbor.read_bytes(), b'neighbor original')
        self.assertEqual((profile / 'tasks-v1.json.lock').read_bytes(), b''); self.assertFalse(out.exists())


    def test_persistent_native_lock_file_is_not_a_stale_busy_marker(self):
        root = Path(tempfile.mkdtemp(prefix='harbor-compat-lock-')).resolve()
        path = root / 'tasks-v1.json.lock'; original = b'persistent lock inode bytes'; path.write_bytes(original)
        with store_lock(root):
            self.assertTrue(path.is_file())
            if os.name == 'nt':
                with self.assertRaises(PermissionError): path.read_bytes()
        self.assertEqual(path.read_bytes(), original)

    def holder(self, root):
        code = "import sys;from pathlib import Path;from todo_compat51 import store_lock;\nwith store_lock(Path(sys.argv[1])): print('READY',flush=True);sys.stdin.readline()"
        process = subprocess.Popen([sys.executable, '-B', '-c', code, str(root)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            cwd=Path(__file__).resolve().parent, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        self.assertEqual(process.stdout.readline().strip(), 'READY')
        return process

    def test_real_second_process_keeps_original_two_second_lock_deadline(self):
        root = Path(tempfile.mkdtemp(prefix='harbor-compat-native-busy-')).resolve()
        process = self.holder(root); started = time.monotonic()
        try:
            with self.assertRaisesRegex(TimeoutError, 'two-second'):
                with store_lock(root): self.fail('Independent owner lock was bypassed')
            self.assertGreaterEqual(time.monotonic() - started, 2)
            self.assertLess(time.monotonic() - started, 2.5)
        finally:
            process.stdin.write('release\n'); process.stdin.flush()
            stdout, stderr = process.communicate(timeout=5)
            self.assertEqual(process.returncode, 0, stderr)
        self.assertTrue((root / 'tasks-v1.json.lock').is_file())

    def test_real_second_process_release_allows_the_same_inode_lock(self):
        root = Path(tempfile.mkdtemp(prefix='harbor-compat-native-release-')).resolve()
        process = self.holder(root)
        timer = threading.Timer(.25, lambda: (process.stdin.write('release\n'), process.stdin.flush()))
        started = time.monotonic(); timer.start()
        try:
            with store_lock(root): pass
            self.assertGreaterEqual(time.monotonic() - started, .15)
            self.assertLess(time.monotonic() - started, 2)
        finally:
            timer.join(); stdout, stderr = process.communicate(timeout=5)
            self.assertEqual(process.returncode, 0, stderr)


if __name__ == '__main__':
    unittest.main(verbosity=2)
