from pathlib import Path
import tempfile
import unittest

import replay33 as r


class Controls(unittest.TestCase):
    def test_distinct_new_output(self):
        with tempfile.TemporaryDirectory() as d:
            a = Path(d, 'inputs'); a.mkdir()
            b = Path(d, 'new')
            self.assertEqual(r.check_separation(a, b), (a.resolve(), b.resolve()))
            self.assertFalse(b.exists())

    def test_overlap_rejected_before_writing(self):
        with tempfile.TemporaryDirectory() as d:
            a = Path(d, 'inputs'); a.mkdir()
            for b in (a, a.parent, a/'partial'):
                with self.subTest(b=b), self.assertRaises(ValueError): r.run(a, b)
            self.assertEqual(list(a.iterdir()), [])

    def test_unrecognized_executable_rejected_before_extract(self):
        with tempfile.TemporaryDirectory() as d:
            a=Path(d, 'in'); a.mkdir(); old=a/'different.exe'; old.write_bytes(b'wrong')
            target=Path(d, 'new')
            with self.assertRaisesRegex(ValueError, 'wrong .32 executable'): r.run(a,target,old)
            self.assertFalse(target.exists())

    def test_component_counts_are_distinct(self):
        line='test result: ok. {} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;'
        self.assertEqual(r.component_count('\n'.join(line.format(n) for n in (15,10,17,0))),42)
        for groups in ((42,), (10,16,16), (10,15), ()):
            with self.subTest(groups=groups),self.assertRaises(ValueError):
                r.component_count('\n'.join(line.format(n) for n in groups))

    def test_two_baselines_rejected(self):
        with self.assertRaisesRegex(ValueError,'choose either'): r.run(Path('x'),Path('y'),Path('z'),True)

    def test_wrong_archive_fails_before_extraction(self):
        with tempfile.TemporaryDirectory() as d:
            a=Path(d,'wrong.zip'); a.write_bytes(b'not our archive'); out=Path(d,'out'); out.mkdir()
            with self.assertRaisesRegex(ValueError,'original .32'): r.prepare(a,out)
            self.assertEqual(list(out.iterdir()),[])


if __name__=='__main__':unittest.main()
