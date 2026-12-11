"""Audit the original .30 archive and make its 31-file patch independent of autocrlf."""
import argparse
import difflib
import json
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

from read_public import _check_archive_paths, _extract_source
from replay import ROOT, archive, inventory, plan


def normalize(base,source_zip,original_patch,manifest,out):
    reference=plan(29)[-1]
    if inventory(base)!=(reference['files'],reference['source_digest']):
        raise ValueError('base is not the published .29 tree')
    out=archive.new_output(out,ROOT)
    with zipfile.ZipFile(source_zip) as z:
        entries=_check_archive_paths(z)
        if any(i.filename.split('/')[0]!='HarborDesk' for i in entries):
            raise ValueError('unexpected .30 archive root')
    src=_extract_source(source_zip,entries,'HarborDesk',out/'archive')
    def files(root):
        return {p.relative_to(root).as_posix():archive.digest(p) for p in root.rglob('*') if p.is_file()}
    before,after=files(base),files(src)
    recorded=json.loads(manifest.read_bytes())['files']
    if len(recorded)!=len(after) or {r['path']:r['sha256'] for r in recorded}!=after:
        raise ValueError('original archive differs from its source manifest')
    changed=[name for name in sorted(before.keys()|after.keys()) if before.get(name)!=after.get(name)]
    original_names=re.findall(rb'^diff --git a/(.+) b/\1$',original_patch.read_bytes(),re.MULTILINE)
    if len(changed)!=31 or len(original_names)!=31 or sorted(n.decode('utf8') for n in original_names)!=changed:
        raise ValueError('archive and original patch must change the same 31 files')
    rows=[];original_rows=[]
    for name in changed:
        # read_bytes().decode() preserves CRLF. read_text() would silently normalize it.
        old=(base/name).read_bytes().decode('utf8').splitlines(keepends=True) if name in before else []
        new=(src/name).read_bytes().decode('utf8').splitlines(keepends=True) if name in after else []
        if any(text and not text[-1].endswith('\n') for text in (old,new)):
            raise ValueError('this normalizer requires terminated UTF-8 text lines')
        rows.append(f'diff --git a/{name} b/{name}\n')
        if name not in before:rows.append('new file mode 100644\n')
        if name not in after:rows.append('deleted file mode 100644\n')
        rows.extend(difflib.unified_diff(old,new,fromfile='a/'+name if old else '/dev/null',
                                        tofile='b/'+name if new else '/dev/null'))
        original_rows.append(f'diff --git a/{name} b/{name}\n')
        if name not in before:original_rows.append('new file mode 100644\n')
        original_rows.extend(difflib.unified_diff([line.replace('\r\n','\n') for line in old],
            [line.replace('\r\n','\n') for line in new],fromfile='a/'+name if old else '/dev/null',
            tofile='b/'+name if new else '/dev/null'))
    if ''.join(original_rows).encode('utf8')!=original_patch.read_bytes():
        raise ValueError('original patch bytes are not the same per-file transform with universal newlines')
    normalized=out/'spectrum30.patch'
    normalized.write_bytes(''.join(rows).encode('utf8'))
    readback=out/'readback';shutil.copytree(base,readback)
    probe=subprocess.run(['git','-c','core.autocrlf=false','apply','--check','--whitespace=nowarn',str(original_patch)],
                         cwd=base,stdout=subprocess.PIPE,stderr=subprocess.PIPE,
                         creationflags=getattr(subprocess,'CREATE_NO_WINDOW',0),timeout=30)
    for flags in (['--check'],[]):
        archive.run(['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*flags,str(normalized)],cwd=readback)
    actual=files(readback)
    if actual!=after:raise ValueError('normalized patch does not reproduce every original archive byte')
    count,signature=inventory(readback)
    proof=dict(schema=1,original_patch_sha256=archive.digest(original_patch),
               original_archive_sha256=archive.digest(source_zip),original_manifest_sha256=archive.digest(manifest),
               normalized_patch_sha256=archive.digest(normalized),changed_files=changed,
               original_patch_regenerated_byte_for_byte=True,
               normalization='preserve CRLF in removed lines; reproduce the original LF target bytes',
               original_check=dict(core_autocrlf=False,exit_code=probe.returncode,stderr=probe.stderr.decode('utf8').strip()),
               matching_files=count,source_digest=signature,
               files=[dict(path=p,base_sha256=before.get(p),archive_sha256=after[p],readback_sha256=actual[p]) for p in sorted(after)])
    archive.json_new(out/'normalization-receipt.json',proof)
    return proof


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('base29','source_zip','original_patch','source_manifest','new_output'):p.add_argument(name,type=Path)
    a=p.parse_args();r=normalize(a.base29,a.source_zip,a.original_patch,a.source_manifest,a.new_output)
    print(json.dumps({k:r[k] for k in ('normalized_patch_sha256','matching_files','source_digest')}))
