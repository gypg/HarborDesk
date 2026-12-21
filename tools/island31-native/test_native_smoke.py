import ctypes as c
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import native_smoke as n


class NativePolicyTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="island31-qa-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def test_explicit_pair_hashes_required(self):
        a, b = self.root / "a.exe", self.root / "b.exe"
        a.write_bytes(b"a"); b.write_bytes(b"b")
        n.validate_inputs(a, n.sha(a), b, n.sha(b))
        for left, right in (("", n.sha(b)), (n.sha(a), ""), ("a"*64, n.sha(b)), (n.sha(a), "b"*64)):
            with self.subTest(left=left, right=right), self.assertRaises(n.base.Failure):
                n.validate_inputs(a, left, b, right)
        with self.assertRaises(n.base.Failure):
            n.validate_inputs(a, n.sha(a), a, n.sha(a))

    def test_receipt_never_overwrites(self):
        path = self.root / "result.json"
        n.save_new(path, {"result": "FAIL", "原因": "保留"})
        original = path.read_bytes()
        with self.assertRaises(FileExistsError):
            n.save_new(path, {"result": "PASS"})
        self.assertEqual(path.read_bytes(), original)

    def test_local_fixture_is_actual_silence(self):
        path = self.root / "静音.wav"
        n.synthetic_wav(path, 1.25)
        with n.wave.open(str(path), "rb") as f:
            self.assertEqual((f.getnchannels(), f.getsampwidth(), f.getframerate(), f.getnframes()), (1,2,8000,10000))
            self.assertEqual(set(f.readframes(10000)), {0})

    def test_preservation_tracks_bytes_mtime_and_file_id(self):
        p = self.root / "unknown.sidecar"
        p.write_bytes(b"future")
        before = n.preserve(self.root)
        self.assertEqual(set(before[p.name]), {"sha256", "mtime_ns", "file_id"})
        p.write_bytes(b"changed")
        self.assertNotEqual(n.preserve(self.root), before)

    def test_wire_read_rejects_empty_oversize_and_busy(self):
        buffer = c.create_string_buffer(4104)
        addr = c.addressof(buffer)
        for seq, length in ((2,0), (2,4097), (3,2)):
            c.c_uint32.from_address(addr).value = seq
            c.c_uint32.from_address(addr+4).value = length
            with self.subTest(seq=seq, length=length), self.assertRaises(n.base.Failure):
                n.OwnedWire.read(addr)
        c.c_uint32.from_address(addr).value = 4
        c.c_uint32.from_address(addr+4).value = 2
        c.memmove(addr+8, b"{}", 2)
        self.assertEqual(n.OwnedWire.read(addr), (4,b"{}"))


if __name__ == "__main__":
    unittest.main()
