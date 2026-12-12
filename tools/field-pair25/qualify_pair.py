"""Run both hosts from fresh, distinct extractions of the reviewed field kit; save each raw receipt."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

from pack_pair import HERE, INSTALLER_NAME, KINDS, PINS, SIX, archive_files, flags, inspect, jb, name, need, sha
from host_invocation import shell_args


def tree(root):
    return {p.relative_to(root).as_posix(): (sha(p.read_bytes()), p.stat().st_mtime_ns, p.stat().st_ino)
            if p.is_file() else 'directory' for p in root.rglob('*')}


def run(args, root, label, *, okay=True, env=None):
    p = subprocess.run(list(map(str,args)), cwd=root, env=env, capture_output=True,
                       timeout=240, creationflags=subprocess.CREATE_NO_WINDOW)
    for ext, data in [('out',p.stdout),('err',p.stderr)]:
        with (root/f'{label}.{ext}').open('xb') as f: f.write(data)
    need((p.returncode == 0) is okay, f'{label}: unexpected exit {p.returncode}; see {root}')
    return p.stdout


def verify_report(path, edition, v):
    r = json.loads(path.read_bytes()); h = r['host_environment']; rows = r['offline_probes']
    need(h['powershell_edition'] == edition and h['process_64bit'] and
         (h['powershell_version'].startswith('5.1.') if edition == 'Desktop' else int(h['powershell_version'].split('.')[0])>=7), 'wrong host')
    need(r['status']=='LOCAL_OFFLINE_PASS' and r['package_preflight']['exe_sha256']==PINS[v][3] and
         r['package_preflight']['status']=='PASS' and all(r['isolated_environment'][k] is True for k in
         ('appdata_isolated','localappdata_isolated','temp_isolated','parent_environment_unchanged','sandbox_removed')), 'wrong binary, isolation or cleanup')
    need([x['argument'] for x in rows]==flags(v) and all(x['status']=='PASS' and x['exit_code']==0 and
         x['stopped'] and x['output_matched'] and not x['timed_out'] for x in rows), 'invalid probe or output')
    need(r['scope']['manual_device_checks']=='NOT_TESTED' and all(x['status']=='NOT_TESTED' for x in r['manual_device_observations']), 'CLI cannot claim field results')
    return dict(host=h, cli_passed=len(rows), exe_sha256=PINS[v][3], report_sha256=sha(path.read_bytes()))


def negative(shell, kit, trial, dest):
    checks = []
    checker = kit/'tools/Check-25.ps1'; init = kit/'Initialize-FieldPair.ps1'
    marker = dest/'existing.json'; marker.write_bytes(b'original')
    run(shell_args(shell, checker, trial/'25', marker), dest,'existing_output',okay=False)
    need(marker.read_bytes()==b'original','overwrote existing output'); checks.append('existing_report_preserved')
    run(shell_args(shell, init, trial), dest,'existing_trial',okay=False); checks.append('existing_trial_rejected')
    for what, expected in [('proof','verification_hash_mismatch'),('image','exe_sha256_mismatch')]:
        folder = dest/f'tampered-{what}'; (folder/'docs').mkdir(parents=True)
        for f in ('HarborDock.exe','docs/verification.json'): shutil.copyfile(trial/'25'/f,folder/f)
        file = folder/('HarborDock.exe' if what=='image' else 'docs/verification.json')
        with file.open('ab') as f: f.write(b' ')
        path = dest/f'rejected-{what}.json'
        run(shell_args(shell,checker,folder,path),dest,'modified_'+what,okay=False)
        r=json.loads(path.read_bytes());need(r['package_preflight']['failure_code']==expected and not r['offline_probes'], 'wrong rejection code')
        checks.append('tampered_'+what+'_rejected_before_cli')
        if what=='image':
            fake=dest/'modified trial';shutil.copytree(trial/'profile',fake/'profile');shutil.copytree(folder,fake/'25')
            run(shell_args(shell,kit/'Start-Trial.ps1',fake,25,'-VersionOnly'),dest,'modified_start',okay=False)
            checks.append('launcher_rejected_wrong_image')
    return checks


def install(shell, kit, dest):
    root = dest.parent/('installer '+Path(shell).stem); root.mkdir(); local=root/'local';local.mkdir()
    # Exercise the original full installer kit in its documented layout (separate from the portable trial).
    with zipfile.ZipFile(kit/'tools'/INSTALLER_NAME) as archive: archive.extractall(root/'installer')
    tool=root/'installer/tools/user-install/HarborDock-UserInstall.ps1'
    env={k:v for k,v in os.environ.items() if k.upper()!='PSMODULEPATH'};env['LOCALAPPDATA']=str(local)
    sentinel=local/'HarborDesk/config-sentinel'; sentinel.parent.mkdir(); sentinel.write_bytes(b'keep after uninstall')
    def cmd(action,label,*args):
        data=run(shell_args(shell,tool,action,*args),dest,'install_'+label,env=env)
        return json.loads(data)
    sequence=[]
    for v,action in [(24,'Install'),(25,'Upgrade')]:
        result=cmd(action,action,'-ZipPath',kit/'packages'/name(v,KINDS[0]),'-ExpectedSHA256',PINS[v][1]);version=f'0.6.0-preview.{v}'
        need(result['ActiveVersion']==version and cmd('Launch',f'version-{v}','-VersionOnly')['Version']=='HarborDesk Dock '+version, 'wrong installed version')
        sequence.append(v)
    need(cmd('Rollback','rollback')['ActiveVersion']=='0.6.0-preview.24' and cmd('Launch','rolled-back-version','-VersionOnly')['Version']=='HarborDesk Dock 0.6.0-preview.24','installed rollback failed')
    need(cmd('Uninstall','uninstall')['Removed'] is True and cmd('Status','after-uninstall')['InstalledVersions']==[] and
         not (local/'Programs/HarborDock').exists() and sentinel.read_bytes()==b'keep after uninstall','wrong removal scope')
    return dict(active_versions=[*sequence,24], uninstalled=True, outside_config_preserved=True)


def one(raw_zip, files, parent, edition, command):
    from native_trial import round_trip
    shell=shutil.which(command); need(shell,'missing '+command)
    out=parent/f'{edition} 现场 [24-25] &'; out.mkdir(); kit=out/'解压件 [A]'; trial=out/'试用 [B]'
    with zipfile.ZipFile(raw_zip) as outer: outer.extractall(kit)   # complete allowlist verified before either extraction
    need({k:sha((kit/k).read_bytes()) for k in files}=={k:sha(v) for k,v in files.items()},'outer extraction differs')
    original=tree(kit)
    run(shell_args(shell,kit/'Initialize-FieldPair.ps1',trial),out,'initialize')
    before={v:tree(trial/str(v)) for v in PINS}; reports={}
    for v in (25,24):
        with zipfile.ZipFile(kit/'packages'/name(v,KINDS[0])) as z:
            portable={p.filename:sha(z.read(p)) for p in z.infolist() if not p.is_dir()}
        need({p:data[0] for p,data in before[v].items() if data!='directory'}==portable,'inner extraction differs')
        records=(trial/f'field-sheet-{v}.json').read_bytes()
        need(sha(records)==PINS[v][4] and set(json.loads(records)['checks'])==set(SIX),'blank sheet mismatch')
        path=out/f'checks-{v}.json';run(shell_args(shell,kit/f'tools/Check-{v}.ps1',trial/str(v),path),out,f'cli-{v}')
        reports[str(v)]=verify_report(path,edition,v)
        ver=run(shell_args(shell,kit/'Start-Trial.ps1',trial,v,'-VersionOnly'),out,f'version-{v}')
        need(ver.decode('utf-8-sig').strip()==f'HarborDesk Dock 0.6.0-preview.{v}', 'version-only launch failed')
        print(edition,v,'verified',len(flags(v)),'CLI probes',flush=True)
    native=round_trip(shell,kit,trial)
    installer=install(shell,kit,out); rejected=negative(shell,kit,trial,out)
    need(tree(kit)==original and all(tree(trial/str(v))==before[v] and sha((trial/f'field-sheet-{v}.json').read_bytes())==PINS[v][4] for v in PINS),
         'extracted release, outer kit or blank record changed')
    return dict(versions=reports, portable_trial=native, user_install=installer, negative_checks=rejected,
                distinct_extraction=True, extracted_files_unchanged=True, hardware={k:'not_tested' for k in SIX})


def qualify(raw_zip, out):
    archive=raw_zip.resolve(strict=True);out=out.resolve();out.mkdir(exist_ok=False)
    raw=archive.read_bytes();files=archive_files(raw);inspect(files)
    for n in ('Initialize-FieldPair.ps1','Start-Trial.ps1','README.md'):
        need(files[n]==(HERE/n).read_bytes(),'not the reviewed '+n)
    need(files['developers/pack_pair.py']==(HERE/'pack_pair.py').read_bytes(),'packager differs from source')
    records={}
    for edition, shell in [('Desktop','powershell.exe'),('Core','pwsh.exe')]:
        records[edition]=one(archive,files,out,edition,shell)
        (out/f'{edition}.json').write_bytes(jb(records[edition]))
    script=out/'Core 现场 [24-25] &/解压件 [A]/developers/pack_pair.py'; repacked=out/'repacked.zip'
    run([sys.executable,'-B','-X','utf8',script,'repack',archive,repacked],out,'extracted-repack')
    need(repacked.read_bytes()==raw,'repacked bytes differ')
    result=dict(kit=archive.name,kit_sha256=sha(raw),kit_bytes=len(raw),members=len(files),repack_identical=True,
                scope='Win10_field_kit_qualification',hosts=records)
    (out/'qualification.json').write_bytes(jb(result));return result


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('kit',type=Path);p.add_argument('new_output',type=Path)
    a=p.parse_args();r=qualify(a.kit,a.new_output);print('paired qualification passed',r['kit_sha256'])
