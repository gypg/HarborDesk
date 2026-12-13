"""Exact paired archives and real PowerShell/CMD verification on owned Jobs."""
import argparse
import config as cfg
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import traceback
import zipfile
from config import *

def bind_inputs(product,old):
    context=cfg.verify_inputs(product,old)
    globals().update(cfg.apply_binding(context))
    return context

def runner():
    text=(HERE/'Start-Trial.template.ps1').read_text('utf8')
    values=dict(OLD_SHA=OLD_SHA,NEW_SHA=NEW_SHA,INSTALLER_SHA=INSTALLER_SHA,OLD_INSTALLER_SHA=OLD_INSTALLER_SHA,
        BASE_VERSION=BASE_VERSION,VERSION_TEXT=VERSION_TEXT,SETTINGS_PRODUCT=SETTINGS_PRODUCT,
        SETTINGS_CASES="','".join(SETTINGS_CASES),HASH_ROWS=str(TRIAL_MEMBERS-1),
        AUXILIARY_BINDINGS=';'.join("'"+n+"'='"+digest(b)+"'" for n,b in sorted(AUXILIARY_MEMBERS.items())),
        **{re.sub(r'(?<!^)(?=[A-Z])','_',k).upper():v for k,v in CHECKS.items()})
    for key,value in values.items():
        need('@'+key+'@' in text,'missing_template_anchor:'+key)
        text=text.replace('@'+key+'@',value)
    need(not re.search(r'@[A-Z_]+@',text),'unbound_template')
    return text.replace('\r\n','\n').replace('\n','\r\n').encode('utf-8-sig')

def command(name,mode):
    version='49' if name.endswith('-49.cmd') else '50'
    args="-Version '"+version+"'"+(' -'+mode if mode else '')
    if mode=='Organizer':args+=' -CollectionsDirectory $env:HARBOR_TRIAL_COLLECTIONS_DIRECTORY'
    return ('@echo off\r\nsetlocal DisableDelayedExpansion\r\n'
        'set "HARBOR_TRIAL_START=%~dp0Start-Trial.ps1"\r\n'
        'powershell.exe -NoLogo -NoProfile -NonInteractive -Command "& ([Management.Automation.WildcardPattern]::Escape($env:HARBOR_TRIAL_START)) '
        '-TrialDirectory ([IO.Path]::GetDirectoryName($env:HARBOR_TRIAL_START)) '+args+'"\r\n'
        'exit /b %ERRORLEVEL%\r\n').encode('ascii')

def members(product,old):
    proof=bind_inputs(product,old)
    evidence=dict(version=VERSION_TEXT,rollback_version=BASE_VERSION,source_files=SOURCE_FILES,
        source_tree=SOURCE_TREE,current_sha256=NEW_SHA,rollback_sha256=OLD_SHA,installer_sha256=INSTALLER_SHA,
        rollback_installer_sha256=OLD_INSTALLER_SHA,
        product_verified_sha256=sha(product/'verified.json'),workspace=proof['current']['stages']['workspace'],
        doctests=proof['current']['stages']['doctests'],pending_qualifications=proof['pending_qualifications'],
        functional_parity_remaining=proof['functional_parity_remaining'],release_qualification=False,
        profile_path_modes=dict(Clock='Windows extended absolute path',ClockCheck='Windows extended absolute path',
                               other_modes='ordinary absolute path required by preferences validation'),
        ordinary_long_profile_clock_WM_CLOSE='G1 current50 202-character profile, original WM_CLOSE/10s passed; old49 boundary retained')
    notes=('HarborDock .50 / .49 第1组配对试用包\r\n\r\n'
        '完整解压后 Start-50.cmd 打开 Dock，Rollback-49.cmd 返回 .49；关闭窗口后切换。\r\n'
        'Settings-50.cmd 打开统一设置；Updates-50.cmd 打开更新面板。\r\n'
        '49 与 50 子目录各自携带同批安装助手，须与对应 HarborDock.exe 保持同目录。\r\n'
        'Music-50.cmd 打开本地队列；MusicOnline-50.cmd 使用绝对路径打开在线面板。\r\n'
        'media-provider.json 的默认域名未配置，搜索播放需填写实际网关后重新生成并核验 SHA256SUMS。\r\n'
        '49 与50子目录均携带图标/任务栏守护助手与taskbar-core/2026.1完整载荷。每个启动器先验证四个主程序/安装器、80项两版辅助资产和完整 SHA256SUMS，再执行所选入口。\r\n'
        '全部用户数据保存在本包 profile；已有配置与相邻文件保留。\r\n'
        '当前50 Clock入口使用普通绝对profile；49回退继续使用已合格的扩展拼写。\r\n'
        '真实外部平台、物理设备及原现场资格继续按 P1–P7 台账单独记录。\r\n')
    files={'50/HarborDock.exe':(product/'HarborDock.exe').read_bytes(),
        '49/HarborDock.exe':old.read_bytes(),
        '50/harbor-update-installer.exe':(product/'harbor-update-installer.exe').read_bytes(),
        '49/harbor-update-installer.exe':(old.parent/'harbor-update-installer.exe').read_bytes(),
        'media-provider.json':(json.dumps(dict(version=1,provider='netease-gateway',gateway_url='https://unconfigured.invalid',media_hosts=['unconfigured.invalid'],allow_loopback_http=False,cookie_env=None,timeout_ms=3000,max_media_bytes=1048576),indent=2)+'\n').encode(),
        'Start-Trial.ps1':runner(),'README.txt':notes.encode('utf-8-sig'),
        'evidence.json':(json.dumps(evidence,ensure_ascii=False,indent=2)+'\n').encode(),
        **{'profile/'+name+'/.keep':b'' for name in ('local','roaming','home','common','temp')},
        **{name:command(name,mode) for name,mode in COMMANDS.items()}}
    files.update(AUXILIARY_MEMBERS)
    files['SHA256SUMS']=''.join(f'{digest(data)}  {name}\n' for name,data in sorted(files.items())).encode()
    need(len(files)==TRIAL_MEMBERS,'trial_member_count')
    return files

def write_zip(files,destination,level=6):
    with zipfile.ZipFile(destination,'x') as archive:
        for name,data in sorted(files.items()):
            item=zipfile.ZipInfo(name,(2026,12,13,0,0,0));item.create_system=3;item.external_attr=0o100644<<16
            archive.writestr(item,data,compress_type=zipfile.ZIP_DEFLATED,compresslevel=level)
    with zipfile.ZipFile(destination) as archive:
        need(archive.testzip() is None and len(archive.namelist())==len(files)
             and {n:digest(archive.read(n)) for n in archive.namelist()}=={n:digest(b) for n,b in files.items()},
             'zip_byte_readback_failed')

def extract(archive,root,expected):
    root.mkdir(parents=True,exist_ok=False)
    with zipfile.ZipFile(archive) as z:
        entries=z.infolist()
        need(len(entries)==len({i.filename.casefold() for i in entries})==len(expected)
             and set(z.namelist())==set(expected),'zip_exact_members_failed')
        for item in entries:
            path=PurePosixPath(item.filename)
            need(not path.is_absolute() and '..' not in path.parts and path.as_posix()==item.filename
                and ':' not in item.filename and '\\' not in item.filename
                and stat.S_ISREG(item.external_attr>>16),'zip_path_failed')
            raw=z.read(item);need(raw==expected[item.filename],'zip_member_bytes_failed')
            target=root/item.filename;target.parent.mkdir(parents=True,exist_ok=True)
            with target.open('xb') as stream:stream.write(raw)

def source_archive(product,destination):
    files=inventory(product/'source')
    need(len(files)==SOURCE_FILES and tree_digest(files)==SOURCE_TREE,'source_identity_failed')
    write_zip({'HarborDesk/'+name:(product/'source'/name).read_bytes() for name in files},destination,9)
    need(inventory(product/'source')==files,'frozen_source_changed')
    return dict(passed=True,files=SOURCE_FILES,tree=SOURCE_TREE,zip_sha256=sha(destination),
                zip_bytes=destination.stat().st_size,source_preserved=True)

def preserved_members(root,expected,gui=False):
    files=inventory(root)
    need(all(files.get(n)==digest(b) for n,b in expected.items()),'packaged_bytes_changed')
    extras=files.keys()-expected.keys()
    need(all(n.startswith('profile/') for n in extras),'unexpected_neighbor_write')
    return len(extras)

def validate_music_output(output):
    lines=output.splitlines()
    need(len(lines)==3 and lines[0]=='music-panel .23 native: backend position_ms, LRC cache, pause/resume, keyboard, missing/bad LRC, 64-row scroll anchor, source change, read-only files and close PASS'
         and lines[2]==CHECKS['MusicCheck'],'music_native_output_mismatch')
    match=re.fullmatch(r'synthetic PCM position_ms: ready=(\d+), playing=(\d+), paused=(\d+), held=(\d+), resumed=(\d+), stopped=(\d+), closed=None',lines[1])
    need(match,'music_position_protocol_mismatch')
    ready,playing,paused,held,resumed,stopped=map(int,match.groups())
    need(playing>=ready+50 and abs(held-paused)<=80 and resumed>held and stopped<=100,'music_position_assertion_failed')
    return True

def ps_args(script,root,version,mode):
    need(version in ('49','50') and mode in ('VersionOnly','HelperCheck',*CHECKS,*OPEN_MODES,''),'unregistered_call')
    return ['-NoLogo','-NoProfile','-NonInteractive','-File',str(script),'-TrialDirectory',str(root),
            '-Version',version,*(['-'+mode] if mode else [])]

def cmd_args(name):
    need(name in COMMANDS,'unregistered_cmd')
    return ['-NoLogo','-NoProfile','-NonInteractive','-Command',
        'Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; & $env:ComSpec /d /c '+name+'; exit $LASTEXITCODE']

def isolate_host_cache(run):
    cache=run.profile/'ps-cache/ModuleAnalysisCache';cache.parent.mkdir(exist_ok=False)
    run.env['PSModuleAnalysisCachePath']=str(cache)
    run.receipt['powershell_module_analysis_cache']=str(cache)

def verify(archive,expected,out):
    from owned_controls import Run
    out.mkdir(exist_ok=False)
    raw=dict(schema=1,kind='preview50_extracted_trial_dual_host',passed=False,hosts=[],
        zip_sha256=sha(archive),zip_bytes=archive.stat().st_size,members=len(expected),
        current_sha256=NEW_SHA,previous_sha256=OLD_SHA,installer_sha256=INSTALLER_SHA)
    try:
        for tag,binary in (('WindowsPowerShell51','powershell.exe'),('PowerShell7','pwsh.exe')):
            host=shutil.which(binary);need(host,'missing_host:'+binary)
            root=out.parent/('中[50]&'+('w' if tag=='WindowsPowerShell51' else 'p'))
            row_path_mode='ordinary absolute profile except explicit clock extended paths; short unique release QA root'
            extract(archive,root,expected)
            sentinel=root/'profile/home/user.keep';sentinel.write_bytes(b'owned release sentinel\0\xff')
            sentinel_sha=sha(sentinel)
            row=dict(host=tag,host_image=host,extraction_root=str(root),fixture_root_length=len(str(root)),
                profile_path_mode=row_path_mode,checks=[],cmd_checks=[],tamper_rejections=[],native={})
            raw['hosts'].append(row)
            try:
                with Run(out/(tag+'-job'),out/(tag+'-observer'),row['native'],hard_seconds=3600) as run:
                    isolate_host_cache(run);run.env['HARBOR_TRIAL_QA_DIRECTORY']=str(root)
                    script=root/'Start-Trial.ps1'
                    version_output=run.capture(host,['-NoLogo','-NoProfile','-NonInteractive','-Command',
                        '$PSVersionTable.PSVersion.ToString()'])
                    row['actual_host_version']=version_output[0]
                    need(not version_output[1] and version_output[0].startswith('5.1.' if tag=='WindowsPowerShell51' else '7.'),
                         'actual_host_version_failed')
                    for version,want_version in (('49',BASE_VERSION),('50',VERSION_TEXT)):
                        for mode,want in (('VersionOnly',want_version),*CHECKS.items()):
                            observed=run.capture(host,ps_args(script,root,version,mode),timeout=560)
                            need(observed==[want,''],'host_check_failed:'+tag+'/'+version+'/'+mode+':'+repr(observed))
                            row['checks'].append(dict(version=version,mode=mode,actual=observed[0]))
                            print(tag+' '+version+' '+mode+' PASS',flush=True)
                    helper='PASS pinned harbor-update-installer usage and natural exit 1'
                    for version in ('49','50'):
                        need(run.capture(host,ps_args(script,root,version,'HelperCheck'))==[helper,''],'host_helper_failed')
                        row['checks'].append(dict(version=version,mode='HelperCheck',actual=helper))
                    for name,mode in COMMANDS.items():
                        if mode not in (*CHECKS,'VersionOnly','HelperCheck'):continue
                        want=helper if mode=='HelperCheck' else (BASE_VERSION if name=='Version-49.cmd' else VERSION_TEXT) if mode=='VersionOnly' else CHECKS[mode]
                        output=run.capture(host,cmd_args(name),timeout=560)
                        need(output==[want,''],'cmd_check_failed:'+name+':'+repr(output))
                        row['cmd_checks'].append(name)
                        print(tag+' CMD '+name+' PASS',flush=True)
                    for member in ('49/HarborDock.exe','50/HarborDock.exe','50/harbor-update-installer.exe','49/harbor-update-installer.exe'):
                        target=root/member;target.write_bytes(b'changed owned extracted executable\n')
                        marker='unexpected_trial_installer' if member.endswith('installer.exe') else 'unexpected_trial_executable'
                        try:
                            for version in ('49','50'):
                                for mode in ('VersionOnly','HelperCheck',*CHECKS,*OPEN_MODES,''):
                                    output=run.capture(host,ps_args(script,root,version,mode),expected=None,timeout=40)
                                    need(marker in output[1],'host_tamper_accepted:'+member+'/'+mode)
                                    row['tamper_rejections'].append(dict(member=member,route='host',version=version,mode=mode))
                            for name in COMMANDS:
                                output=run.capture(host,cmd_args(name),expected=None,timeout=40)
                                need(marker in output[1],'cmd_tamper_accepted:'+member+'/'+name)
                                row['tamper_rejections'].append(dict(member=member,route='cmd',cmd=name))
                        finally:target.write_bytes(expected[member])

                    row['auxiliary_tamper_rejections']=[]
                    for member in sorted(AUXILIARY_MEMBERS):
                        target=root/member;target.write_bytes(b'changed owned auxiliary49\n')
                        try:
                            output=run.capture(host,ps_args(script,root,'50','VersionOnly'),expected=None,timeout=40)
                            need('unexpected_trial_auxiliary' in output[1],'auxiliary_tamper_accepted:'+member)
                            row['auxiliary_tamper_rejections'].append(member)
                        finally:target.write_bytes(expected[member])
                    need(sha(sentinel)==sentinel_sha,'user_sentinel_changed')
                    run.finish()
                need(clean(row['native']),'host_cleanup_failed')
                row.update(passed=True,extra_owned_files=preserved_members(root,expected))
            finally:write_json(out/(tag+'-native.json'),row['native'])
        raw['passed']=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',raw)
    print(json.dumps({k:v for k,v in raw.items() if k!='hosts'},ensure_ascii=False),flush=True)
    return raw['passed']

def main(product,old,downloads,out,verify_only=False):
    bind_inputs(product,old);out=owned_output(out);out.mkdir(exist_ok=False)
    expected=members(product,old)
    if not verify_only:
        need(downloads.is_dir(),'downloads_parent_missing')
        source=source_archive(product,downloads/SOURCE_NAME);write_json(out/'source-archive.json',source)
        write_zip(expected,downloads/TRIAL_NAME)
    return verify(downloads/TRIAL_NAME,expected,out/'extracted')

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('product','old47','downloads','out'):p.add_argument(n,type=Path)
    p.add_argument('--verify-only',action='store_true');p.add_argument('--batch',type=Path,required=True);a=p.parse_args();require_release(a.batch)
    raise SystemExit(0 if main(a.product.resolve(strict=True),a.old47.resolve(strict=True),
        a.downloads.resolve(strict=True),a.out.resolve(),a.verify_only) else 1)
