"""Pack a local development trial, never an update-feed artifact; test actual extracted bytes on both hosts."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

import replay34 as r
sys.path.insert(0,str(r.HERE.parent/'field-pair25'))
from host_invocation import shell_args

V33='0.6.0-preview.33'
V34=r.VERSIONS[2]
OLD_SHA='ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1'
PS_COMMIT='733530fee4fecd3f0eff84ba17fa283a5dfddfb1'
DATA=('local','roaming','home','common','temp')


def sha(b):return hashlib.sha256(b).hexdigest()


def runner(h34,h33,current_version=V34):
    b=subprocess.check_output(['git','show',PS_COMMIT+':tools/field-pair25/Start-Trial.ps1'],cwd=r.ROOT).decode('utf-8-sig')
    def once(a,z):
        nonlocal b
        r.need(b.count(a)==1,'original trial launcher changed');b=b.replace(a,z)
    once("[Parameter(Mandatory,Position=0)][string]$TrialDirectory", "[Parameter(Position=0)][string]$TrialDirectory=$PSScriptRoot")
    once("[Parameter(Mandatory,Position=1)][ValidateSet('24','25')][string]$Version,[switch]$VersionOnly)",
         "[Parameter(Position=1)][ValidateSet('33','34')][string]$Version='34',[switch]$VersionOnly,[switch]$TaskbarCheck,[switch]$Taskbar)")
    once("'24'='c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1';'25'='f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773'",f"'33'='{h33}';'34'='{h34}'")
    once("$dirs=@{", "$identity=@{'33'='HarborDesk Dock "+V33+"';'34'='HarborDesk Dock "+current_version+"'}[$Version]\n"
         "if (([int]$VersionOnly.IsPresent + [int]$TaskbarCheck.IsPresent + [int]$Taskbar.IsPresent) -gt 1) {throw 'conflicting_modes'}\n"
         "if (($TaskbarCheck -or $Taskbar) -and $Version -ne '34') {throw 'no_taskbar_entry_in_33'}\n$dirs=@{")
    once("if ($VersionOnly) { $info.Arguments='--version';", "if ($VersionOnly -or $TaskbarCheck) { $info.Arguments=if($TaskbarCheck){'--taskbar-check'}else{'--version'};")
    once("else { $info.Arguments='--windowed' }", "elseif($Taskbar) { $info.Arguments='--taskbar' } else { $info.Arguments='--windowed' }")
    once('if($VersionOnly) {', 'if($VersionOnly -or $TaskbarCheck) {')
    once('if($stdout.GetAwaiter().GetResult().Trim() -cne "HarborDesk Dock 0.6.0-preview.$Version")',
         "$expected=if($TaskbarCheck){'"+r.MESSAGE+"'}else{$identity}\n            if($stdout.GetAwaiter().GetResult().Trim() -cne $expected)")
    once('Write-Output "HarborDesk Dock 0.6.0-preview.$Version"','Write-Output $expected')
    return b.replace('\r\n','\n').replace('\n','\r\n').encode('utf-8-sig')


def command(args):
    # The working directory can contain [] and &. Keep its bytes out of both shells' command strings.
    return ('@echo off\r\nsetlocal DisableDelayedExpansion\r\nset "HARBOR_TRIAL_START=%~dp0Start-Trial.ps1"\r\n'
            'powershell.exe -NoLogo -NoProfile -Command "& ([Management.Automation.WildcardPattern]::Escape($env:HARBOR_TRIAL_START)) '
            '-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START)) '+args+'"\r\nexit /b %ERRORLEVEL%\r\n').encode('ascii')


def contents(current,old,newsha,oldsha=OLD_SHA):
    load=lambda p:json.loads(p.read_bytes())
    cur=load(current/'build.json');prev=load(old/'verified.json')
    a=(current/'HarborDock.exe').read_bytes();b=(old/'HarborDock.exe').read_bytes()
    r.need(sha(a)==newsha==cur['exe_sha256'] and sha(b)==oldsha==prev['exe_sha256'], 'build/exe mismatch')
    r.need((cur['files'],cur['tree'])==r.TREES[2] and cur['version']==V34 and cur['hidden_isolated_roundtrip']
           and prev['source_tree']==r.prev.PUBLIC_NEW[1] and prev['version']=='HarborDesk Dock '+V33, 'wrong version or source')
    notes=('HarborDock · 本机开发试用（Windows x64）\n\n解压整个目录，保留 profile 子目录。\n'
           'Start-34.cmd：打开新版 Dock，选择「面板 → 任务栏」。Taskbar-34.cmd：直接打开同一个面板。\n'
           '关掉面板和 Dock 后双击 Rollback-33.cmd，可用同一试用配置打开旧版；再开 Start-34.cmd 即可返回。\n'
           'Check-34.cmd：运行隔离事务自检，不打开窗口。试用配置仅保存在解压目录/profile 内。\n'
           '这一对是菜单接入开发版。任务栏为只读，临时自动隐藏与恢复在隔离后端自检。日常候选仍为 .25。\n')
    return members(a,b,newsha,oldsha,notes,V34)


def members(a,b,newsha,oldsha,notes,current_version,evidence=None):
    m={'34/HarborDock.exe':a,'33/HarborDock.exe':b,'Start-Trial.ps1':runner(newsha,oldsha,current_version),
       'Start-34.cmd':command("-Version '34'"),'Rollback-33.cmd':command("-Version '33'"),
       'Taskbar-34.cmd':command("-Version '34' -Taskbar"),'Check-34.cmd':command("-Version '34' -TaskbarCheck"),
       'README.txt':notes.encode('utf-8-sig'),**{f'profile/{n}/.keep':b'' for n in DATA}}
    if evidence is not None:m['evidence.json']=json.dumps(evidence,ensure_ascii=False,indent=2).encode('utf8')+b'\n'
    m['SHA256SUMS']=''.join(f'{sha(data)}  {name}\n' for name,data in sorted(m.items())).encode('utf8')
    return m


def pack(current,old,out,newsha,oldsha=OLD_SHA):
    m=contents(current,old,newsha,oldsha)
    write_zip(m,out)
    return m


def write_zip(m,out):
    with zipfile.ZipFile(out,'x') as z:
        for name,blob in sorted(m.items()):
            i=zipfile.ZipInfo(name,(2020,1,1,0,0,0));i.create_system=3;i.external_attr=0o100644<<16
            z.writestr(i,blob,compress_type=zipfile.ZIP_DEFLATED,compresslevel=6)


def verify(zpath,m,out,current_version=V34):
    out=r.prev.archive.new_output(out,r.ROOT);rows=[]
    # Explicitly keep all host commands non-interactive: the native HWND sequence has its own receipt.
    for tag,exe in [('WindowsPowerShell51','powershell.exe'),('pwsh','pwsh.exe')]:
        host=shutil.which(exe);r.need(host,'missing '+exe);root=out/('真实解压 [33-34] & '+tag);root.mkdir()
        with zipfile.ZipFile(zpath) as z:
            r.need(sorted(z.namelist())==sorted(m),'unexpected package entries')
            for i in z.infolist():
                r.need(i.file_size==len(m[i.filename]),'different package size')
                target=Path(z.extract(i,root))
                r.need(target==root/i.filename and target.read_bytes()==m[i.filename],'different extracted package bytes')
        script=root/'Start-Trial.ps1';seen=[]
        for version,flag,expected in [('34','-VersionOnly','HarborDesk Dock '+current_version),('34','-TaskbarCheck',r.MESSAGE),
                                      ('33','-VersionOnly','HarborDesk Dock '+V33),('34','-VersionOnly','HarborDesk Dock '+current_version)]:
            # Use the proven literal path invocation; the PS5 fallback quotes non-switch strings.
            cmd=shell_args(host,script,root,version,'-VersionOnly')
            if flag!='-VersionOnly':cmd[-1]=cmd[-1].replace('-VersionOnly',flag)
            cp=subprocess.run(cmd,capture_output=True,timeout=35,creationflags=subprocess.CREATE_NO_WINDOW)
            r.need(cp.returncode==0 and cp.stdout.decode('ascii').strip()==expected,tag+' '+flag+' failed: '+cp.stderr.decode(errors='replace')[-800:]);seen.append(expected)
        wrapper=subprocess.run(['cmd.exe','/d','/c','Check-34.cmd'],cwd=root,capture_output=True,timeout=35,creationflags=subprocess.CREATE_NO_WINDOW)
        r.need(wrapper.returncode==0 and wrapper.stdout.decode('ascii').strip()==r.MESSAGE,'packaged CMD could not invoke PowerShell: '+wrapper.stderr.decode(errors='replace')[-500:])
        # Reject a changed executable before it starts, and leave both original EXEs alone.
        tmp=root/'34/HarborDock.exe';original=m['34/HarborDock.exe'];tmp.write_bytes(b'not the registered executable')
        try:
            cp=subprocess.run(shell_args(host,script,root,'34','-VersionOnly'),capture_output=True,timeout=20,creationflags=subprocess.CREATE_NO_WINDOW)
            r.need(cp.returncode!=0 and b'unexpected_trial_executable' in cp.stderr,'modified executable accepted or wrong rejection')
            bad_cmd=subprocess.run(['cmd.exe','/d','/c','Check-34.cmd'],cwd=root,capture_output=True,timeout=20,creationflags=subprocess.CREATE_NO_WINDOW)
            r.need(bad_cmd.returncode!=0 and b'unexpected_trial_executable' in bad_cmd.stderr,'CMD did not propagate rejection')
        finally:tmp.write_bytes(original)
        r.need({p.relative_to(root).as_posix():p.read_bytes() for p in root.rglob('*') if p.is_file()}==m,'trial left changed package files')
        version=subprocess.check_output([host,'-NoLogo','-NoProfile','-Command','$PSVersionTable.PSVersion.ToString()'],timeout=15).decode('ascii').strip()
        r.need(version.startswith('5.1.') if tag=='WindowsPowerShell51' else int(version.split('.')[0])>=7,'unexpected host')
        rows.append(dict(host=tag,version=version,identity_and_isolated_checks=seen,cmd_launcher_check=True,tampered_copy_refused=True,cmd_propagates_rejection=True,all_member_bytes_preserved=True))
    proof=dict(scope='local_development_extracted_trial',release_qualification=False,zip_sha256=sha(zpath.read_bytes()),members=len(m),bytes=zpath.stat().st_size,
               current_sha256=sha(m['34/HarborDock.exe']),previous_sha256=sha(m['33/HarborDock.exe']),hosts=rows)
    r.prev.archive.json_new(out/'verified.json',proof);print('PASS two extracted trials;',proof['zip_sha256'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('build34','build33','new_zip','new_check'):p.add_argument(n,type=Path)
    p.add_argument('--sha34',required=True);p.add_argument('--sha33',default=OLD_SHA)
    a=p.parse_args();m=pack(a.build34,a.build33,a.new_zip,a.sha34,a.sha33);verify(a.new_zip,m,a.new_check)
