"""Create uniquely named paired/source archives and bind the standalone rebuilder."""
import argparse
import ast
import base64
import io
from pathlib import Path
import re
import zipfile
from config import *
from package import source_archive,members,write_zip

def main(product,old,downloads,out):
    verify_inputs(product,old);out.mkdir(exist_ok=False)
    source=source_archive(product,downloads/SOURCE_NAME)
    write_json(out/'source-archive.json',source)
    buf=io.BytesIO()
    names=('config.py','owned_controls.py','support/native.py','support/sandbox.py','support/p1_window_smoke.py')
    with zipfile.ZipFile(buf,'w') as z:
        for name in names:
            item=zipfile.ZipInfo(name,(2026,12,13,0,0,0));item.external_attr=0o100644<<16
            z.writestr(item,(HERE/name).read_bytes(),compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    path=HERE/'rebuild_source.py';text=path.read_text('utf8')
    values=dict(ZIP_SHA=repr(source['zip_sha256']),ZIP_BYTES=str(source['zip_bytes']),
        HELPERS=repr(base64.b85encode(buf.getvalue()).decode()))
    for key,value in values.items():
        text,count=re.subn('^'+key+r' = .*$',lambda _:key+' = '+value,text,count=1,flags=re.M)
        need(count==1,'missing_rebuild_anchor:'+key)
    ast.parse(text);tmp=path.with_suffix('.next');tmp.write_text(text,encoding='utf8',newline='\n');tmp.replace(path)
    with (downloads/'rebuild_source.py').open('xb') as stream:stream.write(path.read_bytes())
    trial=members(product,old);write_zip(trial,downloads/TRIAL_NAME)
    write_json(out/'prepared.json',dict(passed=True,trial_members=len(trial),
        archives={n:dict(sha256=sha(downloads/n),bytes=(downloads/n).stat().st_size) for n in (TRIAL_NAME,SOURCE_NAME)},
        rebuild_sha256=sha(downloads/'rebuild_source.py'),installer_sha256=INSTALLER_SHA))
    print('完整源码 ZIP、配对试用 ZIP 与独立重建工具已生成并逐成员回读',flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('product','old45','downloads','out'):p.add_argument(n,type=Path)
    a=p.parse_args();main(a.product.resolve(strict=True),a.old45.resolve(strict=True),
        a.downloads.resolve(strict=True),a.out.resolve())
