import importlib.util
from pathlib import Path
import tempfile
import unittest

spec=importlib.util.spec_from_file_location('desktop_icons_smoke',Path(__file__).with_name('smoke.py'))
smoke=importlib.util.module_from_spec(spec); spec.loader.exec_module(smoke)

class Contract(unittest.TestCase):
    def test_only_fixture_commands_are_constructed(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory).resolve(); fixture=root/'fixture.json'
            smoke.write(fixture,smoke.fixture_value())
            args=smoke.command(root/'profile',fixture)
            self.assertEqual(args,['--profile',str(root/'profile'),'--fixture-shell',str(fixture)])
            self.assertNotIn('--probe',args)
    def test_relative_paths_are_refused(self):
        with self.assertRaises(AssertionError):
            smoke.command(Path('relative'),Path('fixture.json'))
    def test_fixture_never_accepts_real_target_label(self):
        with self.assertRaises(AssertionError):
            smoke.fixture_value(identity='Default')
    def test_existing_nonsynthetic_document_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory).resolve(); fixture=root/'fixture.json'
            value=smoke.fixture_value(); value['target']['desktop']='Default'
            smoke.write(fixture,value)
            with self.assertRaises(AssertionError):
                smoke.command(root/'profile',fixture)
    def test_external_choice_is_distinct_from_module_writes(self):
        visible=smoke.fixture_value(False); hidden=smoke.fixture_value(True)
        self.assertEqual(visible['target'],hidden['target'])
        self.assertEqual(visible['flags'] ^ hidden['flags'],4096)
    def test_required_native_scenarios_remain_distinct(self):
        self.assertEqual(len(smoke.CASES),10)
        self.assertTrue({'blank_open_close','hide_clean_close','show_original_hidden',
                         'ownership_conflicts','killed_owner_reopen','external_choice',
                         'explorer_lifecycle','damaged_future_records','foreign_journal','native_keyboard'}==set(smoke.CASES))

if __name__=='__main__':
    unittest.main()
