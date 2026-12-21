//! Bounded, identity-addressed requests to the owning Dock process.
use harbor_widget_style::{runtime::Identity, Bounds, Preferences};
use serde::{Deserialize, Serialize};
use std::{io::{Read, Write}, net::{SocketAddr, TcpStream}, path::{Path, PathBuf}, time::{Duration, Instant}};

pub const PROTOCOL: u32 = 1;
pub const LIMIT: u64 = 1024 * 1024;
pub const BOUND: Duration = Duration::from_secs(10);
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint { pub protocol: u32, pub address: SocketAddr, pub token: String, pub pid: u32 }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub identity: Identity, pub applied: Preferences, pub persisted: Option<Preferences>,
    pub storage_error: Option<String>, pub bounds: Bounds, pub visible: bool,
    pub backend: String, pub notice: String, pub writable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame { pub pid: u32, pub hwnd: isize, pub token: String, pub monitor: Window }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all="kebab-case")]
pub enum Operation { Snapshot, Reload, Shutdown, Close }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request { pub protocol: u32, pub token: String, pub operation: Operation, pub identity: Identity }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply { pub protocol: u32, pub pid: u32, pub token: String, pub frame: Option<Frame>, pub error: Option<String> }

pub fn endpoint_path(local: &Path) -> PathBuf { local.join("HarborDesk/Dock/widget-monitor-v1.json") }
pub fn write_packet(stream: &mut TcpStream, value: &impl Serialize) -> Result<(), String> {
    let mut bytes=serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT { return Err("组件监控数据超过上限".into()); }
    bytes.push(b'\n'); stream.write_all(&bytes).map_err(|e| e.to_string())
}
pub fn read_packet<T: serde::de::DeserializeOwned>(stream: &mut TcpStream) -> Result<T, String> {
    let mut bytes=Vec::new();
    let until=Instant::now()+BOUND;
    // Read exactly one frame: a temporary BufReader could consume and discard
    // bytes from the next request. Partial frames survive idle socket timeouts.
    loop {
        let mut byte=[0];
        match stream.read(&mut byte) {
            Ok(0)=>return Err("组件监控连接已关闭".into()),
            Ok(_)=>{bytes.push(byte[0]);if bytes.len() as u64>LIMIT{return Err("组件监控数据超过上限".into())}if byte[0]==b'\n'{break}},
            Err(e) if matches!(e.kind(),std::io::ErrorKind::WouldBlock|std::io::ErrorKind::TimedOut)=>{
                if bytes.is_empty(){return Err("widget-monitor-idle".into())}
                if Instant::now()>=until{return Err("组件监控半包等待超时(10秒)".into())}
            },
            Err(e)=>return Err(e.to_string()),
        }
        if Instant::now()>=until{return Err("组件监控读取超时(10秒)".into())}
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
pub fn request(local: &Path, identity: &Identity, operation: Operation) -> Result<Option<Frame>, String> {
    Identity::new(identity.directory(), identity.kind(), identity.key())?;
    let path=endpoint_path(local);
    let bytes=match std::fs::read(&path) {
        Ok(b)=>b, Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None), Err(e)=>return Err(e.to_string())
    };
    let endpoint:Endpoint=serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if endpoint.protocol!=PROTOCOL || !endpoint.address.ip().is_loopback() || endpoint.token.len()!=64 {return Err("Dock监控端点无效".into());}
    let mut stream=TcpStream::connect_timeout(&endpoint.address, Duration::from_millis(500)).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(BOUND)).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(BOUND)).map_err(|e| e.to_string())?;
    write_packet(&mut stream,&Request{protocol:PROTOCOL,token:endpoint.token.clone(),operation,identity:identity.clone()})?;
    let reply:Reply=read_packet(&mut stream)?;
    if reply.protocol!=PROTOCOL || reply.pid!=endpoint.pid || reply.token!=endpoint.token {return Err("Dock监控回复身份不符".into());}
    if let Some(error)=reply.error {return Err(error);}
    if let Some(frame)=&reply.frame {
        if &frame.monitor.identity!=identity || frame.monitor.applied.kind!=identity.kind() {return Err("组件监控实例不符".into());}
    }
    Ok(reply.frame)
}
pub fn notify_saved(local: &Path, identity: &Identity) -> Result<Option<Frame>, String> {
    let frame=request(local,identity,Operation::Reload)?;
    if let Some(f)=&frame {
        if f.monitor.persisted.as_ref()!=Some(&f.monitor.applied) || f.monitor.storage_error.is_some() {
            return Err("窗口实际应用与持久化值不一致".into());
        }
    }
    Ok(frame)
}
