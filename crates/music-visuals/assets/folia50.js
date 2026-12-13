// The original renderer and all its dependencies remain byte-for-byte upstream.
const error=message=>parent.postMessage({type:'lume-lyric-stage-error',message:String(message).slice(0,512)},location.origin);
addEventListener('message',event=>{
  if(event.source!==parent||event.origin!==location.origin||event.data?.type!=='harbor-music50-dispose')return;
  dispatchEvent(new PageTransitionEvent('pagehide'));
  parent.postMessage({type:'harbor-music50-disposed',mode:location.hash.slice(1)},location.origin);
});
addEventListener('error',e=>error(e.message||e.error||e.target?.src||'module resource failed'),true);
addEventListener('unhandledrejection',e=>error(e.reason?.stack||e.reason));
const next=['cappella','diorama','pendolo','tempera','nebbia','hanabi','machi'].includes(location.hash.slice(1));
try{await import(next?'./reference-next/entry.js':'./reference/entry.js');}catch(e){error(e.stack||e);}

const originalError=console.error;console.error=(...args)=>{error(args.map(v=>v?.stack||String(v)).join(' '));originalError(...args);};
