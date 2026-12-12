"""Run the downloaded standalone source-only path in an owned never-input Desktop."""
import argparse
import json
from pathlib import Path
import sys
import traceback
from config import *
from owned_controls import Run

def main(downloads,out):
    out.mkdir(exist_ok=False);native={};raw=dict(passed=False,native=native)
    try:
        tool=downloads/'rebuild_source.py';archive=downloads/SOURCE_NAME
        need(tool.read_bytes()==(HERE/'rebuild_source.py').read_bytes(),'downloaded_rebuilder_changed')
        with Run(out/'job',out/'profile',native) as run:
            run.env.update(PYTHONDONTWRITEBYTECODE='1',PYTHONUTF8='1')
            output=run.capture(sys.executable,['-B','-X','utf8',str(tool),str(archive),str(out/'unpacked'),'--source-only'])
            need(output==['源码逐文件回读通过：'+str(SOURCE_FILES)+' 文件；'+SOURCE_TREE,''],'source_only_output_failed')
            run.finish()
        source=json.loads((out/'unpacked/source.json').read_bytes())
        need(source['passed'] and source['files']==SOURCE_FILES and source['tree_sha256']==SOURCE_TREE
             and source['zip_sha256']==sha(archive) and clean(native),'source_only_receipt_failed')
        files=inventory(out/'unpacked/HarborDesk')
        need(len(files)==SOURCE_FILES and tree_digest(files)==SOURCE_TREE,'source_only_final_readback_failed')
        raw.update(passed=True,files=SOURCE_FILES,tree=SOURCE_TREE,source_receipt='unpacked/source.json',
            zip_sha256=sha(archive),rebuild_sha256=sha(tool),source_preserved=True)
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',raw)
    print(json.dumps({k:v for k,v in raw.items() if k!='native'},ensure_ascii=False),flush=True)
    return raw['passed']

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('downloads',type=Path);p.add_argument('out',type=Path)
    a=p.parse_args();raise SystemExit(0 if main(a.downloads.resolve(strict=True),a.out.resolve()) else 1)
