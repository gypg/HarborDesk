"""先生成完整源码ZIP，再把真实SHA/长度及本批helpers绑定进独立重建工具。"""
import argparse
import ast
import base64
import io
import json
from pathlib import Path
import re
import zipfile

from config import HERE,SOURCE_FILES,SOURCE_TREE,VERSION_TEXT,product_identity,need,write_json
from package import source_archive,SOURCE_NAME,write_zip

HELPER_NAMES=('config.py','identity.json','owned_controls.py','support/native.py',
              'support/sandbox.py','support/p1_window_smoke.py')


def main(product,old,downloads,out):
    product_identity(product,old)
    out.mkdir(exist_ok=False)
    proof=source_archive(product,downloads/SOURCE_NAME,existing=(downloads/SOURCE_NAME).exists())
    write_json(out/'source-archive.json',proof)
    buf=io.BytesIO()
    with zipfile.ZipFile(buf,'w') as z:
        for name in HELPER_NAMES:
            item=zipfile.ZipInfo(name,(2026,12,12,0,0,0));item.external_attr=0o100644<<16
            z.writestr(item,(HERE/name).read_bytes(),compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    embedded=base64.b85encode(buf.getvalue()).decode()
    p=HERE/'rebuild_source.py';text=p.read_text(encoding='utf8')
    values=dict(ZIP_BYTES=str(proof['zip_bytes']),ZIP_SHA=repr(proof['zip_sha256']),
                TREE_SHA=repr(SOURCE_TREE),FILES=str(SOURCE_FILES),VERSION=repr(VERSION_TEXT),HELPERS=repr(embedded))
    for key,value in values.items():
        text,n=re.subn('^'+key+r' = .*$',lambda _:key+' = '+value,text,count=1,flags=re.M)
        need(n==1,'独立重建锚点不符：'+key)
    ast.parse(text)
    tmp=p.with_suffix('.next');tmp.write_text(text,encoding='utf8',newline='\n');tmp.replace(p)
    target=downloads/'rebuild_source.py'
    with target.open('xb') as stream:stream.write(p.read_bytes())
    print(json.dumps(proof,ensure_ascii=False),flush=True)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for key in ('product','old43','downloads','out'):p.add_argument(key,type=Path)
    a=p.parse_args()
    main(a.product.resolve(strict=True),a.old43.resolve(strict=True),a.downloads.resolve(strict=True),a.out.resolve())
