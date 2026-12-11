"""Recreate a selected development prefix from anonymous pinned GitHub downloads."""
import argparse
import json
from pathlib import Path
import re
import sys
import urllib.request
import zipfile

from replay import BASE, HERE, ROOT, archive, inventory, plan, select_steps
sys.path.insert(0,str(HERE.parent))
from rebuild_distributed_source import _check_archive_paths, _extract_source


def fetch(url,path,limit):
    with urllib.request.urlopen(url,timeout=30) as response,path.open('xb') as dst:
        if response.status!=200 or response.geturl()!=url:raise ValueError('unexpected public response')
        size=0
        while block:=response.read(256*1024):
            size+=len(block)
            if size>limit:raise ValueError('download exceeds expected size')
            dst.write(block)


def public_prefix(data,through,trusted):
    steps=select_steps(json.loads(data),through)
    if steps!=trusted:raise ValueError('different public manifest prefix')
    return steps


def check(commit,out,through=29):
    if not re.fullmatch('[a-f0-9]{40}',commit):raise ValueError('full publication commit required')
    trusted=plan(through)
    out=archive.new_output(out,ROOT);target=out/'public-base.zip'
    fetch('https://codeload.github.com/gypg/HarborDesk/zip/'+BASE,target,32_000_000)
    root='HarborDesk-'+BASE
    with zipfile.ZipFile(target) as z:
        entries=_check_archive_paths(z)
        if any(i.filename.split('/')[0]!=root for i in entries):raise ValueError('different public archive root')
    src=_extract_source(target,entries,root,out/'checkout')
    origin=f'https://raw.githubusercontent.com/gypg/HarborDesk/{commit}/tools/development-replay/'
    spec=out/'steps.json';fetch(origin+'steps.json',spec,10_000)
    steps=public_prefix(spec.read_bytes(),through,trusted)
    verified=[]
    for step in steps:
        patch=out/step['patch'];fetch(origin+patch.name,patch,2_000_000)
        if archive.digest(patch)!=step['sha256']:raise ValueError('different public patch')
        for flags in (['--check'],[]):
            archive.run(['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*flags,str(patch)],cwd=src)
        if inventory(src)!=(step['files'],step['source_digest']):raise ValueError('public development tree mismatch')
        verified.append(step['preview']);print('public source verified',step['preview'],flush=True)
    record=dict(scope='anonymous_source_readback',release_qualification=False,commit=commit,base_commit=BASE,
                base_zip_sha256=archive.digest(target),matching_versions=verified,steps=steps)
    archive.json_new(out/'public-receipt.json',record)
    return record


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('commit');p.add_argument('new_output',type=Path)
    p.add_argument('--through',type=int,default=29,help='last preview to read back (default: 29, preserves the original three steps)')
    a=p.parse_args();check(a.commit,a.new_output,a.through)
