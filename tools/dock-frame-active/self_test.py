"""保存契约自测；给出构建目录时，另测真实父子 Job 的硬超时回收。"""
from __future__ import annotations
import argparse
import io
import json
import tempfile
from pathlib import Path
import unittest
from source_utils import regular, write

HERE=Path(__file__).resolve().parent


def self_test(output, build=None, observer_build=None):
    output=regular(output)
    output.mkdir(parents=True,exist_ok=False)
    (output/'temp').mkdir()
    tempfile.tempdir=str(output/'temp')
    suite=unittest.TestSuite(unittest.defaultTestLoader.discover(str(HERE),pattern=name)
                             for name in ('test_correlation.py','test_evidence.py','test_timing.py'))
    log=io.StringIO()
    result=unittest.TextTestRunner(stream=log,verbosity=2).run(suite)
    with (output/'contracts.log').open('x',encoding='utf-8',newline='\n') as f:
        f.write(log.getvalue())
    report=dict(schema=1,contract_tests=result.testsRun,contract_failures=len(result.failures),
                contract_errors=len(result.errors),contract_passed=result.wasSuccessful())
    if build is not None:
        from run import run
        from process_api import Api,bind
        from ctypes import wintypes as w
        probe=output/'watchdog'
        code=run(build,observer_build,probe,timeout=2)
        custody=json.loads((probe/'custody.json').read_bytes())
        bindings=[]
        for line in (probe/'observer.jsonl').read_text(encoding='utf-8').splitlines():
            try: row=json.loads(line)
            except json.JSONDecodeError: continue
            if row.get('kind')=='binding':bindings.append(row)
        api=Api()
        window_gone=bool(bindings) and all(not bind(api.u,'IsWindow',w.BOOL,w.HWND)(r['hwnd']) for r in bindings)
        passed=(code==1 and custody.get('timed_out') is True and custody.get('watchdog_terminated_owned_job') is True
                and custody.get('max_owned_job_active_processes',0)>=2 and custody.get('outer_job_active_processes')==0
                and custody.get('observer_exit_wait_completed') is True
                and custody.get('input_desktop_and_foreground_unchanged') is True
                and custody.get('executables_unchanged') is True and window_gone)
        report['watchdog']=dict(passed=passed,timeout_seconds=2,normal_correlation_run=False,
                                max_owned_job_active_processes=custody.get('max_owned_job_active_processes'),
                                outer_job_active_processes=custody.get('outer_job_active_processes'),
                                observed_owned_windows_destroyed=window_gone,
                                input_desktop_and_foreground_unchanged=custody.get('input_desktop_and_foreground_unchanged'))
    report['passed']=report['contract_passed'] and report.get('watchdog',{}).get('passed',True)
    write(output/'self-test.json',report)
    print(json.dumps(report,ensure_ascii=False))
    return 0 if report['passed'] else 1


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output-dir',required=True,type=Path)
    p.add_argument('--build-dir',type=Path)
    p.add_argument('--observer-build-dir',type=Path)
    a=p.parse_args()
    if bool(a.build_dir)!=bool(a.observer_build_dir):p.error('两个构建目录必须一起提供')
    raise SystemExit(self_test(a.output_dir,a.build_dir,a.observer_build_dir))
