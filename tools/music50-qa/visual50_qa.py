"""Execute exact original renderers; protocol posts are never counted as frames."""
import json,sys,time
from pathlib import Path
from native_process import Native
from music50_qa import BIN,QA_ROOT,ROOT
folder=QA_ROOT/'runs'/sys.argv[1];folder.mkdir(parents=True,exist_ok=False)
results=[]
for mode in sys.argv[2:] or ['mineradio','classic','cadenza','partita','fume','tilt','monet','sonnet']:
    item=folder/mode;item.mkdir();config=item/'config.json';report=item/'report.json'
    config.write_text(json.dumps(dict(version=1,browser=r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',assets=str(ROOT/'crates/music-visuals/assets'),mode=mode,headless=True)))
    p=Native([BIN/'music50-visual-probe.exe',config,item/'profile',report],ROOT)
    row=dict(mode=mode,passed=False)
    try:
        row['exit_code']=p.wait(40);row['report']=json.loads(report.read_text()) if report.exists() else {}
        r=row['report'];row['passed']=row['exit_code']==0 and r['renderer']['disposed'] and r['process']['natural'] and r['process']['exit_code']==0 and r['process']['job_active_processes']==0 and r.get('audio_shutdown',{}).get('joined') is True
        row['audio_capture']=r.get('audio_shutdown',{}).get('final',{})
        updates=[e for e in r.get('renderer',{}).get('events',[]) if e['event']=='update']
        row['actual_rendered_frames']=max([e.get('renderedFrames',0) for e in updates] or [0])
        row['original_react_renders']=max([e.get('referenceRenders',0) for e in updates] or [0])
        row['owned_lyric_in_dom']=any('Owned' in e.get('stageText','') for e in updates)
        disposed=next((e for e in reversed(r.get('renderer',{}).get('events',[])) if e.get('event')=='disposed'),{})
        row['folia_disposed_ack']=mode=='mineradio' or disposed.get('foliaDisposed') is True
        row['audio_worker_joined']=r.get('audio_shutdown',{}).get('joined') is True
        row['browser_job_natural_exit']=r.get('process',{}).get('natural') is True and r.get('process',{}).get('exit_code')==0 and r.get('process',{}).get('job_active_processes')==0
        row['passed']=row['passed'] and row['folia_disposed_ack'] and row['audio_worker_joined'] and row['browser_job_natural_exit']
    except Exception as error:row['error']=repr(error)
    finally:
        row['isolation']=p.close();results.append(row)
        (folder/'results.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf-8')
    print(mode,row['passed'],row.get('actual_rendered_frames'),row.get('original_react_renders'),flush=True)
raise SystemExit(0 if all(r['passed'] for r in results) else 1)
