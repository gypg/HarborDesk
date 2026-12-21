"""Offline receipt/snapshot for this independent development slice."""
import argparse
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import shutil
import zipfile

def sha(path):
    digest=hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda:stream.read(1024*1024),b''):
            digest.update(block)
    return digest.hexdigest()

def main(workspace,out):
    workspace=workspace.resolve(strict=True); out=out.resolve(strict=True)
    receipt=out/'development.json'
    if receipt.exists():
        raise FileExistsError(receipt)
    load=lambda path:json.loads(path.read_text(encoding='utf8'))
    native=load(out/'native-fixture-final/summary.json')
    probe=load(out/'readonly-probe-final.json')
    integration=load(out/'integration-source/export.json')
    assert native['passed'] is True and len(native['cases'])==10
    assert all(r['passed'] and r['job_empty'] and r['windows_empty'] for r in native['cases'].values())
    assert native['foreground_unchanged'] and native['binaries_unchanged'] and native['real_shell_writes']==0
    assert sha(out/'final-bin/desktop-icons-fixture.exe')==native['exe_sha256']
    assert probe['completed'] and probe['binary_unchanged'] and probe['real_shell_writes']==0
    assert probe['input_desktop_unchanged'] and probe['foreground_unchanged']
    assert sha(out/'final-bin/desktop-icons-manager.exe')==probe['exe_sha256']
    assert sha(workspace/'tools/desktop-icons-qa/smoke.py')==native['script_sha256']
    assert all(sha(workspace/name)==digest for name,digest in integration['source_before'].items())
    rust_log=(out/'tests-final.log').read_text(encoding='utf8')
    assert '25 passed; 0 failed' in rust_log and 'error:' not in rust_log
    python_log=(out/'python-tests-final.log').read_text(encoding='utf8')
    assert re.search(r'Ran 6 tests',python_log) and python_log.rstrip().endswith('OK')
    source=out/'source'
    source.mkdir(exist_ok=False)
    paths=[]
    for relative in ['crates/desktop-icon-visibility','tools/desktop-icons-qa']:
        for path in sorted((workspace/relative).rglob('*')):
            if not path.is_file() or any(part in {'target','__pycache__'} for part in path.parts):
                continue
            name=path.relative_to(workspace)
            destination=source/name
            destination.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(path,destination)
            assert sha(path)==sha(destination)
            paths.append(str(name).replace('\\','/'))
    archive=out/'desktop-icons-source.zip'
    with zipfile.ZipFile(archive,'x',zipfile.ZIP_DEFLATED) as stream:
        for name in paths:
            stream.write(source/name,name)
    artifacts={}
    for path in sorted(out.rglob('*')):
        if path.is_file() and 'target' not in path.relative_to(out).parts:
            artifacts[str(path.relative_to(out)).replace('\\','/')]=dict(sha256=sha(path),bytes=path.stat().st_size)
    result=dict(schema_version=1,completed_local=dt.datetime.now().astimezone().isoformat(),
                run_scope='development_regression',release_qualification=False,
                crate='harbor-desktop-icon-visibility',api=['run(profile: &Path) -> Result<(), String>','self_check() -> Result<(), String>'],
                native_class='HarborDesk.DesktopIcons.v1',control_ids={
                    'hide':0x5701,'show':0x5702,'restore':0x5703,'refresh':0x5704,'close':0x5705,'status':0x5706,'help':0x5707},
                unit_tests=dict(rust_passed=25,rust_total=25,python_passed=6,python_total=6),
                native_fixture=dict(passed=10,total=10,evidence_level=native['evidence_level'],
                                    binary_sha256=native['exe_sha256'],job_empty=True,windows_empty=True),
                real_desktop_probe=dict(completed=True,interface_available=probe['capability_available'],
                                        evidence_level=probe['evidence_level'],binary_sha256=probe['exe_sha256'],
                                        real_shell_writes=0,input_desktop_unchanged=True,foreground_unchanged=True),
                real_shell_mutation_recovery='pending_dedicated_test_account',
                native_api_limit='Shell has no atomic compare-and-set or full change revision; registry last-write is a conservative witness, not a complete external action log',
                references='references.json',integration_patch='integration-source/desktop-icons-cli.patch',
                integration_patch_build='not_run_mainline_integration_pending',live_integration_inputs_unchanged=True,
                original_failed_native_fixture='native-fixture-1/summary.json',source_files=paths,
                staged=False,committed=False,pushed=False,artifacts=artifacts)
    with receipt.open('x',encoding='utf8') as stream:
        json.dump(result,stream,ensure_ascii=False,indent=2)
        stream.write('\n')
    with (out/'SHA256SUMS.txt').open('x',encoding='utf8') as stream:
        for name,value in artifacts.items():
            stream.write(value['sha256']+'  '+name+'\n')
        stream.write(sha(receipt)+'  development.json\n')
    print(json.dumps(dict(receipt=str(receipt),receipt_sha256=sha(receipt),native_binary_sha256=probe['exe_sha256'],
                          fixture_binary_sha256=native['exe_sha256'],source_archive_sha256=sha(archive),source_files=len(paths)),ensure_ascii=False,indent=2))

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('workspace',type=Path); parser.add_argument('--out',required=True,type=Path)
    args=parser.parse_args(); main(args.workspace,args.out)
