import {Mineradio3DStageRuntime} from './vendor/mineradio-stage.js';
import {DEFAULT_THEME} from './vendor/default-theme.js';
const mode=location.hash.slice(1)||'mineradio',host=document.getElementById('stage'),status=document.getElementById('status');
let renderer=null,frame=null,disposed=false,ready=false,lastLines=null,lines=[],renderedFrames=0,timer=null,lastRevision=-1,frameDisposeResolve=null;
const report=(event,extra={})=>fetch('./report',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({event,mode,renderedFrames,canvases:host.querySelectorAll('canvas').length,ready,...extra})}).catch(()=>{});
if(mode!=='mineradio'){
  frame=document.createElement('iframe');frame.src=`./${['cappella','diorama','pendolo','tempera','nebbia','hanabi','machi'].includes(mode)?'folia-next50.html':'folia50.html'}#${mode}`;frame.setAttribute('sandbox','allow-scripts allow-same-origin');host.append(frame);
  addEventListener('message',event=>{
    if(event.source!==frame?.contentWindow||event.origin!==location.origin)return;
    if(event.data?.type==='lume-lyric-stage-ready'){ready=true;report('ready');}
    if(event.data?.type==='harbor-music50-disposed'&&event.data.mode===mode)frameDisposeResolve?.(true);
    if(event.data?.type==='lume-lyric-stage-error'){status.textContent='视觉运行时错误';report('error',{message:String(event.data.message||'renderer error').slice(0,512)});}
  });
}
async function dispose(){
  if(disposed)return;disposed=true;clearTimeout(timer);try{renderer?.destroy();}catch(e){await report("dispose-error",{message:String(e)});}renderer=null;
  let foliaDisposed=true;
  if(frame){
    const ownedFrame=frame;
    foliaDisposed=await new Promise(resolve=>{
      let settled=false;
      const finish=value=>{if(settled)return;settled=true;clearTimeout(deadline);frameDisposeResolve=null;resolve(value);};
      const deadline=setTimeout(()=>finish(false),5000);
      frameDisposeResolve=finish;
      ownedFrame.contentWindow.postMessage({type:'harbor-music50-dispose',mode},location.origin);
    });
    frame.remove();frame=null;
  }
  host.replaceChildren();status.textContent='视觉运行时已释放';await report('disposed',{canvases:0,foliaDisposed});window.close();
}
async function update(){
  if(disposed)return;
  try{
    const response=await fetch('./state',{cache:'no-store'});if(!response.ok)throw Error('state '+response.status);
    const next=await response.json();if(next.close){await dispose();return;}
    if(next.revision!==lastRevision){
      if(JSON.stringify(next.lines)!==lastLines){lastLines=JSON.stringify(next.lines);lines=next.lines;}
      const state={...next,lines};
      if(mode==='mineradio'){
        const value={lines,activeLineIndex:next.activeLineIndex,currentTime:next.currentTime,paused:!next.playing,visible:next.visible&&!document.hidden,theme:DEFAULT_THEME,showTranslation:true,visualizerEffectMode:'none'};
        if(!renderer){renderer=new Mineradio3DStageRuntime(host,value);renderer.onVisualFrame=()=>{renderedFrames++;};ready=true;await report('ready',{webgl:!!renderer.getCanvas().getContext('webgl2')||!!renderer.getCanvas().getContext('webgl')});}
        renderer.setVisible(value.visible);renderer.update(value);
      }else if(ready){frame.contentWindow.postMessage({type:'lume-lyric-stage',mode,state},location.origin);}
      lastRevision=next.revision;status.textContent=`${next.current?.title||'等待播放'} · ${mode}`;
      const stage=frame?.contentDocument?.getElementById('reference-stage');
      await report('update',{revision:lastRevision,position:next.currentTime,visible:next.visible,lineCount:lines.length,stageText:stage?.textContent?.trim().slice(0,200),stageCanvases:frame?.contentDocument?.querySelectorAll("canvas").length,referenceRenders:Number(stage?.dataset.referenceRenders||0),referenceState:stage?.dataset.referenceState,referenceLine:stage?.dataset.referenceLine});
    }
  }catch(error){status.textContent=String(error);await report('error',{message:String(error).slice(0,512)});}
  timer=setTimeout(update,80);
}
addEventListener('pagehide',()=>{renderer?.destroy();renderer=null;disposed=true;clearTimeout(timer);});
update();
