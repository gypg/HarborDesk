"""Check the DXGI window, rollback visuals and hidden forced-busy lifecycle before taking the screen."""
import argparse
import json
import os
from pathlib import Path
import subprocess

from overlay import BINARY, IDENTITY, R2_PATCH, base


def need(value, msg):
    if not value:
        raise ValueError(msg)


def pair(build, frozen):
    exe, old = build/BINARY, frozen/'HarborDock.exe'
    receipt = json.loads((build/'slot-build.json').read_bytes())
    need(receipt['diagnostic'] is True and receipt['distribution'] is False and receipt['r2_patch_sha256']==R2_PATCH
         and receipt['identity']==IDENTITY and receipt['frozen_sha256']==base.digest(old)==base.FROZEN_SHA256
         and base.digest(exe)==receipt['exe_sha256'], 'wrong experiment or frozen product')
    return exe, old, receipt


def hidden(build, frozen, out):
    exe, old, receipt=pair(build,frozen)
    out.mkdir(parents=True, exist_ok=False)
    rows=[]; frames={}
    commands=[('hit',['--self-check'],'PASS hidden window: hit'),
              ('rebuild',['--display-check'],'restored DXGI draw'),('frames',['--gpu-frames','frames'],None)]
    for mode, binary in [('frozen',old),('control',exe),('slot',exe)]:
        for label,args,marker in commands+([('busy',['--self-check'],'PASS slot window: merged requests')]
                                           if mode=='slot' else []):
            d=out/f'{mode}-{label}'; d.mkdir()
            env={k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_')}
            env.update(LOCALAPPDATA=str(d/'local'),APPDATA=str(d/'roaming'))
            if mode!='frozen':
                env.update(HARBORDOCK_SLOT_MODE=mode,HARBORDOCK_STAGE_TRACE=str(d/'stage.jsonl'))
            if label=='busy': env['HARBORDOCK_SLOT_SELFTEST']='1'
            with (d/'log.txt').open('xb') as log:
                p=subprocess.run([binary,*args],cwd=d,env=env,stdout=log,stderr=subprocess.STDOUT,
                                 timeout=50,creationflags=getattr(subprocess,'CREATE_NO_WINDOW',0))
            need(p.returncode==0 and (not marker or marker in (d/'log.txt').read_text(encoding='utf8')),
                 f'{mode} {label}: inspect log.txt')
            row=dict(mode=mode,case=label,normal_exit=True)
            if mode!='frozen':
                raw=[json.loads(line) for line in (d/'stage.jsonl').read_bytes().splitlines()]
                need(raw[-1]['normal_shutdown'] and raw[-1]['run_ok'] and all(not raw[-1][k] for k in
                     ('overflow','unfinished_slots','after_seal','clock_errors')),'unfinished hidden trace')
                events=raw[1:-1]; chains=[e['value'] for e in events if e['stage']=='slot_chain']
                need(chains==[int(mode=='slot')]*(2 if label in ('rebuild','busy') else 1),'wrong actual chain creation')
                if label=='busy':
                    need([e['value'] for e in events if e['stage']=='slot_submitted']==[2,3]
                         and sum(e['stage']=='slot_stale' for e in events)==3
                         and sum(e['stage']=='slot_defer' for e in events)==5
                         and sum(e['stage']=='slot_wake' for e in events)==2,'hidden message/revision trace mismatch')
                row['chain_depth_one_checked']=bool(mode=='slot'); row['trace_sha256']=base.digest(d/'stage.jsonl')
            if label=='frames':
                frames[mode]={p.name:base.digest(p) for p in (d/'frames').glob('*.bmp')}
                expected={f'{pose}-{dpi}.bmp' for pose in ('rest','hover','return') for dpi in (96,120,144)} | {
                    f'grid-{material}.bmp' for material in ('liquid','frosted','transparent')}
                need(set(frames[mode])==expected,'incomplete rendered image set')
            rows.append(row); print(mode,label,'ok',flush=True)
    need(frames['frozen']==frames['control']==frames['slot'],'rendered pixels differ from .26')
    pair(build,frozen)
    result=dict(diagnostic=True,release_qualification=False,exe_sha256=receipt['exe_sha256'],
                frozen_sha256=base.FROZEN_SHA256,passed=True,cases=rows,identical_bitmaps=frames['frozen'])
    base.json_new(out/'result.json',result)
    return result


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for k in ('build','frozen','new_output'):p.add_argument(k,type=Path)
    a=p.parse_args();hidden(*(k.resolve() for k in (a.build,a.frozen,a.new_output)))
