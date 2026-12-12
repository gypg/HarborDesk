"""五组43→44→43→44：实际Dock菜单、账号19控件、DPAPI保护与关闭。"""
import argparse
import json
from pathlib import Path
import time
import traceback

from config import CLASS,BASE_VERSION,VERSION_TEXT,NEW_SHA,OLD_SHA,product_identity,sha,write_json,need
from storage_fixture import SCENARIOS,seed,new_state,fingerprint,account_root,session
from owned_controls import Run,s,account_observe,close_system


def visit(run,exe,version,profile,kind,second):
    process,dock=run.dock(exe)
    _,menu=run.menu(dock)
    for ident,label in ((153,'时钟与倒计时'),(154,'日历'),(169,'统一设置'),(177,'图标收纳 · 指定目录')):
        need([r for r in menu if r['id']==ident]==[dict(id=ident,label=label,disabled=False)],'累计菜单改变')
    account=[r for r in menu if r['id']==178]
    need(account==([dict(id=178,label='账号与在线服务',disabled=False)] if version==44 else []),
         '账号菜单代际不符')
    row=dict(version=version,second_visit=second,dock_menu=menu)
    if version==44:
        chosen=run.choose(dock,178)
        hwnd=run.window(CLASS,timeout=30)
        adopted=run.adopt(hwnd,exe,process.pid,'--account')
        run.wait_idle(adopted['pid'])
        row.update(menu_selection=chosen,process=adopted['pid'],account=account_observe(run,hwnd,profile,kind))
        if kind=='empty':
            for identifier in (102,103):
                run.message(hwnd,0x111,identifier)
            from owned_controls import until
            until(lambda: (account_root(profile)/'session.dpapi').is_file()
                  and session(profile)['credentials'] is None,'取消/退出未写无凭据会话',10)
            row['explicit_owned_cancel_logout']=[102,103]
        close_system(run,hwnd) if second else run.close(hwnd)
        need(s.IS_WINDOW(dock) and s.wait(process.hProcess,0)==258,'关闭账号误关Dock')
        row['account_close_route']='system_close' if second else 'wm_close'
    close_system(run,dock) if second else run.close(dock)
    return row


def execute(product,old,out):
    product_identity(product,old)
    out.mkdir(exist_ok=False)
    started=time.monotonic()
    raw=dict(schema=1,passed=False,identity={},scenarios=[])
    try:
        with Run(out/'identity',out/'identity-profile',raw['identity']) as run:
            for exe,want in ((old,BASE_VERSION),(product/'HarborDock.exe',VERSION_TEXT)):
                need(run.capture(exe,['--version'])==[want,''],'实际配对版本不符')
            run.finish()
        for kind in SCENARIOS:
            case=dict(name=kind,visits=[],native={});raw['scenarios'].append(case)
            profile=out/(kind+'-profile');protected=seed(profile,kind)
            with Run(out/kind,profile,case['native'],hard_seconds=240) as run:
                previous=None
                for index,(exe,version) in enumerate(((old,43),(product/'HarborDock.exe',44),(old,43),(product/'HarborDock.exe',44))):
                    case['visits'].append(visit(run,exe,version,profile,kind,index>=2))
                    need(all(fingerprint(Path(p))==v for p,v in protected.items()),'原记录/DPAPI/用户哨兵改变')
                    if version==43 and previous is not None:
                        need(new_state(profile)==previous,'回退43改写账号新增记录')
                    if version==44:previous=new_state(profile)
                run.finish()
            case.update(passed=True,protected_files=len(protected),new_records_preserved_by_old=True)
            print('完成账号配对：'+kind,flush=True)
        raw['passed']=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    raw['elapsed_seconds']=round(time.monotonic()-started,3)
    write_json(out/'receipt.json',raw)
    sessions=[raw['identity'],*[r['native'] for r in raw['scenarios']]]
    processes=[p for row in sessions for p in row.get('processes',[])]
    result=dict(schema=1,kind='preview44_43_account_native_pair',passed=False,sequence=[43,44,43,44],
        completed_roundtrips=sum(r.get('passed',False) for r in raw['scenarios']),
        protected_files=sum(r.get('protected_files',0) for r in raw['scenarios']),
        total_processes=len(processes),natural_exit0=sum(p.get('natural_exit') and p.get('exit_code')==0 for p in processes),
        jobs_empty=all(r.get('job_empty') for r in sessions),
        forced_cleanup_sessions=sum(bool(r.get('forced_cleanup')) for r in sessions),
        input_desktop_unchanged=all(r.get('input_desktop_unchanged') for r in sessions),
        foreground_unchanged_observed=all(r.get('foreground_unchanged_observed') for r in sessions),
        new_records_preserved_by_old=all(r.get('new_records_preserved_by_old') for r in raw['scenarios']),
        binary_preserved=sha(product/'HarborDock.exe')==NEW_SHA and sha(old)==OLD_SHA,
        raw_receipt_sha256=sha(out/'receipt.json'),elapsed_seconds=raw['elapsed_seconds'],
        global_input_used=False,login_browser_requested=False,real_platform='pending')
    result['passed']=bool(raw['passed'] and result['completed_roundtrips']==5
        and result['total_processes']==result['natural_exit0']==32 and result['jobs_empty']
        and not result['forced_cleanup_sessions'] and result['binary_preserved'])
    write_json(out/'public-receipt.json',result)
    print(json.dumps(result,ensure_ascii=False),flush=True)
    return result['passed']


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('product','old43','out'):p.add_argument(name,type=Path)
    a=p.parse_args()
    raise SystemExit(0 if execute(a.product.resolve(strict=True),a.old43.resolve(strict=True),a.out.resolve()) else 1)
