"""Pure readback-carrier contracts; generated fixture files are not native evidence."""
import os
from pathlib import Path
import unittest
import uuid
import batch_check as m

class CarrierContracts(unittest.TestCase):
    def root(self):
        parent=Path(os.environ['HARBOR_BATCH_TEST_ROOT']).resolve(strict=True)
        root=parent/uuid.uuid4().hex
        root.mkdir()
        return root
    def grid(self):
        root=self.root()
        for group in range(9):
            for material in range(4):
                (root/f'fixture-{group}-material-{material}.ppm').write_bytes(m.HEADER+b'\x00'*(192*128*3))
        return root
    def test_output_requires_absolute(self):
        with self.assertRaises(AssertionError):
            m.output_directory(Path('.'),self.root())
    def test_output_rejects_source_tree(self):
        root=self.root()
        with self.assertRaises(AssertionError):
            m.output_directory(root,root)
    def test_readback_grid(self):
        self.assertEqual(len(m.readbacks(self.grid())),36)
    def test_readback_missing(self):
        root=self.grid()
        (root/'fixture-0-material-0.ppm').rename(root/'retained-original.ppm.bin')
        with self.assertRaises(AssertionError):
            m.readbacks(root)
    def test_readback_header(self):
        root=self.grid()
        path=root/'fixture-0-material-0.ppm'
        path.write_bytes(b'P3'+path.read_bytes()[2:])
        with self.assertRaises(AssertionError):
            m.readbacks(root)
    def test_readback_pixel_length(self):
        root=self.grid()
        path=root/'fixture-0-material-0.ppm'
        path.write_bytes(path.read_bytes()[:-1])
        with self.assertRaises(AssertionError):
            m.readbacks(root)

if __name__=='__main__':
    unittest.main(verbosity=2)
