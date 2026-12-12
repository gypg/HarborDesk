"""五组实际41→42→41→42；日历/倒数日原生消费者、样式记录和关闭语义。"""
import argparse
import json
from pathlib import Path
import time
import traceback

from config import (CONSUMERS,MATERIAL_FIRST,MATERIALS,BASE_VERSION,VERSION_TEXT,NEW_SHA,OLD_SHA,
                    product_identity,sha,write_json,need)
from owned_controls import (Run,s,process_identity,consumer_observe,consumer_close,close_system)

SCENARIOS=("empty","legacy","future","corrupt","style-restart")


def fingerprint(path):
    return dict(bytes=path.stat().st_size,sha256=sha(path))


def sidecar(profile,name):
    return profile/"HarborDesk"/CONSUMERS[name]["kind"]/"widget-style-v1.json"


def defaults(name,version=1):
    appearances=[dict(material="liquid-glass",text_color=0xffffff,highlight_color=0x0a84ff,panel_color=0x2c2c2e)
                 for _ in range(CONSUMERS[name]["profiles"])]
    return dict(version=version,kind="calendar" if name=="calendar" else "countdown_days",enabled=True,placed=True,
                bounds=dict(x=80,y=80,width=920 if name=="calendar" else 820,
                            height=680 if name=="calendar" else 570,dpi=96),appearances=appearances)


def seed(profile,kind):
    need(kind in SCENARIOS,"未知配对场景")
    files={profile/"Lume/user-sentinel.bin":b"owned Lume sentinel\x00\xff\n",
           profile/"roaming/GlassBoard/user-sentinel.txt":"原用户记录保持\n".encode("utf8"),
           profile/"home/Desktop/user-sentinel.txt":b"owned simulated user desktop sentinel\n",
           profile/"HarborDesk/Clock/unrelated-sentinel.bin":b"existing clock bytes stay\x00\xff\n"}
    for name in CONSUMERS:
        if kind in ("future","corrupt"):
            value=(json.dumps(defaults(name,99))+"\n").encode() if kind=="future" else b'{owned damaged style42\x00\xff\n'
            files[sidecar(profile,name)]=value
        if kind=="style-restart":
            value=defaults(name)
            value["appearances"][0].update(material="solid",panel_color=0x234567,text_color=0xabcdef)
            path=sidecar(profile,name);path.parent.mkdir(parents=True,exist_ok=True)
            with path.open("x",encoding="utf8") as stream:json.dump(value,stream)
    for path,data in files.items():
        path.parent.mkdir(parents=True,exist_ok=True)
        with path.open("xb") as stream:stream.write(data)
    if kind in ("legacy","style-restart"):
        legacy={profile/"HarborDesk/Calendar/calendar-v1.json":dict(version=1,year=2024,month=2,day=29,position=[80,80]),
                profile/"HarborDesk/CountdownDays/countdown-days-v1.json":dict(version=1,next_id=2,
                    events=[dict(id=1,title="配对原记录",date="2028-02-29")],position=[80,80])}
        for path,value in legacy.items():
            path.parent.mkdir(parents=True,exist_ok=True)
            with path.open("x",encoding="utf8") as stream:json.dump(value,stream,ensure_ascii=False)
    return {str(p):fingerprint(p) for p in files}


def new_state(profile):
    return {name:fingerprint(sidecar(profile,name)) for name in CONSUMERS if sidecar(profile,name).is_file()}


def legacy_kept(profile,kind):
    if kind not in ("legacy","style-restart"):
        return
    calendar=json.loads((profile/"HarborDesk/Calendar/calendar-v1.json").read_bytes())
    countdown=json.loads((profile/"HarborDesk/CountdownDays/countdown-days-v1.json").read_bytes())
    need((calendar["year"],calendar["month"],calendar["day"])==(2024,2,29),"旧日历日期改变")
    need(countdown["events"]==[dict(id=1,title="配对原记录",date="2028-02-29")],"旧倒数日事件改变")


def visit(run,exe,version,profile,kind,second):
    process,dock=run.dock(exe)
    _,menu=run.menu(dock)
    for ident,label in ((153,"时钟与倒计时"),(154,"日历"),(155,"倒数日"),(164,"系统性能")):
        need([r for r in menu if r["id"]==ident]==[dict(id=ident,label=label,disabled=False)],"Dock累计菜单不符")
    row=dict(version=version,second_visit=second,consumers=[])
    for name,spec in CONSUMERS.items():
        chosen=run.choose(dock,spec["menu"])
        hwnd=run.window(spec["cls"],timeout=30)
        adopted=run.adopt(hwnd,exe,process.pid,spec["flag"])
        adopted.update(process_identity(run.records[adopted["pid"]][0]))
        run.wait_idle(adopted["pid"])
        observed=consumer_observe(run,hwnd,name,version)
        item=dict(name=name,menu=chosen,process=adopted["pid"],initial=observed)
        row["consumers"].append(item)
        if version==42:
            if kind in ("future","corrupt"):
                need(all(r["disabled"] for r in observed["materials"]),"异常样式记录未只读")
            else:
                saved=json.loads(sidecar(profile,name).read_bytes())
                need(saved["enabled"] and saved["placed"],"显式消费者打开未登记状态")
                if kind=="style-restart":
                    need(saved["appearances"][0]["panel_color"]==0x234567
                         and saved["appearances"][0]["text_color"]==0xabcdef,"自定义样式重启丢失")
                    if second:
                        target=3 if name=="calendar" else 0
                        need(saved["appearances"][target]["material"]=="frosted-glass","独立槽材质未恢复")
                if name=="calendar" and kind=="style-restart":
                    run.message(hwnd,0x111,0x4803)
                for index in range(4):
                    run.message(hwnd,0x111,MATERIAL_FIRST+index)
                run.message(hwnd,0x111,MATERIAL_FIRST+1)
                saved=json.loads(sidecar(profile,name).read_bytes())
                slot=3 if name=="calendar" and kind=="style-restart" else 0
                need(saved["appearances"][slot]["material"]=="frosted-glass","真实材质菜单未持久化")
                item["material_commands"]=5
                item["final"]=consumer_observe(run,hwnd,name,version)
                need([r["id"] for r in item["final"]["materials"] if r["checked"]]==[MATERIAL_FIRST+1],"材质勾选不符")
        route="host_shutdown" if version==42 and kind=="style-restart" and not second else ("system_close" if second else "wm_close")
        consumer_close(run,hwnd,route)
        item["close_route"]=route
        if version==42 and kind not in ("future","corrupt"):
            enabled=json.loads(sidecar(profile,name).read_bytes())["enabled"]
            need(enabled==(route=="host_shutdown"),"宿主退出/用户关闭启用语义不符")
        need(s.IS_WINDOW(dock) and s.wait(process.hProcess,0)==258,"关闭消费者误关Dock")
    close_system(run,dock) if second else run.close(dock)
    legacy_kept(profile,kind)
    return row


def execute(product,old,out):
    product_identity(product,old)
    out.mkdir(exist_ok=False)
    started=time.monotonic()
    raw=dict(schema=1,passed=False,identity={},scenarios=[])
    try:
        with Run(out/"identity",out/"identity-profile",raw["identity"]) as run:
            for exe,want in ((old,BASE_VERSION),(product/"HarborDock.exe",VERSION_TEXT)):
                need(run.capture(exe,["--version"])==[want,""],"配对身份不符")
            run.finish()
        for kind in SCENARIOS:
            case=dict(name=kind,visits=[],native={});raw["scenarios"].append(case)
            profile=out/(kind+"-profile");protected=seed(profile,kind)
            with Run(out/kind,profile,case["native"],hard_seconds=360) as run:
                previous=None
                for index,(exe,version) in enumerate(((old,41),(product/"HarborDock.exe",42),(old,41),(product/"HarborDock.exe",42))):
                    case["visits"].append(visit(run,exe,version,profile,kind,index>=2))
                    need(all(fingerprint(Path(p))==v for p,v in protected.items()),"用户哨兵/受保护输入改变")
                    if version==41 and previous is not None:
                        need(new_state(profile)==previous,"旧版改写新增样式文件")
                    if version==42:
                        previous=new_state(profile)
                run.finish()
            case.update(passed=True,protected_files=len(protected),new_records_preserved_by_old=True)
            print("完成配对场景："+kind,flush=True)
        raw["passed"]=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/"failure.local.txt").write_text(traceback.format_exc(),encoding="utf8")
    raw["elapsed_seconds"]=round(time.monotonic()-started,3)
    write_json(out/"receipt.json",raw)
    sessions=[raw["identity"],*[r["native"] for r in raw["scenarios"]]]
    processes=[p for session in sessions for p in session.get("processes",[])]
    result=dict(schema=1,kind="preview42_41_style_native_pair",passed=False,sequence=[41,42,41,42],
                completed_roundtrips=sum(r.get("passed",False) for r in raw["scenarios"]),
                protected_files=sum(r.get("protected_files",0) for r in raw["scenarios"]),
                total_processes=len(processes),natural_exit0=sum(p.get("natural_exit") and p.get("exit_code")==0 for p in processes),
                jobs_empty=all(r.get("job_empty") for r in sessions),
                forced_cleanup_sessions=sum(bool(r.get("forced_cleanup")) for r in sessions),
                input_desktop_unchanged=all(r.get("input_desktop_unchanged") for r in sessions),
                foreground_unchanged_observed=all(r.get("foreground_unchanged_observed") for r in sessions),
                new_records_preserved_by_old=all(r.get("new_records_preserved_by_old") for r in raw["scenarios"]),
                binary_preserved=sha(product/"HarborDock.exe")==NEW_SHA and sha(old)==OLD_SHA,
                raw_receipt_sha256=sha(out/"receipt.json"),elapsed_seconds=raw["elapsed_seconds"],global_input_used=False)
    result["passed"]=bool(raw["passed"] and result["completed_roundtrips"]==5 and result["total_processes"]==result["natural_exit0"]==62
                          and result["jobs_empty"] and not result["forced_cleanup_sessions"] and result["binary_preserved"])
    write_json(out/"public-receipt.json",result)
    print(json.dumps(result,ensure_ascii=False),flush=True)
    return result["passed"]


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ("product","old41","out"):parser.add_argument(name,type=Path)
    a=parser.parse_args()
    raise SystemExit(0 if execute(a.product.resolve(strict=True),a.old41.resolve(strict=True),a.out.resolve()) else 1)
