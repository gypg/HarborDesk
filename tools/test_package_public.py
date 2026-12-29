"""Check legacy releases and untagged candidates using a disposable Git repository."""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import package_public as pack


class Packaging(unittest.TestCase):
    version = '0.6.0-preview.7'

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.tmp = Path(scratch.name)
        self.repo = self.tmp / 'repo'
        self.repo.mkdir()
        self.enterContext(patch.object(pack, 'ROOT', self.repo))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.git('init', '-q')
        self.exe = self.tmp / 'HarborDock.exe'
        self.exe.write_bytes(b'test fixture')
        self.out = self.tmp / 'out'
        for name, text in {
            'crates/dock-preview/Cargo.toml': f'[package]\nversion="{self.version}"\n',
            'Cargo.toml': '[workspace]\n', 'LICENSE': 'test notice', 'docs/使用说明.md': '试用',
        }.items():
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding='utf-8')

    def git(self, *args):
        return subprocess.check_output([
            'git', '-c', 'core.autocrlf=false', '-c', 'user.name=Fixture', '-c',
            'user.email=fixture@example.invalid', '-c', 'commit.gpgsign=false', *args,
        ], cwd=self.repo, text=True).strip()

    def record(self, **extra):
        proof = dict(version=f'HarborDesk Dock {self.version}',
                     binary_sha256=pack.digest(self.exe.read_bytes()), **extra)
        (self.repo / 'docs/verification.json').write_text(json.dumps(proof), encoding='utf-8')
        self.git('add', '--', '.')
        self.git('commit', '-qm', 'test record')
        return self.git('rev-parse', 'HEAD')

    def test_candidate_pairs_both_archives_with_commit_without_creating_a_tag(self):
        commit = self.record(distribution='candidate')
        pack.package(commit, self.exe, self.out, candidate=True)
        self.assertEqual(self.git('tag', '--list'), '')
        self.assertEqual(len(list(self.out.glob('*-candidate.zip'))), 2)
        for line in (self.out / 'SHA256SUMS.txt').read_text('ascii').splitlines():
            sha, name = line.split('  ')
            file = self.out / name
            self.assertEqual(sha, pack.digest(file.read_bytes()))
            with ZipFile(file) as z:
                self.assertEqual(z.comment.decode('ascii'), commit)
                if 'windows-x64' in name:
                    self.assertEqual(z.read('HarborDock.exe'), self.exe.read_bytes())
        with self.assertRaises(FileExistsError):
            pack.package(commit, self.exe, self.out, candidate=True)

    def test_candidate_rejects_mutable_ref_and_unqualified_bytes(self):
        commit = self.record(distribution='candidate')
        with self.assertRaises(ValueError):
            pack.package('HEAD', self.exe, self.out, candidate=True)
        self.exe.write_bytes(b'different')
        with self.assertRaises(ValueError):
            pack.package(commit, self.exe, self.out, candidate=True)
        self.assertFalse(self.out.exists())

    def test_versioned_install_tools_come_from_the_exact_release_commit(self):
        self.version = '1.0.0-preview.1'
        manifest = self.repo / 'crates/dock-preview/Cargo.toml'
        manifest.write_text(f'[package]\nversion="{self.version}"\n', encoding='utf-8')
        for name in pack.INSTALL_TOOLS:
            tool = self.repo / name
            tool.parent.mkdir(parents=True, exist_ok=True)
            tool.write_bytes(b'qualified script')
        self.record(distribution='public')
        tag = 'v' + self.version
        self.git('tag', tag)
        for name in pack.INSTALL_TOOLS:
            (self.repo / name).write_bytes(b'working copy')
        pack.package(tag, self.exe, self.out)
        with ZipFile(next(self.out.glob('*-windows-x64-public.zip'))) as archive:
            for name in pack.INSTALL_TOOLS:
                self.assertEqual(archive.read(name), b'qualified script')

    def test_snapshot_excludes_only_direct_historical_zips_and_records_their_source(self):
        downloads = self.repo / 'docs/downloads'
        (downloads / 'nested').mkdir(parents=True)
        retained = ['docs/downloads/rebuild.py', 'docs/downloads/nested/example.zip', 'other.zip']
        historical = 'docs/downloads/旧 版.ZIP'
        for name in [historical, *retained]:
            (self.repo / name).write_bytes(name.encode('utf-8'))
        commit = self.record(distribution='public')
        tag = 'v' + self.version
        self.git('tag', tag)
        (self.repo / historical).write_bytes(b'working copy')
        pack.package(tag, self.exe, self.out, snapshot=True)
        source = next(self.out.glob('*-source-public.zip'))
        light = next(self.out.glob('*-snapshot-public.zip'))
        prefix = f'HarborDesk-{self.version}/'
        index = prefix + 'HARBORDOCK-SNAPSHOT.json'
        with ZipFile(source) as complete, ZipFile(light) as snapshot:
            self.assertEqual(snapshot.comment, commit.encode())
            self.assertEqual(complete.read(prefix + historical), historical.encode())
            self.assertEqual(set(snapshot.namelist()) - {index}, set(complete.namelist()) - {prefix + historical})
            for name in retained:
                self.assertEqual(snapshot.read(prefix + name), name.encode())
                self.assertEqual(snapshot.getinfo(prefix + name).external_attr,
                                 complete.getinfo(prefix + name).external_attr)
            proof = json.loads(snapshot.read(index))
            self.assertEqual(proof['commit'], commit)
            self.assertEqual(proof['source_archive'], source.name)
            self.assertEqual(len(proof['omitted']), 1)
            entry = proof['omitted'][0]
            self.assertEqual(entry['path'], historical)
            self.assertEqual(entry['size'], len(historical.encode()))
            self.assertEqual(entry['sha256'], pack.digest(historical.encode()))
            self.assertIn(f'/{commit}/docs/downloads/', entry['url'])
            self.assertIn('%20', entry['url'])
        sums = (self.out / 'SHA256SUMS.txt').read_text('ascii').splitlines()
        self.assertEqual(len(sums), 3)
        self.assertIn(f'{pack.digest(light.read_bytes())}  {light.name}', sums)

    def test_candidate_snapshot_keeps_unpublished_commit_and_leaves_no_output_on_collision(self):
        commit = self.record(distribution='candidate')
        pack.package(commit, self.exe, self.out, candidate=True, snapshot=True)
        with ZipFile(next(self.out.glob('*-snapshot-candidate.zip'))) as snapshot:
            proof = json.loads(snapshot.read(f'HarborDesk-{self.version}/HARBORDOCK-SNAPSHOT.json'))
            self.assertEqual(proof['commit'], commit)
            self.assertEqual(proof['omitted'], [])
        (self.repo / 'HARBORDOCK-SNAPSHOT.json').write_text('reserved')
        conflict = self.record(distribution='candidate')
        rejected = self.tmp / 'rejected'
        with self.assertRaises(ValueError):
            pack.package(conflict, self.exe, rejected, candidate=True, snapshot=True)
        self.assertFalse(rejected.exists())

    def test_coexist_launcher_keeps_the_previous_updater_layout(self):
        self.version = '1.0.0-preview.3'
        manifest = self.repo / 'crates/dock-preview/Cargo.toml'
        manifest.write_text(f'[package]\nversion="{self.version}"\n', encoding='utf-8')
        launcher = '共存试用.cmd'
        for name in (*pack.INSTALL_TOOLS, launcher):
            tool = self.repo / name
            tool.parent.mkdir(parents=True, exist_ok=True)
            tool.write_bytes(b'qualified script')
        self.record(distribution='public')
        tag = 'v' + self.version
        self.git('tag', tag)
        pack.package(tag, self.exe, self.out)
        with ZipFile(next(self.out.glob('*-windows-x64-public.zip'))) as archive:
            self.assertNotIn(launcher, archive.namelist())
        with ZipFile(next(self.out.glob('*-source-public.zip'))) as archive:
            self.assertEqual(archive.read(f'HarborDesk-{self.version}/{launcher}'), b'qualified script')

    def test_release_and_candidate_channels_cannot_be_interchanged(self):
        tag = 'v' + self.version
        self.record(distribution='candidate')
        self.git('tag', tag)
        with self.assertRaises(ValueError):
            pack.package(tag, self.exe, self.out)
        public = self.record()  # Legacy proofs predate the distribution field.
        with self.assertRaises(ValueError):
            pack.package(public, self.exe, self.out, candidate=True)
        self.git('tag', '-f', tag, public)
        pack.package(tag, self.exe, self.out)
        self.assertEqual(len(list(self.out.glob('*-public.zip'))), 2)


if __name__ == '__main__':
    unittest.main()
