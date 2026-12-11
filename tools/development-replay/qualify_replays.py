"""Run the actual settings and theme UI rollback suites on three NEW developer builds."""
import argparse
import json
import os
from pathlib import Path
import sys

from replay import ROOT, archive, inventory, plan


def need(v,why):
    if not v:raise ValueError(why)


def verify_build(root,version):
    root=root.resolve(strict=True);src=root/'source';exe=root/'HarborDock.exe';receipt=root/'build-receipt.json'
    b=json.loads(receipt.read_bytes());steps=plan(version);last=steps[-1];identity=f'HarborDesk Dock 0.6.0-preview.{version}'
    need(b['scope']=='development_source_only' and b['release_qualification'] is False and b['identity']==identity
         and b['profile']=='debug' and b['source_unchanged'] is True and b['steps']==steps
         and json.loads((root/'source-receipt.json').read_bytes())['steps']==steps,'wrong build receipt')
    need(inventory(src)==(last['files'],last['source_digest']),'source no longer matches reference')
    sha=archive.digest(exe);need(sha==b['exe_sha256'] and archive.run([str(exe),'--version'],cwd=root,timeout=15)==identity,
                                'development EXE changed or wrong version')
    # The manifest below is written independently from the suite's freeze proof.
    manifest=dict(base_commit=b['base'],steps=steps,files=last['files'],ordered_content_digest=last['source_digest'])
    return src,exe,sha,identity,manifest


def run(roots,out):
    out=archive.new_output(out,ROOT);subjects={};proofs={}
    for v,root in zip((27,28,29),roots,strict=True):
        src,exe,sha,ident,manifest=verify_build(root,v);subjects[v]=(src,exe,sha)
        path=out/f'manifest-{v}.json';archive.json_new(path,manifest)
        proof=dict(proof_kind='development-freeze',frozen=True,released=False,version=ident,binary_sha256=sha,
                   source_manifest_sha256=archive.digest(path),base_commit=manifest['base_commit'])
        if v==27:proof['source_commit']='2c755c945f3adf93a06cbaee19f359982f7a98e1'
        proofs[v]=out/f'freeze-{v}.json';archive.json_new(proofs[v],proof)
    rows=[]
    for v,script,count in [(28,'settings_panel_smoke.py',29),(29,'theme29-native/theme_smoke.py',23)]:
        report=out/f'{v}-native.json'; src,exe,sha=subjects[v]; old=subjects[v-1]
        args=[sys.executable,'-B','-X','utf8',str(src/'tools'/script),str(exe),str(old[1]),str(report),
              '--previous-proof',str(proofs[v-1])]
        if v==28:args.extend(['--mode','development-freeze'])
        else:args.extend(['--candidate-proof',str(proofs[v]),'--snapshots',str(out/'theme-pixels')])
        env={k:w for k,w in os.environ.items() if not k.startswith('HARBORDOCK_')};env.update(
            LOCALAPPDATA=str(out/f'local-{v}'),APPDATA=str(out/f'roaming-{v}'),PYTHONDONTWRITEBYTECODE='1')
        archive.run(args,cwd=out,env=env,log=out/f'{v}-native.log',timeout=240)
        r=json.loads(report.read_bytes()); key='exe_sha256' if v==28 else 'candidate_sha256'
        need(r['passed'] is True and r['status']=='DEVELOPMENT_PASS' and r['release_qualification'] is False
             and r[key]==sha and r['previous_sha256']==old[2] and r['previous_proof_sha256']==archive.digest(proofs[v-1])
             and len(r['checks'])==count and all(b is True for b in r['checks'].values()), 'incomplete UI pair')
        if v==29:need(r['candidate_proof_sha256']==archive.digest(proofs[v]),'changed candidate proof')
        rows.append(dict(preview=v,exe_sha256=sha,previous_sha256=old[2],checks=count,
                         native_report_sha256=archive.digest(report),normal_process_exits=r['normal_process_exits']))
        print(f'.{v}/.{v-1}: {count}/{count}',flush=True)
    for v,root in zip((27,28,29),roots,strict=True):need(verify_build(root,v)[2]==subjects[v][2],'changed during QA')
    archive.json_new(out/'verified-pairs.json',dict(scope='source_replay_native_development',release_qualification=False,
                    runs=rows,field_checks_completed=[]))


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('replay27','replay28','replay29','new_output'):p.add_argument(name,type=Path)
    a=p.parse_args();run((a.replay27,a.replay28,a.replay29),a.new_output)
