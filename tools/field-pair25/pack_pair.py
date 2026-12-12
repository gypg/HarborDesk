"""Assemble, verify or deterministically repack the immutable .24/.25 offline field kit."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import zipfile

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[1]
KINDS=('windows-x64-candidate','source-candidate')
# Immutable anonymous publication: commit, portable ZIP, matching source ZIP, EXE, blank sheet.
PINS={
    24:('782e825ff19e546b6f02d1676c58932d12a212c0','ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939','1f4bcd61e281b81b855dd543a1acf3cd17e8ae1fd864ee14ab9f1a3f031b1997','c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1','8a83418df7cf9b67e16f1d43800aec39380a76ebf332bfc7309d29851a0d327b'),
    25:('e8592bb80684f2f3ccf5d4d660dab1b61c0db773','094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068','746292a51d427bc8cd013c5046b9b2b690d6c4a108d5642ac832a86045694630','f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773','f0676e0d1cb029a60d7f9a398a1b7f682e9527c1e7e498f9742fe170ac8f5225'),
}
CHECKER='8308eac323b5c7e0b5cdf35d05430ae0876e55b9b92f92f5bf5faf790e0f2fe7'
TRAY='8e5ca55170651a136264d2357678b23cef6a8370fb14b5aa9cebf445642674f0'
INSTALLER_NAME='HarborDock-user-install-20.1.zip'
INSTALLER='a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90'
RECORDER='85ec5403bd83180821aa1d46c15f78711d3c0d6fb3d8ca0e2d35e8055eb39d20'
FLAGS='version self-check display-check subtasks-check music-check performance-check wallpaper-check edge-documents-check almanac-check moments-check recurring-check calendar-check clock-check countdown-days-check pomodoro-check todo-check weather-check'.split()
SIX=('clean_win11','mixed_dpi_high_refresh','real_sleep','third_party_tray','wifi','classic_bluetooth')
FMT='HarborDock.field-pair.24-25.v1'


def need(ok,reason):
    if not ok: raise ValueError(reason)


def sha(data): return hashlib.sha256(data).hexdigest()
def jb(value): return (json.dumps(value,ensure_ascii=False,indent=2)+'\n').encode()
def name(v,k): return f'HarborDock-0.6.0-preview.{v}-{k}.zip'
def flags(v): return ['--'+s for s in FLAGS if v==25 or s!='performance-check']


def safe(s):
    return bool(isinstance(s,str) and re.fullmatch('[A-Za-z0-9._/-]+',s) and len(s)<220 and
                all(part and part not in ('.','..') and not part.endswith('.') and not
                    re.fullmatch(r'(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\..*)?',part,re.I) for part in s.split('/')))


def archive_files(data):
    need(len(data)<=40_000_000,'outer archive too large')
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        entries=z.infolist(); names=[i.filename for i in entries]
        need(1<=len(entries)<=80 and all(safe(n) for n in names) and len(names)==len(set(n.casefold() for n in names)),'unexpected outer archive names')
        need(sum(i.file_size for i in entries)<=40_000_000 and all(i.file_size<=12_000_000 and not i.flag_bits & 1 and
             i.external_attr>>16 & 0o170000 in (0,0o100000) for i in entries),'invalid outer archive entries')
        return {i.filename:z.read(i) for i in entries}


def checker(template,v,proof):
    need(sha(template)==CHECKER,'original .19 checker identity mismatch'); text=template.decode('utf-8-sig')
    def once(old,new):
        nonlocal text
        need(text.count(old)==1,'unrecognized .19 checker source');text=text.replace(old,new)
    once("$script:ExpectedVersion = 'HarborDesk Dock 0.6.0-preview.19'",f"$script:ExpectedVersion = 'HarborDesk Dock 0.6.0-preview.{v}'")
    once("$script:ExpectedExeSha256 = '8ab0a254e8eb5fabb873ab8364804a5408246dddeaa214c055146f9c635520d0'",f"$script:ExpectedExeSha256 = '{PINS[v][3]}'")
    original=re.search(r'\$script:ProbeOrder = @\(\n.*?\n\)',text,flags=re.S)
    need(original is not None,'no original offline probe order')
    once(original[0],"$script:ProbeOrder = @(\n"+',\n'.join("    '"+x+"'" for x in flags(v))+"\n)")
    once("tool = 'HarborDesk Night9 .19 field check'",f"tool = 'HarborDesk .{v} paired field check'")
    line='        $proof = [IO.File]::ReadAllText($proofPath, [Text.Encoding]::UTF8) | ConvertFrom-Json -ErrorAction Stop'
    once(line,"        if ((Get-FieldSha256 $proofPath) -cne '"+sha(proof)+"') {\n            $report.package_preflight.failure_code = 'verification_hash_mismatch'\n            throw 'verification_hash_mismatch'\n        }\n"+line)
    # The frozen music self-check emits two diagnostics before its attested final line.
    # Do not accept arbitrary preambles, an early error or a different final receipt.
    once('function Invoke-FieldProbe {',r'''function Test-PairedOutput([string]$Flag,[string]$Stdout,[string]$Stderr,[string]$Expected) {
    if ($Stderr.Length -ne 0) { return $false }
    if ($Flag -cne '--music-check') { return $Stdout -ceq $Expected }
    $lines = $Stdout -csplit "`n"
    return ($lines.Count -eq 3 -and $lines[2] -ceq $Expected -and
        $lines[0] -ceq 'music-panel .23 native: backend position_ms, LRC cache, pause/resume, keyboard, missing/bad LRC, 64-row scroll anchor, source change, read-only files and close PASS' -and
        $lines[1] -cmatch '^synthetic PCM position_ms: ready=[0-9]+, playing=[0-9]+, paused=[0-9]+, held=[0-9]+, resumed=[0-9]+, stopped=[0-9]+, closed=None$')
}

function Invoke-FieldProbe {''')
    once('($stdout -ceq $ExpectedOutput -and $stderr.Length -eq 0)', '(Test-PairedOutput $Argument $stdout $stderr $ExpectedOutput)')
    once('-WorkingDirectory $packageRoot -Argument', '-WorkingDirectory $temp -Argument')
    once('            PROCESSOR_ARCHITECTURE =', '            PROGRAMDATA = $local\n            PROCESSOR_ARCHITECTURE =')
    return text.replace('Night9','Paired').encode('utf-8-sig')


def validated(v,files):
    commit,portable,source,exe,sheet=PINS[v];version=f'HarborDesk Dock 0.6.0-preview.{v}'
    expected=dict(zip((name(v,k) for k in KINDS),(portable,source)))
    for filename,h in expected.items(): need(sha(files['packages/'+filename])==h,'public package bytes mismatch')
    with zipfile.ZipFile(io.BytesIO(files['packages/'+name(v,KINDS[0])])) as z:
        proof_bytes=z.read('docs/verification.json');proof=json.loads(proof_bytes)
        need(sha(z.read('HarborDock.exe'))==exe and proof['version']==version and proof['binary_sha256']==exe,'wrong product identity')
    need(proof_bytes==files[f'evidence/verification-{v}.json'] and set(proof['cli_checks'])==set(flags(v)),'wrong probe contracts')
    receipt=json.loads(files[f'evidence/extraction-{v}.json']);published=json.loads(files[f'evidence/public-{v}.json'])
    need(receipt['actual_extraction'] is True and receipt['exe_sha256']==exe and receipt['archives']==expected and
         published['public_anonymous_readback']['artifact_commit']==commit and receipt==published['extracted_portable'] and
         published['rebuild_from_public_source_zip']['source_zip_sha256']==source and
         published['rebuild_from_public_source_zip']['rebuilt_exe_sha256']==exe and published['extracted_cli']==proof['cli_checks'], 'receipt or offline rebuild differs')
    if v==25:need(receipt['tested_previous_sha256']==PINS[24][3],'wrong adjacent rollback')
    need(sha(files[f'sheets/field-sheet-{v}.json'])==sheet,'wrong blank field sheet')
    rows=json.loads(files[f'sheets/field-sheet-{v}.json'])['checks']
    need(set(rows)==set(SIX) and all(r['status']=='not_tested' and all(x is None for x in r['values'].values()) for r in rows.values()),'physical results already filled')
    need(files[f'tools/Check-{v}.ps1']==checker(files['developers/checker-19.ps1'],v,proof_bytes),'unexpected checker bytes')
    return dict(version=version,artifact_commit=commit,exe_sha256=exe,archives=expected,cli_flags=flags(v),field_observations='not_tested')


def inspect(files):
    manifest=json.loads(files['kit-manifest.json']); payload={k:v for k,v in files.items() if k not in ('kit-manifest.json','SHA256SUMS.txt')}
    expected={'Initialize-FieldPair.ps1','Start-Trial.ps1','README.md','LICENSE','NOTICE.md','tools/'+INSTALLER_NAME,'tools/field-sheet-tools-1.zip','tools/tray-menu-field-1.zip','developers/pack_pair.py','developers/checker-19.ps1','developers/field_observations.py','docs/field-validation.md'}
    for v in PINS:
        expected.update({'packages/'+name(v,k) for k in KINDS}); expected.update({f'tools/Check-{v}.ps1',f'evidence/verification-{v}.json',f'evidence/extraction-{v}.json',f'evidence/public-{v}.json',f'sheets/field-sheet-{v}.json'})
    need(set(payload)==expected,'missing or unexpected payload file')
    for key,sign in [('tray-menu-field-1.zip',TRAY),(INSTALLER_NAME,INSTALLER),('field-sheet-tools-1.zip',RECORDER)]:
        need(sha(payload['tools/'+key])==sign,'accessory mismatch: '+key)
    by_file={k:sha(v) for k,v in sorted(payload.items())};versions={str(v):validated(v,payload) for v in PINS}
    wanted=dict(format=FMT,versions=versions,files=by_file);need(manifest==wanted and files['kit-manifest.json']==jb(wanted),'kit manifest mismatch')
    sums={**by_file,'kit-manifest.json':sha(files['kit-manifest.json'])}
    need(files['SHA256SUMS.txt']==''.join(h+'  '+k+'\n' for k,h in sorted(sums.items())).encode(),'checksum list mismatch')
    return manifest


def publish(out,files):
    inspect(files);out.parent.mkdir(parents=True,exist_ok=True)
    with out.open('xb') as stream, zipfile.ZipFile(stream,'w') as z:
        for key,content in sorted(files.items()):
            need(safe(key),'nonportable output name');i=zipfile.ZipInfo(key,(2020,1,1,0,0,0));i.create_system=3;i.external_attr=0o100644<<16
            z.writestr(i,content,compress_type=zipfile.ZIP_STORED)
    data=out.read_bytes();inspect(archive_files(data));print(sha(data),out.name)


def build(old,new,out):
    files={k:(HERE/k).read_bytes() for k in ('Initialize-FieldPair.ps1','Start-Trial.ps1','README.md')}
    for k in ('LICENSE','NOTICE.md','docs/field-validation.md'):files[k]=(ROOT/k).read_bytes()
    for dest,src in [('tools/'+INSTALLER_NAME,'tools/field-pair25/assets/'+INSTALLER_NAME),('tools/field-sheet-tools-1.zip','docs/downloads/field-sheet-tools-1.zip'),('tools/tray-menu-field-1.zip','docs/downloads/tray-menu-field-1.zip'),('developers/checker-19.ps1','tools/night9-field-check.ps1'),('developers/field_observations.py','tools/field_observations.py')]:files[dest]=(ROOT/src).read_bytes()
    files['developers/pack_pair.py']=Path(__file__).read_bytes()
    for v,root in [(24,old),(25,new)]:
        for k in KINDS:
            f=name(v,k);need((root/f).stat().st_size<=12_000_000,'oversized package');files['packages/'+f]=(root/f).read_bytes()
        need(sha(files['packages/'+name(v,KINDS[0])])==PINS[v][1],'wrong input portable archive')
        with zipfile.ZipFile(io.BytesIO(files['packages/'+name(v,KINDS[0])])) as z:proof=z.read('docs/verification.json')
        files[f'evidence/verification-{v}.json']=proof;files[f'evidence/extraction-{v}.json']=(root/'portable-receipt.json').read_bytes();files[f'evidence/public-{v}.json']=(ROOT/f'docs/validation/portable-{v}.json').read_bytes()
        files[f'sheets/field-sheet-{v}.json']=(ROOT/f'docs/field-sheet-{v}.json').read_bytes();files[f'tools/Check-{v}.ps1']=checker(files['developers/checker-19.ps1'],v,proof)
    versions={str(v):validated(v,files) for v in PINS};files['kit-manifest.json']=jb(dict(format=FMT,versions=versions,files={k:sha(v) for k,v in sorted(files.items())}))
    files['SHA256SUMS.txt']=''.join(sha(v)+'  '+k+'\n' for k,v in sorted(files.items())).encode();publish(out,files)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);cmd=p.add_subparsers(dest='action',required=True)
    b=cmd.add_parser('build');b.add_argument('source24',type=Path);b.add_argument('source25',type=Path);b.add_argument('output',type=Path)
    for mode in ('verify','repack'):
        q=cmd.add_parser(mode);q.add_argument('kit',type=Path)
        if mode=='repack':q.add_argument('output',type=Path)
    a=p.parse_args()
    if a.action=='build':build(a.source24,a.source25,a.output)
    else:
        need(a.kit.stat().st_size<=40_000_000,'oversized field kit');raw=a.kit.read_bytes();files=archive_files(raw); inspect(files)
        if a.action=='verify':print('verified',sha(raw))
        else:publish(a.output,files);need(a.output.read_bytes()==raw,'input ZIP is not canonical')
