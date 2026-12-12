"""Meaningful release gates: pinned helper, member hashes and hostile archives."""
import io
from pathlib import Path
import tempfile
import unittest
import zipfile
from config import *
from package import command,extract,runner,write_zip

class ReleaseContracts(unittest.TestCase):
    def test_launcher_binds_all_three_executables(self):
        text=runner().decode('utf-8-sig')
        for name,value in (('46/HarborDock.exe',OLD_SHA),('47/HarborDock.exe',NEW_SHA),
                           ('47/harbor-update-installer.exe',INSTALLER_SHA)):
            self.assertIn("'"+name+"'='"+value+"'",text)
        self.assertIn('[IO.FileShare]::Read',text)
        self.assertIn('unexpected_trial_installer',text)
        self.assertIn('trial_member_hash_mismatch',text)
        self.assertNotIn('@HASH_ROWS@',text)

    def test_every_cmd_has_literal_unicode_path_handoff(self):
        for name,mode in COMMANDS.items():
            text=command(name,mode).decode('ascii')
            self.assertIn('DisableDelayedExpansion',text)
            self.assertIn('WildcardPattern]::Escape',text)
            self.assertIn('exit /b %ERRORLEVEL%',text)
            self.assertNotIn('start ""',text)

    def test_new_archive_is_exclusive_and_roundtrips_exact_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);z=root/'file.zip';files={'a.txt':b'\0\xff','中 [47] &/b.txt':'原始字节'.encode()}
            write_zip(files,z);extract(z,root/'unpacked',files)
            self.assertEqual(inventory(root/'unpacked'),{n:digest(b) for n,b in files.items()})
            with self.assertRaises(FileExistsError):write_zip(files,z)

    def test_wrong_member_bytes_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);z=root/'wrong.zip';write_zip({'a':b'wrong'},z)
            with self.assertRaises(ValueError):extract(z,root/'out',{'a':b'expected'})

    def test_duplicate_casefold_paths_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);z=root/'duplicate.zip';write_zip({'A':b'a','a':b'b'},z)
            with self.assertRaises(ValueError):extract(z,root/'out',{'A':b'a','a':b'b'})

    def test_traversal_absolute_ads_backslash_are_rejected(self):
        for name in ('../outside','/absolute','a:stream','a\\b'):
            with self.subTest(name=name),tempfile.TemporaryDirectory() as directory:
                root=Path(directory);z=root/'hostile.zip'
                if name=='a\\b':
                    write_zip({'a/b':b'x'},z)
                    z.write_bytes(z.read_bytes().replace(b'a/b',b'a\\b'))
                else:write_zip({name:b'x'},z)
                with self.assertRaises(ValueError):extract(z,root/'out',{name:b'x'})

    def test_symlink_member_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);z=root/'link.zip'
            with zipfile.ZipFile(z,'x') as archive:
                info=zipfile.ZipInfo('link');info.external_attr=0o120777<<16;archive.writestr(info,b'target')
            with self.assertRaises(ValueError):extract(z,root/'out',{'link':b'target'})

if __name__=='__main__':unittest.main()
