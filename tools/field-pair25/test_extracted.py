"""Verify the exact music receipt parser and the embedded manual recorder from the final ZIP."""
import argparse
import json
import os
from pathlib import Path
import shutil
import zipfile

from pack_pair import PINS, SIX, RECORDER, archive_files, inspect, jb, need, sha
from qualify_pair import run, shell_args

MUSIC_TEST = r'''param($Checker)
$ErrorActionPreference='Stop'
. $Checker -ExtractedDirectory 'not-used' -OutputJson 'not-used.json'
$end='PASS isolated local music queue and native controls'
$diag='music-panel .23 native: backend position_ms, LRC cache, pause/resume, keyboard, missing/bad LRC, 64-row scroll anchor, source change, read-only files and close PASS'
$timing='synthetic PCM position_ms: ready=0, playing=165, paused=166, held=180, resumed=268, stopped=0, closed=None'
$good=$diag+"`n"+$timing+"`n"+$end
if (!(Test-PairedOutput '--music-check' $good '' $end)) {throw 'rejected valid diagnostic and final receipt'}
foreach ($bad in @($end,('FAIL'+"`n"+$good),($good+"`n"+'extra'),($good.Replace('playing=165','playing=FAIL')),($good.Replace('closed=None','closed=Some')),($good.Replace($end,'PASS other')),($good+"`n"+$end))) {
    if (Test-PairedOutput '--music-check' $bad '' $end) {throw 'accepted ambiguous music output'}
}
if (Test-PairedOutput '--music-check' $good 'error' $end) {throw 'accepted stderr'}
if (!(Test-PairedOutput '--self-check' 'PASS fixture' '' 'PASS fixture')) {throw 'single-line check failed'}
if (Test-PairedOutput '--self-check' $good '' $end) {throw 'other checks must stay exact'}
[Console]::WriteLine('11 receipt cases passed')
'''


def check(kit, earlier, out):
    data=kit.read_bytes();files=archive_files(data);inspect(files)
    receipt=json.loads((earlier/'qualification.json').read_bytes());need(receipt['kit_sha256']==sha(data),'different qualification input')
    out=out.resolve();out.mkdir(parents=True,exist_ok=False);records={}
    for ed,host in [('Desktop','powershell.exe'),('Core','pwsh.exe')]:
        sh=shutil.which(host);env={k:v for k,v in os.environ.items() if k.upper()!='PSMODULEPATH'}
        root=out/ed;root.mkdir(); qualified=earlier/f'{ed} 现场 [24-25] &';trial=qualified/'试用 [B]'
        for v in (24,25):need(sha((trial/str(v)/'HarborDock.exe').read_bytes())==PINS[v][3],'test image no longer matches')
        nested=qualified/'解压件 [A]/tools/field-sheet-tools-1.zip';need(sha(nested.read_bytes())==RECORDER,'different recorder')
        with zipfile.ZipFile(nested) as z:z.extractall(root)
        tool=root/'field-sheet-ps/FieldSheet.ps1'
        def test(label,*args):return json.loads(run(shell_args(sh,tool,*args),root,label,env=env))
        pair=test('pair','-Action','verify-pair','-Exe25',trial/'25/HarborDock.exe','-Exe24',trial/'24/HarborDock.exe')
        need(pair['executed'] is False and pair['candidate']['sha256']==PINS[25][3] and pair['previous']['sha256']==PINS[24][3],'wrong recorder identity')
        for v in (24,25):
            sheet=root/f'new-{v}.json';created=test('new-'+str(v),'-Action','new','-Preview',v,'-ExePath',trial/str(v)/'HarborDock.exe','-OutputSheet',sheet)
            reviewed=test('review-'+str(v),'-Action','review','-Preview',v,'-InputSheet',sheet)
            need(created==reviewed and reviewed['by_check']=={k:'not_tested' for k in SIX}, 'unexpected physical result')
        t=root/'test-output.ps1'; t.write_bytes(MUSIC_TEST.encode('utf-8-sig')); checked=[]
        for v in (24,25):
            checker=root/f'Check-{v}.ps1';checker.write_bytes(files[f'tools/Check-{v}.ps1'])
            need(run(shell_args(sh,t,checker),root,f'music-{v}',env=env).decode().strip()=='11 receipt cases passed','parser contract mismatch')
            checked.append(v)
        records[ed]=dict(recorder_executed_product=False,matched_pair=[25,24],new_and_reviewed_blank=[24,25],
                         music_checker_versions=checked,parser_contract_cases_per_checker=11,hardware_observations=[])
    (out/'summary.json').write_bytes(jb(dict(kit_sha256=sha(data),recorder_sha256=RECORDER,hosts=records)))
    print('both embedded recorders, four blank records and four exact output parsers passed')


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('kit','earlier','out'):p.add_argument(name,type=Path)
    a=p.parse_args();check(a.kit.resolve(strict=True),a.earlier.resolve(strict=True),a.out)
