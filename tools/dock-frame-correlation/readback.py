"""Reapply a saved patch to the archived .26 source and compare every source file."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
from build import extract,inventory,command,sha,write,regular,BINARY,IDENTITY
import overlay


def run(build,out):
    build,out=regular(build),regular(out)
    if out.exists() or out.is_relative_to(build) or build.is_relative_to(out):raise ValueError('new_separate_readback_required')
    receipt=json.loads((build/'build.json').read_bytes())
    if receipt['source_commit']!=overlay.COMMIT or receipt['binary_identity']!=IDENTITY:raise ValueError('wrong_diagnostic_receipt')
    if sha(build/'source.tar')!=receipt['source_archive_sha256'] or sha(build/'dock-correlation.patch')!=receipt['patch_sha256']:
        raise ValueError('archive_or_patch_changed')
    if sha(build/BINARY)!=receipt['exe_sha256']:raise ValueError('diagnostic_exe_changed')
    out.mkdir(parents=True)
    fresh=out/'source';extract(build/'source.tar',fresh);before=inventory(fresh)
    original={name:(fresh/name).read_bytes() for name in overlay.EDITS}
    expected=overlay.patched(original,Path(__file__).resolve().parent)
    patch=overlay.patch_bytes(original,expected)
    if patch!=(build/'dock-correlation.patch').read_bytes():raise ValueError('current_tool_patch_differs_from_built_patch')
    command(['git','apply','--check',str(build/'dock-correlation.patch')],cwd=fresh)
    command(['git','apply',str(build/'dock-correlation.patch')],cwd=fresh)
    after=inventory(fresh);selected=inventory(build/'source')
    exact=after==selected and after==before|{k:hashlib.sha256(v).hexdigest() for k,v in expected.items()}
    if not exact:raise ValueError('patched_source_readback_differs')
    protected={name:before[name]==after[name] for name in (
        'Cargo.toml','Cargo.lock','crates/dock-preview/Cargo.toml','crates/dock-preview/src/frame_clock.rs',
        'crates/dock-preview/src/scene.rs')}
    if not all(protected.values()):raise ValueError('protected_source_changed')
    result=dict(schema=1,source_commit=overlay.COMMIT,source_archive_sha256=receipt['source_archive_sha256'],
                patch_sha256=receipt['patch_sha256'],source_file_count=len(after),exact_source_equivalence=exact,
                changed_source=receipt['changed_source'],protected_source_unchanged=protected,exe_sha256=receipt['exe_sha256'])
    write(out/'readback.json',result);return result


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--build-dir',required=True,type=Path);p.add_argument('--output-dir',required=True,type=Path)
    a=p.parse_args();print(json.dumps(run(a.build_dir,a.output_dir),ensure_ascii=False))
