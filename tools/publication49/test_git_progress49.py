"""真实临时Git stage/commit/seal和已完成命令进度正反契约，无网络或主树写入。"""
from pathlib import Path
import argparse
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
CARRIER = HERE if (HERE / 'git_release.py').exists() else HERE / 'publication-local-1/carrier-10'
sys.path.insert(0, str(CARRIER))
import contracts as C
import git_release as G

TEST_ROOT = None


def put(path, raw):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open('xb') as stream: stream.write(raw)


def pin(path):
    return {'path': str(path.resolve()), 'sha256': C.file_sha(path), 'bytes': path.stat().st_size}


class GitProgressContracts(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix='git49-', dir=TEST_ROOT))
        self.repo = self.root / 'repo'; self.repo.mkdir()
        G._GIT_COMPLETED = 0; G._GIT_PROGRESS_AT = 0
        with contextlib.redirect_stdout(io.StringIO()):
            G.git(self.repo, 'init', '--initial-branch', C.BRANCH)
            for key, value in (('user.name', 'HarborDock local contract'), ('user.email', 'contract@invalid.local'),
                               ('core.autocrlf', 'false')):
                G.git(self.repo, 'config', key, value)
            G.git(self.repo, 'remote', 'add', 'origin', C.REMOTE)
            for name, raw in {'README.md': b'heading\n<!-- cumulative-release -->\nold\n<!-- /cumulative-release -->\n',
                              '.gitattributes': b'* text=auto\n', 'unrelated.txt': b'original\n',
                              'Cargo.lock': b'root lock preserved\n'}.items(): put(self.repo / name, raw)
            G.git(self.repo, 'add', '--', 'README.md', '.gitattributes', 'unrelated.txt', 'Cargo.lock')
            G.git(self.repo, '-c', 'commit.gpgsign=false', 'commit', '-m', 'contract parent')
            self.parent = G.text(self.repo, 'rev-parse', 'HEAD')
        (self.repo / 'unrelated.txt').write_bytes(b'dirty unrelated preserved\0\xff')
        self.dirty = (self.repo / 'unrelated.txt').read_bytes()

    def full(self):
        source = self.root / 'input'; source.mkdir()
        inputs = {'crates/contract49/src/policy.rs': b'pub fn policy49() {}\r\n',
                  'docs/contract49.md': b'exact release\n'}
        payloads = {}
        for name, raw in inputs.items():
            path = source / name; put(path, raw)
            payloads[name] = {'path': name, 'origin': str(path), 'sha256': C.sha(raw), 'bytes': len(raw), 'kind': 'feature'}
        block = self.root / 'readme-block.md'
        put(block, b'<!-- cumulative-release -->\ncontract49\n<!-- /cumulative-release -->\n')
        inventory = {name: C.sha(raw) for name, raw in inputs.items()}
        return {'version': 49, 'spec_sha256': C.sha(b'actual local git contract49'),
                'spec': {'expected_head': self.parent, 'readme_block': pin(block), 'rebuild': {'member': 'rebuild_source.py'}},
                'payloads': payloads, 'integration_hashes': {}, 'archives': [],
                'product': {'inventory': inventory, 'tree': C.tree_digest(inventory), 'exe_sha256': C.sha(b'new fixture bytes')},
                'base': {'exe_sha256': C.sha(b'old fixture bytes')}, 'installer_sha256': C.sha(b'fixture installer bytes'),
                'pending_qualifications': [], 'pending_conditions': [], 'functional_parity_remaining': []}

    def test_real_git_stage_commit_seal_exact_bytes_and_dirty_guard(self):
        full = self.full(); capture = io.StringIO()
        G._GIT_COMPLETED = 0; G._GIT_PROGRESS_AT = 0
        with contextlib.redirect_stdout(capture):
            staged = G.prepare_stage(full, self.repo, self.root / 'stage')
            committed = G.commit_stage(full, self.repo, self.root / 'stage/staged.json', self.root / 'commit')
            proof = G.seal(full, self.repo, self.root / 'stage/staged.json', committed['commit'], self.root / 'proof.json')
            G.audit_commit(self.repo, committed['commit'], self.parent, proof['files'], proof['changed_paths'])
            G.empty_index(self.repo)
        self.assertTrue(staged['passed'] and committed['passed'])
        self.assertEqual((self.repo / 'unrelated.txt').read_bytes(), self.dirty)
        self.assertEqual(proof['parent'], self.parent)
        events = [json.loads(line) for line in capture.getvalue().splitlines()]
        self.assertTrue(events)
        self.assertTrue(all(row['phase'] == 'local_git_command_completed' and row['returncode'] == 0 for row in events))
        self.assertTrue(all(row['completed_commands'] > 0 for row in events))
        self.assertFalse((self.repo / '.git/index.lock').exists())

    def test_failed_git_command_does_not_emit_completion(self):
        G._GIT_COMPLETED = 0; G._GIT_PROGRESS_AT = 0
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(G.subprocess, 'run',
                return_value=subprocess.CompletedProcess(['git'], 1, b'', b'expected contract failure')):
            with self.assertRaises(C.Error): G.git(self.repo, 'rev-parse', 'HEAD')
        self.assertEqual(output.getvalue(), '')
        self.assertEqual(G._GIT_COMPLETED, 0)

    def test_timed_out_git_command_does_not_emit_completion(self):
        G._GIT_COMPLETED = 0; G._GIT_PROGRESS_AT = 0
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(G.subprocess, 'run',
                side_effect=subprocess.TimeoutExpired(['git'], 60)):
            with self.assertRaises(C.Error): G.git(self.repo, 'rev-parse', 'HEAD')
        self.assertEqual(output.getvalue(), '')
        self.assertEqual(G._GIT_COMPLETED, 0)

    def test_actual_commands_produce_rate_limited_progress_and_original_raw(self):
        G._GIT_COMPLETED = 0; G._GIT_PROGRESS_AT = 0
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(G.time, 'monotonic', side_effect=[100, 101, 111]):
            for _ in range(3): self.assertEqual(G.git(self.repo, 'rev-parse', 'HEAD').decode().strip(), self.parent)
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual([row['completed_commands'] for row in events], [1, 3])
        self.assertEqual([row['operation'] for row in events], ['rev-parse', 'rev-parse'])


def main():
    global TEST_ROOT
    parser = argparse.ArgumentParser(); parser.add_argument('--out', type=Path, required=True)
    out = parser.parse_args().out.resolve(); C.need(not out.exists(), '独占新契约输出')
    out.mkdir(parents=True); TEST_ROOT = out / 'temporary-fixtures'; TEST_ROOT.mkdir()
    with (out / 'unittest.log').open('x', encoding='utf8') as stream:
        result = unittest.TextTestRunner(stream=stream, verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(GitProgressContracts))
    record = {'schema': 1, 'passed': result.wasSuccessful(), 'tests': result.testsRun,
              'failures': len(result.failures), 'errors': len(result.errors), 'actual_temporary_git_stage_commit_seal': True,
              'git_commit_command': True, 'network': False, 'main_worktree_written': False, 'cargo': False,
              'product_executed': False, 'log': pin(out / 'unittest.log'),
              'carrier_manifest': pin(CARRIER / 'carrier-manifest.json')}
    C.save_new(out / 'verified.json', record)
    print(json.dumps({k: record[k] for k in ('passed', 'tests', 'failures', 'errors', 'actual_temporary_git_stage_commit_seal')}, ensure_ascii=False))
    return 0 if result.wasSuccessful() else 1


if __name__ == '__main__':
    raise SystemExit(main())
