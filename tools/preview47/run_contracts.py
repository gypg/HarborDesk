"""Run release archive contracts under a fresh owned never-input Desktop and Job."""
import argparse
import json
from pathlib import Path
import sys
import traceback
from config import HERE,clean,write_json,need
from owned_controls import Run

def main(out):
    out.mkdir(exist_ok=False);native={};result=dict(passed=False,tests=7,native=native)
    try:
        with Run(out/'job',out/'profile',native) as run:
            run.env['PYTHONDONTWRITEBYTECODE']='1';run.env['PYTHONUTF8']='1'
            logs=run.capture(sys.executable,['-B','-X','utf8',str(HERE/'test_package.py'),'-v'])
            need('Ran 7 tests' in logs[1] and logs[1].endswith('OK'),'release_contract_count_or_status')
            run.finish()
        need(clean(native),'release_contract_cleanup')
        result['passed']=True
    except Exception as error:
        result.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',result)
    print(json.dumps(dict(passed=result['passed'],tests=7),ensure_ascii=False),flush=True)
    return result['passed']

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('out',type=Path);a=p.parse_args()
    raise SystemExit(0 if main(a.out.resolve()) else 1)
