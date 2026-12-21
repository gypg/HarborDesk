"""Actual native sessions API -> Rust loopback -> restore in an owned Edge profile."""
from pathlib import Path
import argparse
import base64
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
import socket
import struct
import sys
import time
import urllib.parse
import urllib.request
import urllib.error
R=Path(__file__).resolve().parent
TOOLS = R.parent if (R.parent / "edge_history_ui_smoke.py").is_file() else R.parent / "product50-5/source/tools"
sys.path.insert(0,str(TOOLS))
from edge_history_ui_smoke import DockSession,_digest,_wait_for
from edge_real_profile_smoke import OwnedJob,_windows,POST,WM_CLOSE
from p1_window_smoke import K,bind,wait
from owned_job import active
EXIT=bind(K,"GetExitCodeProcess",w.BOOL,w.HANDLE,c.POINTER(w.DWORD))
EXTENSION_ID="ekljgnfjhmjngimmpkobeneeglcndiae"

class WebSocket:
    def __init__(self,url):
        parsed=urllib.parse.urlparse(url)
        if parsed.scheme!="ws" or parsed.hostname!="127.0.0.1":raise ValueError("Only this owned loopback endpoint")
        self.socket=socket.create_connection((parsed.hostname,parsed.port),timeout=5)
        self.socket.settimeout(5)
        key=base64.b64encode(os.urandom(16)).decode()
        path=parsed.path+("?"+parsed.query if parsed.query else "")
        self.socket.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{parsed.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode())
        header=b""
        while not header.endswith(b"\r\n\r\n"):
            header+=self.socket.recv(1)
            if len(header)>16384:raise ValueError("WebSocket header limit")
        expected=base64.b64encode(hashlib.sha1((key+"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())
        if not header.startswith(b"HTTP/1.1 101") or expected.lower() not in header.lower():raise RuntimeError("Owned CDP handshake failed: "+header[:200].decode(errors="replace"))
        self.id=0
    def exact(self,count):
        value=b""
        while len(value)<count:
            part=self.socket.recv(count-len(value))
            if not part:raise RuntimeError("CDP closed")
            value+=part
        return value
    def send(self,data,opcode=1):
        mask=os.urandom(4)
        header=bytes([0x80|opcode])
        if len(data)<126:header+=bytes([0x80|len(data)])
        elif len(data)<65536:header+=bytes([0xfe])+struct.pack("!H",len(data))
        else:header+=bytes([0xff])+struct.pack("!Q",len(data))
        self.socket.sendall(header+mask+bytes(v^mask[i%4] for i,v in enumerate(data)))
    def call(self,method,params=None):
        self.id+=1;wanted=self.id
        self.send(json.dumps({"id":wanted,"method":method,"params":params or {}}).encode())
        deadline=time.monotonic()+10
        while time.monotonic()<deadline:
            a,b=self.exact(2);size=b&127
            if size==126:size=struct.unpack("!H",self.exact(2))[0]
            elif size==127:size=struct.unpack("!Q",self.exact(8))[0]
            if size>2*1024*1024:raise RuntimeError("CDP message limit")
            mask=self.exact(4)if b&128 else None;data=self.exact(size)
            if mask:data=bytes(v^mask[i%4]for i,v in enumerate(data))
            if a&15==9:self.send(data,10);continue
            if a&15==8:raise RuntimeError("CDP websocket closed")
            if a&15!=1:continue
            value=json.loads(data)
            if value.get("id")==wanted:
                if "error"in value:raise RuntimeError(str(value["error"]))
                return value["result"]
        raise RuntimeError("CDP result deadline")
    def evaluate(self,expression):
        value=self.call("Runtime.evaluate",{"expression":expression,"awaitPromise":True,"returnByValue":True})
        if "exceptionDetails"in value:raise RuntimeError(str(value["exceptionDetails"]))
        return value.get("result",{}).get("value")
    def close(self):self.socket.close()

def main():
    p=argparse.ArgumentParser();p.add_argument("--browser",choices=["edge","chrome"],default="edge");p.add_argument("--out",type=Path,required=True);p.add_argument("--server",type=Path,required=True)
    p.add_argument("--extension",type=Path,required=True);p.add_argument("--edge",type=Path,default=Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"));p.add_argument("--harness-product",type=Path,required=True);args=p.parse_args()
    out=args.out.resolve();assert not out.exists();out.mkdir(parents=True)
    local=out/"local";local.mkdir();user=local/("Microsoft/Edge/User Data"if args.browser=="edge"else"Google/Chrome/User Data");user.mkdir(parents=True);service=out/"service";service.mkdir()
    proof={"schema":1,"passed":False,"kind":"actual_browser_native_sessions_and_rust_restore","server":str(args.server.resolve()),"server_sha256":_digest(args.server),
        "browser_kind":args.browser,"edge":str(args.edge.resolve()),"edge_sha256":_digest(args.edge),"extension":str(args.extension.resolve()),
        "extension_files":{v.name:_digest(v)for v in args.extension.iterdir()if v.is_file()},"other_browser_processes_touched":False,"personal_profile_copied":False}
    docs=[]
    for letter in("A","B"):
        file=out/f"owned-{letter}.html";title=f"Harbor G2 live {letter} {out.name}";marker=f"owned-marker-{letter}-{out.name}"
        file.write_text(f'<!doctype html><meta charset="utf-8"><title>{title}</title><p id="proof">{marker}</p>',"utf8")
        docs.append({"title":title,"url":file.as_uri(),"marker":marker,"sha256":_digest(file)})
    proof["documents"]=docs;stop=out/"stop-service";job=OwnedJob();sockets=[]
    try:
        with DockSession(args.harness_product,local,out)as dock:
            proof["desktop"]=dock.name
            server=job.spawn(args.server.resolve(),["serve",str(service),str(stop)],dock.name,local,out)
            endpoint_file=service/"browser-session-endpoint-v1.json"
            _wait_for(endpoint_file.is_file,"new production Rust session endpoint",15)
            ep=json.loads(endpoint_file.read_text("utf8"));opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
            def request(port,path,body=None,secret=None,method=None):
                data=json.dumps(body).encode()if body is not None else None
                headers={"Content-Type":"application/json"}
                if secret:headers["X-Harbor-Token"]=secret
                req=urllib.request.Request(f"http://127.0.0.1:{port}"+path,data,headers,method=method)
                deadline=time.monotonic()+5
                while True:
                    try:
                        with opener.open(req,timeout=max(0.1,min(2,deadline-time.monotonic())))as response:
                            raw=response.read().decode("utf8")
                            try:return json.loads(raw)
                            except json.JSONDecodeError:return raw
                    except (urllib.error.URLError,ConnectionError,TimeoutError)as error:
                        proof.setdefault("bounded_transport_attempts",[]).append({"path":path.split("?")[0],"error":repr(error)})
                        if time.monotonic()>=deadline:raise
                        time.sleep(0.05)
            binding={"browser":args.browser,"executable":str(args.edge.resolve()),"args":[f"--user-data-dir={user}","--profile-directory=Default"],"profile":str(user/"Default"),"label":"Default"}
            registered=request(ep["port"],"/register",binding,ep["secret"]);link=registered["link"]
            proof["binding"]={k:v for k,v in binding.items()};proof["link_sha256"]=hashlib.sha256(link["token"].encode()).hexdigest()
            argv=[*binding["args"],"--remote-debugging-port=0","--no-first-run","--no-default-browser-check","--disable-sync",
                "--disable-background-networking","--disable-background-mode",f"--load-extension={args.extension.resolve()}",f"--disable-extensions-except={args.extension.resolve()}","about:blank"]
            browser=job.spawn(args.edge.resolve(),argv,dock.name,local,out);proof["browser_pid"]=browser.pid
            endpoint=user/"DevToolsActivePort";_wait_for(endpoint.is_file,args.browser+" owned CDP",25);port=int(endpoint.read_text("utf8").splitlines()[0])
            proof["browser_version"]=request(port,"/json/version")
            connection={"port":ep["port"],"token":link["token"],"browser":args.browser,"label":"Default"}
            options=f"chrome-extension://{EXTENSION_ID}/options.html#"+urllib.parse.quote(json.dumps(connection,separators=(",",":")),safe="")
            option=request(port,"/json/new?"+urllib.parse.quote(options,safe=""),method="PUT")
            _wait_for(lambda:next((t for t in request(port,"/json/list")if t["id"]==option["id"]and t.get("title")=="HarborDock 浏览器会话连接"),None),"actual installed extension options",20)
            ws=WebSocket(option["webSocketDebuggerUrl"]);sockets.append(ws)
            proof["extension_options_observation"]=ws.evaluate('({origin:location.origin,title:document.title,status:document.getElementById("status").textContent})')
            def snapshot():return request(ep["port"],"/snapshot",{"token":link["token"]},ep["secret"])
            proof["extension_saved_connection"]=_wait_for(lambda:ws.evaluate('(()=>{let s=globalThis.__HarborG2StorageRead;if(s&&s.done){globalThis.__HarborG2StorageRead=null;return s.value;}if(!s){s=globalThis.__HarborG2StorageRead={done:false};chrome.storage.local.get(["connection","status"],v=>{s.value=v;s.done=true;});}return null;})()'),"extension options storage readable",10)
            def connected_snapshot():
                value=snapshot()
                return value if value["live"]else None
            _wait_for(connected_snapshot,"actual extension paired to selected profile",20)
            proof["connected"]=True
            targets=[]
            for doc in docs:
                t=request(port,"/json/new?"+urllib.parse.quote(doc["url"],safe=""),method="PUT");targets.append(t)
                _wait_for(lambda:next((v for v in request(port,"/json/list")if v["id"]==t["id"]and v.get("title")==doc["title"]),None),"owned document exact title",15)
            request(port,"/json/close/"+targets[1]["id"])
            _wait_for(lambda:all(v["id"]!=targets[1]["id"]for v in request(port,"/json/list")),"actual B target closed",10)
            def closed_snapshot():
                s=snapshot();tabs=s.get("state",{}).get("detail",[])
                return s if s["live"]and s.get("state",{}).get("state")=="items"and any(t["url"]==docs[1]["url"]and t["title"]==docs[1]["title"]for t in tabs)else None
            measured=_wait_for(closed_snapshot,"Rust snapshot contains actual browser closed B identity/title/URL",20)
            tab=next(t for t in measured["state"]["detail"]if t["url"]==docs[1]["url"])
            proof["closed_snapshot"]=measured;proof["restored_session_id"]=tab["session_id"]
            command=request(ep["port"],"/restore",{"token":link["token"],"revision":measured["revision"],"session_id":tab["session_id"]},ep["secret"])
            def ack():
                value=request(ep["port"],"/result",{"token":link["token"]},ep["secret"]).get("ack")
                return value if value and value.get("request_id")==command["request_id"]else None
            proof["restore_ack"]=_wait_for(ack,"actual browser sessions.restore ACK",10)
            restored_deadline=time.monotonic()+15
            restored=_wait_for(lambda:next((v for v in request(port,"/json/list")if v.get("type")=="page"and v.get("url")==docs[1]["url"]and v.get("title")==docs[1]["title"]),None),"restored B exact page",max(0.1,restored_deadline-time.monotonic()))
            ws=WebSocket(restored["webSocketDebuggerUrl"]);sockets.append(ws)
            expected_document={"title":docs[1]["title"],"url":docs[1]["url"],"marker":docs[1]["marker"]}
            proof["original_B_target_id"]=targets[1]["id"]
            proof["restored_B_target_id"]=restored["id"]
            def actual_document():
                value=ws.evaluate('({title:document.title,url:location.href,marker:document.getElementById("proof")?.textContent})')
                proof.setdefault("restored_document_observations",[]).append(value)
                return value if value==expected_document else None
            proof["restored_document"]=_wait_for(actual_document,"restored B exact DOM marker",max(0.1,restored_deadline-time.monotonic()))
            proof["restore_method"]="extension chrome.sessions.restore(sessionId), no post-close navigation to B"
            for ws in sockets:ws.close()
            sockets=[]
            for native in _windows(dock.desktop,browser.pid):POST(native["hwnd"],WM_CLOSE,0,0)
            if wait(browser.hProcess,10_000)==258:raise RuntimeError("Owned browser natural exit deadline")
            code=w.DWORD();EXIT(browser.hProcess,c.byref(code));proof["browser_natural_exit_code"]=code.value
            stop.write_text("stop owned production service","utf8")
            if wait(server.hProcess,10_000)==258:raise RuntimeError("Owned Rust service natural exit deadline")
            code=w.DWORD();EXIT(server.hProcess,c.byref(code));proof["service_natural_exit_code"]=code.value
            _wait_for(lambda:active(job)==0,"browser/service Job naturally empty",10);proof["job_active_before_close"]=active(job)
            proof["passed"]=proof["restore_ack"].get("ok")is True and proof["restored_document"]=={"title":docs[1]["title"],"url":docs[1]["url"],"marker":docs[1]["marker"]}and proof["browser_natural_exit_code"]==proof["service_natural_exit_code"]==0
    except BaseException as error:
        proof["error"]=repr(error)
        try:proof["job_active_on_error"]=active(job)
        except OSError:pass
    finally:
        for ws in sockets:ws.close()
        job.close()
        with(out/"verified.json").open("x",encoding="utf8")as f:json.dump(proof,f,ensure_ascii=False,indent=2)
    print(json.dumps({k:v for k,v in proof.items()if k in["passed","error","connected","restore_method","browser_natural_exit_code","service_natural_exit_code","job_active_before_close"]},ensure_ascii=False))
    return 0 if proof["passed"]else 1
if __name__=="__main__":raise SystemExit(main())
