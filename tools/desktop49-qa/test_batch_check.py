import copy
import importlib.util
import json
from pathlib import Path
import unittest

p=Path(__file__).with_name("batch_check.py")
if not p.exists(): p=Path(__file__).with_name("batch_check49.py")
s=importlib.util.spec_from_file_location("desktop49_gate_tests",p)
B=importlib.util.module_from_spec(s);s.loader.exec_module(B)


class Contracts(unittest.TestCase):
    def case(self,name="desktop49-taskbar.exe"):
        runner={"binary_sha256":"a"*64,"exit_code":0,"timeout":False,"job_active":0,
                "input_desktop_switched":False,"desktop":"owned49","actual_explorer_mutations":0,"system_ABM_calls":0}
        native={"desktop":"owned49","passed":B.EXPECTED[name][:],"actual_explorer_writes":0}
        closes={"desktop":[{"ok":True}],"handles":[{"ok":True} for _ in range(3)]}
        return name,runner,native,"a"*64,closes

    def test_valid_taskbar(self): self.assertTrue(B.check(*self.case()))
    def test_valid_icons(self): self.assertTrue(B.check(*self.case("desktop-icons-manager.exe")))
    def reject(self,index,field,value):
        c=list(self.case());c[index][field]=value
        with self.assertRaises(ValueError): B.check(*c)
    def test_wrong_binary(self): self.reject(1,"binary_sha256","b"*64)
    def test_forced_exit(self): self.reject(1,"timeout",True)
    def test_job_remnant(self): self.reject(1,"job_active",1)
    def test_wrong_desktop(self): self.reject(2,"desktop","input")
    def test_missing_assertion(self): self.reject(2,"passed",B.EXPECTED["desktop49-taskbar.exe"][:-1])
    def test_desktop_close_failure(self): self.reject(4,"desktop",[{"ok":False}])
    def test_handle_close_failure(self): self.reject(4,"handles",[{"ok":True},{"ok":False},{"ok":True}])
    def test_system_write(self): self.reject(1,"system_ABM_calls",1)


if __name__=="__main__":
    result=unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Contracts))
    if result.wasSuccessful(): print("PASS desktop49 native gate: 10 contracts")
    raise SystemExit(0 if result.wasSuccessful() else 1)
