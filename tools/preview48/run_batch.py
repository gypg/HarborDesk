"""One frozen input, all real pair/package/GUI/source-only stages; never Cargo."""
from __future__ import annotations
import argparse
import os
from pathlib import Path
import subprocess
import sys
import time
import traceback
from config import *

def main(batch):
    batch=Path(batch).resolve(strict=True);require_release(batch)
    need(not (batch/'stages.json').exists() and not (batch/'batch-failure.json').exists(),'fresh_batch_execution_required')
    commands=[
        ('contracts','test_contracts.py',[str(batch/'contracts')]),
        ('pair','pair.py',[str(PRODUCT),str(ROLLBACK/'HarborDock.exe'),str(batch/'p'),'--batch',str(batch)]),
        ('package','package.py',[str(PRODUCT),str(ROLLBACK/'HarborDock.exe'),str(batch/'d'),str(batch/'k'),'--batch',str(batch)]),
        ('gui','verify_gui.py',[str(batch/'d'/TRIAL_NAME),str(batch/'g'),'--batch',str(batch)]),
        ('archives','prepare_archives.py',[str(batch)]),
        ('source-only','verify_source.py',[str(batch)]),
    ]
    stages=[];passed=False
    try:
        for label,script,arguments in commands:
            check_frozen(batch)
            command=[sys.executable,'-B','-X','utf8',str(HERE/script),*arguments]
            started=time.monotonic()
            with (batch/(label+'.stdout.log')).open('xb') as stdout,(batch/(label+'.stderr.log')).open('xb') as stderr:
                process=subprocess.Popen(command,cwd=batch,env=dict(os.environ,PYTHONDONTWRITEBYTECODE='1',PYTHONUTF8='1'),
                                         stdout=stdout,stderr=stderr,creationflags=subprocess.CREATE_NO_WINDOW)
                # Individual GUI/host sessions retain their original bounded Jobs.
                # The batch waits for their natural final receipt, without killing other tasks.
                while process.poll() is None:time.sleep(.2)
            check_frozen(batch)
            row=dict(stage=label,command=command,pid=process.pid,exit_code=process.returncode,
                     elapsed_seconds=round(time.monotonic()-started,3),carrier_unchanged=True,
                     stdout=binding(batch/(label+'.stdout.log')),stderr=binding(batch/(label+'.stderr.log')))
            stages.append(row);write_json(batch/(label+'-stage.json'),row)
            print(json.dumps(row,ensure_ascii=False),flush=True)
            need(process.returncode==0,'stage_failed:'+label)
        write_json(batch/'stages.json',stages)
        from record_delivery import main as seal
        seal(batch);passed=True
    except Exception as error:
        write_json(batch/'batch-failure.json',dict(passed=False,error_type=type(error).__name__,error=str(error),stages=stages,
            carrier_unchanged=inventory(CARRIER)==read(batch/'input.json')['carrier_files']))
        (batch/'batch-failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    print(json.dumps(dict(passed=passed,batch=str(batch)),ensure_ascii=False),flush=True)
    return passed

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('batch',type=Path)
    raise SystemExit(0 if main(p.parse_args().batch) else 1)
