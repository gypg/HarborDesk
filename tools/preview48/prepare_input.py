"""Freeze an explicit carrier whitelist and one complete actual product pair."""
from __future__ import annotations
import argparse
import ast
from pathlib import Path
from config import *
from input_contract import verify_products

SOURCE_PATHS=(
 'docs/preview-48.md',
 *('tools/preview48/'+name for name in (
 'config.py','input-policy.json','input_contract.py','references.json','prepare_input.py',
 'test_contracts.py','Start-Trial.template.ps1','package.py','pair.py','verify_gui.py',
 'owned_controls.py','settings_controls.py','prepare_archives.py','rebuild_source.py',
 'verify_source.py','run_batch.py','record_delivery.py','integrate.py','README.md',
 'support/native.py','support/sandbox.py','support/p1_window_smoke.py')))

def main(out):
    out=owned_output(out)
    files=inventory(CARRIER)
    need(set(files)==set(SOURCE_PATHS) and len(files)==len(SOURCE_PATHS),'exact_carrier_source_whitelist_required')
    for name in files:
        relative_path(name)
        if name.endswith('.py'): ast.parse((CARRIER/name).read_text('utf8'),filename=name)
    context=verify_products(PRODUCT,ROLLBACK)
    baseline=read(OWNED_ROOT/'baseline.json')
    provenance=[]
    for row in baseline['readonly_inputs']+baseline['references']:
        need(sha(row['path'])==row['sha256'],'readonly_provenance_changed:'+row['path'])
        provenance.append(binding(row['path']))
    for row in baseline['copied_files']:
        need(sha(row['source'])==row['sha256'],'original_frozen_carrier_changed:'+row['source'])
        provenance.append(binding(row['source']))
    provenance.append(binding(OWNED_ROOT/'baseline.json'))
    provenance.append(binding(OWNED_ROOT/'music-output-diagnostic-1/verified.json'))
    provenance.append(binding(OWNED_ROOT/'b1/batch-failure.json'))
    provenance.append(binding(OWNED_ROOT/'b1/k/extracted/verified.json'))
    provenance.append(binding(OWNED_ROOT/'b1/input.json'))
    worktree=Path(baseline['worktree_readonly'])
    before={n:sha(worktree/n) if (worktree/n).is_file() else None for n in files}
    out.mkdir();(out/'d').mkdir()
    write_json(out/'input.json',dict(schema=1,kind='preview48_complete_delivery_input',
        products_verified=True,product=str(PRODUCT),rollback=str(ROLLBACK),product_context=context,
        carrier_files=files,carrier_tree=tree_digest(files),source_paths=list(SOURCE_PATHS),
        provenance=provenance,worktree=str(worktree),worktree_base_hashes=before,
        cumulative_rust_execution=False,core_native_execution=False))
    print('冻结完成：'+str(out/'input.json'),flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('out',type=Path);main(p.parse_args().out)
