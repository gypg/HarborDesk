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
