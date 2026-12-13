"""Create all bound source tooling outside the immutable carrier."""
from __future__ import annotations
import argparse
import ast
import base64
import io
import re
import zipfile
from config import *
from package import write_zip,source_archive,bind_inputs,members

def bound_rebuilder(source):
    helpers={n:(HERE/n).read_bytes() for n in ('owned_controls.py','support/native.py',
             'support/sandbox.py','support/p1_window_smoke.py')}
    helpers['config.py']=(
        'from pathlib import Path\nimport hashlib\nCLASS='+repr(CLASS)+'\nCONTROL_IDS='+repr(CONTROL_IDS)+
        '\ndef sha(path):\n    with Path(path).open("rb") as stream:return hashlib.file_digest(stream,"sha256").hexdigest()\n').encode()
    buf=io.BytesIO()
    with zipfile.ZipFile(buf,'w') as archive:
        for name,data in sorted(helpers.items()):
            item=zipfile.ZipInfo(name,(2026,12,13,0,0,0));item.create_system=3;item.external_attr=0o100644<<16
            archive.writestr(item,data,compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    text=(HERE/'rebuild_source.py').read_text('utf8')
    values=dict(FILES=repr(source['files']),TREE=repr(source['tree']),ZIP_SHA=repr(source['zip_sha256']),
                ZIP_BYTES=str(source['zip_bytes']),HELPERS=repr(base64.b85encode(buf.getvalue()).decode()))
    for key,value in values.items():
        text,count=re.subn('^'+key+r' = .*$',lambda _:key+' = '+value,text,count=1,flags=re.M)
        need(count==1,'missing_rebuilder_anchor:'+key)
    ast.parse(text)
    return text.encode()

def main(batch):
    value=require_release(batch);globals().update(apply_binding(value['product_context']))
    bind_inputs(PRODUCT,ROLLBACK/'HarborDock.exe')
    out=owned_output(Path(batch)/'a');out.mkdir()
    downloads=Path(batch)/'d'
    source=read(Path(batch)/'k/source-archive.json')
    need(sha(downloads/SOURCE_NAME)==source['zip_sha256'],'source_archive_changed')
    with (downloads/'rebuild_source.py').open('xb') as stream:stream.write(bound_rebuilder(source))
    write_json(out/'verified.json',dict(passed=True,source=source,rebuild=binding(downloads/'rebuild_source.py'),
        frozen_carrier_preserved=inventory(CARRIER)==value['carrier_files'],source_root='HarborDesk/',
        source_only_args=['-B','-X','utf8','rebuild_source.py',SOURCE_NAME,'new-source50','--source-only'],
        rebuild_args=['-B','-X','utf8','rebuild_source.py',SOURCE_NAME,'new-build50'],
        build_target='new-build50/target',cargo_executed=False))
    print('独立源码脚本已绑定；冻结载体保持',flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('batch',type=Path);main(p.parse_args().batch)
