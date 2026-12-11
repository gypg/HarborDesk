"""Verify the downloadable ZIP, both qualification reports and every source byte without executing the tool."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import urllib.request
import zipfile

ROOT=Path(__file__).resolve().parents[1]
ZIP='docs/downloads/tray-menu-field-1.zip'
DETAIL='docs/validation/tray-menu-field-1-hosts.json'
PROOF='docs/validation/tray-menu-field-1.json'
FILES={'README.md','Observe-TrayMenu.ps1','Confirm-TrayMenu.ps1','Common.ps1','TrayMenuObserver.cs',
       'qa/Run-Checks.ps1','qa/ContractTests.cs','qa/NativeFixture.cs','qa/Expand-ForQA.ps1',
       'qa/run_regression.py','qa/test_package.py','qa/Wait-Fixture.ps1'}


def need(value,why):
    if not value: raise ValueError(why)


def verify(get):
    proof, detail=(json.loads(get(name)) for name in (PROOF,DETAIL)); raw=get(ZIP)
    sha=hashlib.sha256(raw).hexdigest()
    need(proof['zip_sha256']==detail['zip_sha256']==sha and proof['source_file_count']==len(FILES)
         and proof['source_files_match_tested_archive'] is True and proof['packaging_unit_tests_passed']==7,
         'ZIP digest or inventory differs from qualification')
    for r in (proof,detail):
        need(r['result']=='qa_pass' and r['windows_build']==19045 and r['physical_desktop_activated'] is False
             and r['field_status']==r['third_party_field']=='not_tested' and set(r['hosts'])=={'winps51','pwsh'},
             'wrong qualification scope')
    for host,prefix in (('winps51','5.1.'),('pwsh','7.')):
        d=detail['hosts'][host];p=proof['hosts'][host]
        need(d['host_version']==p['version'] and d['host_version'].startswith(prefix) and d['qa_pass'] is True
             and len(d['cases'])==len({r['case'] for r in d['cases']})==p['cases_passed']==26 and
             all(r['qa_pass'] is True for r in d['cases']) and p['input_bytes_and_mtime_preserved'] is True
             and d['input_bytes_and_mtime_preserved'] is True and d['field_status']=='not_tested','incomplete host suite')
        native=next(r for r in d['cases'] if r['case']=='private_native_fixture')
        need(native['exit_code']==0 and native['contract_count']==p['contract_assertions_passed']==39
             and native['cleanup']['remaining_windows']==p['remaining_fixture_windows']==0
             and native['cleanup']['private_desktop_closed'] is True and p['private_desktop_closed'] is True
             and native['cleanup']['own_qa_process_exited'] is True, 'native assertions or cleanup differ')
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        prefix='tray-menu-field/'
        need(len(z.namelist())==1+len(FILES) and set(z.namelist())=={prefix+n for n in FILES|{'manifest.json'}}
             and z.testzip() is None,'unexpected ZIP member or CRC')
        m=json.loads(z.read(prefix+'manifest.json'));need(set(m['files'])==FILES,'wrong manifest')
        for name in sorted(FILES):
            data=z.read(prefix+name)
            need(data==get('tools/tray-menu-field/'+name) and hashlib.sha256(data).hexdigest()==m['files'][name],
                 'source differs: '+name)
    return dict(zip_sha256=sha,zip_bytes=len(raw),source_files=len(FILES),
                host_cases={k:v['cases_passed'] for k,v in proof['hosts'].items()},third_party_field='not_tested')


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--public-commit');a=p.parse_args()
    if a.public_commit:
        need(re.fullmatch('[a-f0-9]{40}',a.public_commit),'full public commit required')
        def get(name):
            u='https://raw.githubusercontent.com/gypg/HarborDesk/'+a.public_commit+'/'+name
            with urllib.request.urlopen(u,timeout=20) as r:
                need(r.status==200 and r.geturl()==u,'unexpected public response');return r.read(2_000_000)
    else:
        def get(name):return (ROOT/name).read_bytes()
    print(json.dumps(dict(public_commit=a.public_commit,**verify(get))))
