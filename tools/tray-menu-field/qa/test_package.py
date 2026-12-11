"""No-GUI packaging checks; real dual-host/native tests live in run_regression.py."""
import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

spec = importlib.util.spec_from_file_location('tray_package', Path(__file__).with_name('run_regression.py'))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Package(unittest.TestCase):
    def test_runtime_scripts_have_bom_and_no_developer_dependency(self):
        for name in m.FILES:
            data = (m.ROOT / name).read_bytes()
            if name.endswith('.ps1'):
                self.assertTrue(data.startswith(b'\xef\xbb\xbf'), name)
            if name in ('Common.ps1', 'Observe-TrayMenu.ps1', 'Confirm-TrayMenu.ps1'):
                text = data.decode('utf-8-sig')
                for executable in ('python.exe', 'cargo.exe', 'rustc.exe', 'Invoke-WebRequest', 'Start-Process'):
                    self.assertNotIn(executable, text)

    def test_zip_roundtrip_hashes_and_inventory(self):
        with tempfile.TemporaryDirectory(prefix='tray-package-') as temp:
            archive = Path(temp) / 'new.zip'
            manifest = m.package(archive)
            with zipfile.ZipFile(archive) as z:
                self.assertIsNone(z.testzip())
                for name, expected in manifest['files'].items():
                    self.assertEqual(hashlib.sha256(z.read('tray-menu-field/' + name)).hexdigest(), expected)
                extracted = Path(temp) / 'new extract'
                z.extractall(extracted)
            m.verify_extraction(extracted / 'tray-menu-field', manifest)

    def test_archive_and_report_never_overwrite(self):
        with tempfile.TemporaryDirectory(prefix='tray-package-') as temp:
            p = Path(temp) / 'exists'
            p.write_bytes(b'original')
            with self.assertRaises(FileExistsError):
                m.package(p)
            with self.assertRaises(FileExistsError):
                m.write_new(p, {})
            self.assertEqual(p.read_bytes(), b'original')

    def test_changed_or_extra_extracted_file_is_rejected(self):
        for mode in ('changed', 'extra', 'missing'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory(prefix='tray-package-') as temp:
                p = Path(temp) / 'package.zip'
                manifest = m.package(p)
                with zipfile.ZipFile(p) as z:
                    z.extractall(Path(temp) / 'extract')
                root = Path(temp) / 'extract/tray-menu-field'
                if mode == 'changed':
                    (root / 'TrayMenuObserver.cs').write_bytes(b'changed')
                elif mode == 'extra':
                    (root / 'extra').write_bytes(b'extra')
                else:
                    (root / 'Common.ps1').unlink()
                with self.assertRaises(AssertionError):
                    m.verify_extraction(root, manifest)

    def test_privacy_guard_and_not_tested_requirement(self):
        m.safe_report({'field_status': 'not_tested'}, ['private-token'])
        for data in ({'field_status': 'pass'}, {'field_status': 'not_tested', 'reason': 'private-token'}):
            with self.assertRaises(AssertionError):
                m.safe_report(data, ['private-token'])

    def test_anonymous_closed_json_decoding(self):
        self.assertEqual(m.output_json(b'\xef\xbb\xbf{"field_status":"not_tested"}'), {'field_status': 'not_tested'})
        with self.assertRaises(json.JSONDecodeError):
            m.output_json(b'not json')

    def test_production_native_source_contains_queries_only(self):
        text = (m.ROOT / 'TrayMenuObserver.cs').read_text(encoding='utf-8-sig')
        for name in ('SendInput(', 'SendMessageW(', 'PostMessageW(', 'SwitchDesktop(', 'SetForegroundWindow(',
                     'GetWindowTextW(', 'GetMenuStringW(', 'GetCursorPos(', 'SetCursorPos(', 'TrackPopupMenuEx(',
                     'CreateDesktopW(', 'CreateWindowExW(', 'TerminateProcess('):
            self.assertNotIn(name, text)
        self.assertIn('SetWinEventHook(3, 7', text)


if __name__ == '__main__':
    unittest.main()
