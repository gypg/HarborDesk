"""Open two normal Dock processes against the very same isolated pin file."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from p1_window_smoke import verify
from p2_actions_smoke import until
from p2_frame_probe import msg


def check(exe):
    with tempfile.TemporaryDirectory(prefix='HarborDockSameProfile-') as d:
        root=Path(d).resolve(); target=root/'Pinned Recorder.exe'; local=root/'profile'
        source=Path(__file__).resolve().parents[1]/'crates/dock-pins/tests/fixtures/argv_recorder.rs'
        subprocess.run(['rustc',str(source),'--crate-name','fixture_recorder','-o',str(target)],check=True)
        token=root/'pin-fixture.token';token.write_bytes(b'owned HarborDesk pin test'); receipt=root/'pin-fixture.argv'
        cfg=local/'HarborDesk/InteractiveDock/dock-pins-v3.json';cfg.parent.mkdir(parents=True)
        order=[{'app':1}]+[{'builtin':k} for k in ('start','appearance','edge','music','divider','apps','center')]
        program={'source':str(target),'exe':str(target),'arguments':'','working_dir':None}
        cfg.write_text(json.dumps(dict(version=3,next_id=2,order=order,pins=[dict(id=1,program=program)])),encoding='utf-8'); original=cfg.read_bytes()
        def activate(h,_desk):
            msg(h,0x100,39);msg(h,0x100,13);until(receipt.is_file)
        with patch.dict(os.environ,LOCALAPPDATA=str(local)):
            for _ in range(2):
                verify(exe,activate,'HarborDesk.IndependentDock.Interactive')
                assert receipt.read_bytes()==b'' and cfg.read_bytes()==original;receipt.unlink()
        print('PASS two fresh normal processes selected and started the saved first pin from the same unchanged layout file.')


if __name__=='__main__':
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('exe',type=Path);check(ap.parse_args().exe.resolve(strict=True))
