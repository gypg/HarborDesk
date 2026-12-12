"""Run the bound standalone source-only script inside an owned Desktop/Job."""
from __future__ import annotations
import argparse
import sys
import traceback
from config import *
from owned_controls import Run

def main(batch):
    value=require_release(batch);globals().update(apply_binding(value['product_context']))
    out=owned_output(Path(batch)/'s');out.mkdir();native={};raw=dict(passed=False,native=native)
    try:
        downloads=Path(batch)/'d';tool=downloads/'rebuild_source.py';archive=downloads/SOURCE_NAME
        need(binding(tool)==read(Path(batch)/'a/verified.json')['rebuild'],'bound_rebuilder_changed')
        with Run(out/'job',out/'profile',native) as run:
            run.env.update(PYTHONDONTWRITEBYTECODE='1',PYTHONUTF8='1')
            output=run.capture(sys.executable,['-B','-X','utf8',str(tool),str(archive),str(out/'unpacked'),'--source-only'])
            need(output==['源码逐文件回读通过：'+str(SOURCE_FILES)+' 文件；'+SOURCE_TREE,''],'source_only_output_failed')
            run.finish()
        source=read(out/'unpacked/source.json');files=inventory(out/'unpacked/HarborDesk')
        need(source['passed'] and source['files']==SOURCE_FILES and source['tree_sha256']==SOURCE_TREE
             and source['zip_sha256']==sha(archive) and clean(native)
             and files==inventory(PRODUCT/'source'),'standalone_source_only_readback_failed')
        need(not (out/'unpacked/target').exists(),'source_only_unexpected_target')
        raw.update(passed=True,files=SOURCE_FILES,tree=SOURCE_TREE,zip_sha256=sha(archive),
                   rebuild_sha256=sha(tool),source_root='HarborDesk/',cargo_executed=False,
                   source_preserved=True,target_created=False)
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',raw)
    print(json.dumps({k:v for k,v in raw.items() if k!='native'},ensure_ascii=False),flush=True)
    return raw['passed']

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('batch',type=Path)
    raise SystemExit(0 if main(p.parse_args().batch) else 1)
