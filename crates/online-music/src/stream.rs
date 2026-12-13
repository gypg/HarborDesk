//! Seekable bounded HTTP byte ranges. Media Foundation reads from this source on
//! its decoder threads; no full-file GET occurs before the first decoded sample.
use crate::*;
use std::{collections::VecDeque,io::{Seek,SeekFrom},sync::{Mutex,atomic::AtomicU64}};
pub const BLOCK:u64=64*1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry { pub version:u32, pub provider:String, pub track:Track, pub quality:Quality }
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Cache {
    version:u32,entry:Entry,actual:Quality,scope:String,path:PathBuf,sha256:String,bytes:u64,
}
impl Entry {
    pub fn load(path:&Path)->Result<Self,Error> {
        let bytes=harbor_account_core::storage::read_bounded(path,8192).map_err(|_|error(Code::Io,"stream-entry"))?;
        let v=harbor_account_core::strict_json::parse(&bytes,8192).map_err(|_|error(Code::Contract,"stream-entry-json"))?;
        if v["version"].as_u64()!=Some(1){return Err(error(Code::Version,"stream-entry"));}
        let e:Self=serde_json::from_value(v).map_err(|_|error(Code::Contract,"stream-entry-fields"))?;
        if !matches!(e.provider.as_str(),"netease-gateway"|"qq-native"|"kugou-native")||e.track.title.len()>1024||e.track.id.len()>128{return Err(error(Code::Contract,"stream-entry-fields"));}Ok(e)
    }
    pub fn save(&self,root:&Path)->Result<PathBuf,Error> {
        fs::create_dir_all(root).map_err(io)?;
        let bytes=serde_json::to_vec_pretty(self).map_err(|_|error(Code::Contract,"stream-entry"))?;
        let hash=format!("{:x}",Sha256::digest(&bytes));
        let title=self.track.title.chars().filter(|c|c.is_alphanumeric()||matches!(c,' '|'-'|'_')).take(48).collect::<String>();
        let path=fs::canonicalize(root).map_err(io)?.join(format!("{title}-{}.hstream",&hash[..24]));
        atomic_write(&path,&bytes)?;Ok(path)
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Stats {
    pub length:u64, pub unique_bytes:u64, pub requests:u64,
    pub cancelled:bool, pub completed_path:Option<PathBuf>, pub failure:Option<Error>,
    pub cache_warning:Option<Error>,
}
struct Blocks {
    cache:VecDeque<(u64,Vec<u8>)>, seen:Vec<bool>, part:Option<(PathBuf,fs::File)>,
    complete:Option<PathBuf>,failure:Option<Error>,
}
struct Inner {
    url:Url, total:u64, extension:&'static str, timeout:u32, etag:String,
    entry:Entry,entry_path:PathBuf,actual:Quality,scope:String,client:Client,cache_warning:Mutex<Option<Error>>,
    meta:Mutex<(Option<PathBuf>,Option<Error>)>,cancel:Cancel, unique:AtomicU64,requests:AtomicU64,blocks:Mutex<Blocks>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
        let blocks=self.blocks.get_mut().unwrap_or_else(|e|e.into_inner());
        if let Some((p,f))=blocks.part.take(){drop(f);let _=fs::remove_file(p);}
    }
}
#[derive(Clone)]
pub struct Source(Arc<Inner>);
impl Source {
    pub fn length(&self)->u64{self.0.total}
    pub fn extension(&self)->&'static str{self.0.extension}
    pub fn cancel(&self){self.0.cancel.cancel();}
    pub fn stats(&self)->Stats {
        let meta=self.0.meta.lock().unwrap_or_else(|e|e.into_inner());
        Stats{length:self.0.total,unique_bytes:self.0.unique.load(Ordering::Acquire),requests:self.0.requests.load(Ordering::Acquire),cancelled:self.0.cancel.check().is_err(),completed_path:meta.0.clone(),failure:meta.1.clone(),cache_warning:self.0.cache_warning.lock().unwrap_or_else(|e|e.into_inner()).clone()}
    }
    pub fn read_at(&self,offset:u64,out:&mut [u8])->Result<usize,Error> {
        self.0.cancel.check()?;
        let identity=self.0.client.cache_scope();
        let identity_error=match identity{Ok(scope) if scope==self.0.scope=>None,Ok(_)=>Some(error(Code::Unauthorized,"stream-account-generation")),Err(e)=>Some(e)};
        if let Some(e)=identity_error{self.0.meta.lock().unwrap_or_else(|e|e.into_inner()).1=Some(e.clone());return Err(e);}
        if offset>=self.0.total||out.is_empty(){return Ok(0);}
        let n=out.len().min((self.0.total-offset) as usize);let mut done=0;
        // Serialize range/cache updates, never the UI. Cancellation does not need this lock.
        let mut b=self.0.blocks.lock().unwrap_or_else(|e|e.into_inner());
        while done<n {
            self.0.cancel.check()?;
            let pos=offset+done as u64;let index=pos/BLOCK;let base=index*BLOCK;
            let data=if let Some(i)=b.cache.iter().position(|(p,_)|*p==base){b.cache.remove(i).unwrap().1}else{
                self.0.requests.fetch_add(1,Ordering::AcqRel);
                let response=range(&self.0.url,base,(base+BLOCK-1).min(self.0.total-1),self.0.total,self.0.timeout,&self.0.etag,&self.0.cancel);
                let bytes=match response{Ok(r)=>r.bytes,Err(e)=>{b.failure=Some(e.clone());self.0.meta.lock().unwrap_or_else(|e|e.into_inner()).1=Some(e.clone());return Err(e);}};
                if !b.seen[index as usize] {
                    if let Some((_,f))=b.part.as_mut(){
                        f.seek(SeekFrom::Start(base)).map_err(io)?;f.write_all(&bytes).map_err(io)?;
                    }
                    b.seen[index as usize]=true;self.0.unique.fetch_add(bytes.len() as u64,Ordering::AcqRel);
                }
                bytes
            };
            let start=(pos-base) as usize;let count=(data.len()-start).min(n-done);
            out[done..done+count].copy_from_slice(&data[start..start+count]);done+=count;
            b.cache.push_front((base,data));while b.cache.len()>4{b.cache.pop_back();}
        }
        if b.complete.is_none()&&b.seen.iter().all(|s|*s) {
            self.0.cancel.check()?;
            if let Some((part,mut f))=b.part.take(){
                let result=(||->Result<PathBuf,Error>{
                    f.sync_all().map_err(io)?;f.seek(SeekFrom::Start(0)).map_err(io)?;
                    let mut hash=Sha256::new();let mut bytes=[0u8;32768];
                    loop{let n=f.read(&mut bytes).map_err(io)?;if n==0{break;}hash.update(&bytes[..n]);}
                    let path=part.with_file_name(format!("stream-{:x}.{}",hash.finalize(),self.0.extension));
                    drop(f);
                    if path.exists(){
                        // Verify the whole prior cache before reusing it; damaged evidence is kept.
                        if fs::metadata(&path).map_err(io)?.len()!=self.0.total{return Err(error(Code::Busy,"stream-cache-collision"));}
                        let mut check=fs::File::open(&path).map_err(io)?;let mut h=Sha256::new();
                        loop{let n=check.read(&mut bytes).map_err(io)?;if n==0{break;}h.update(&bytes[..n]);}
                        if path.file_stem().and_then(|s|s.to_str())!=Some(format!("stream-{:x}",h.finalize()).as_str()){return Err(error(Code::Busy,"stream-cache-damaged"));}
                        fs::remove_file(&part).map_err(io)?;
                    }else{fs::rename(&part,&path).map_err(io)?;}
                    Ok(path)
                })();
                match result{
                    Ok(p)=>{
                        let cache=Cache{version:1,entry:self.0.entry.clone(),actual:self.0.actual,scope:self.0.scope.clone(),sha256:p.file_stem().and_then(|s|s.to_str()).unwrap_or("").trim_start_matches("stream-").into(),path:p.clone(),bytes:self.0.total};
                        if let Err(e)=save_cache(&self.0.entry_path,&cache){*self.0.cache_warning.lock().unwrap_or_else(|e|e.into_inner())=Some(e);}
                        self.0.meta.lock().unwrap_or_else(|e|e.into_inner()).0=Some(p.clone());b.complete=Some(p)
                    },
                    Err(e)=>{let _=fs::remove_file(part);*self.0.cache_warning.lock().unwrap_or_else(|e|e.into_inner())=Some(e);}
                }
            }
        }
        Ok(done)
    }
}
fn parse_range(value:&str)->Result<(u64,u64,u64),Error> {
    let (span,total)=value.strip_prefix("bytes ").and_then(|v|v.split_once('/')).ok_or(error(Code::Contract,"content-range"))?;
    let (start,end)=span.split_once('-').ok_or(error(Code::Contract,"content-range"))?;
    let parse=|s:&str|s.parse::<u64>().map_err(|_|error(Code::Contract,"content-range"));
    let (start,end,total)=(parse(start)?,parse(end)?,parse(total)?);
    if total==0||end<start||end>=total{return Err(error(Code::Contract,"content-range"));}Ok((start,end,total))
}
fn range(url:&Url,start:u64,end:u64,total:u64,timeout:u32,etag:&str,cancel:&Cancel)->Result<http::Response,Error> {
    let mut headers=vec![("Range",format!("bytes={start}-{end}"))];
    if !etag.is_empty(){headers.push(("If-Range",etag.to_owned()));}
    let r=http::request(url,"GET",&headers,&[],BLOCK as usize,timeout,cancel)?;
    if r.status==200{return Err(error(Code::Contract,"range-not-supported-or-changed"));}
    if r.status!=206{status(r.status,"stream-http")?;return Err(error(Code::Contract,"stream-status"));}
    let (a,z,n)=parse_range(&r.range)?;
    if a!=start||z!=end.min(n-1)||(total!=0&&n!=total)||r.bytes.len() as u64!=z-a+1||(!etag.is_empty()&&r.etag!=etag){return Err(error(Code::Contract,"range-representation"));}
    Ok(r)
}
pub struct Prepared {pub source:Source,pub requested:Quality,pub actual:Quality,pub lyric_warning:Option<String>}
static CACHE_META_TEMP_ID:AtomicU64=AtomicU64::new(1);
#[cfg(windows)]
fn cache_io_path(path:&Path)->std::io::Result<PathBuf>{
    use std::os::windows::ffi::{OsStrExt,OsStringExt};
    const EXTENDED:&[u16]=&[92,92,63,92];
    let units:Vec<u16>=path.as_os_str().encode_wide().collect();
    if units.starts_with(EXTENDED){return Ok(path.to_owned());}
    if !path.is_absolute(){return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"cache metadata path must be absolute"));}
    let mut wide=EXTENDED.to_vec();
    if units.starts_with(&[92,92]){
        wide.extend_from_slice(&[85,78,67,92]);
        wide.extend_from_slice(&units[2..]);
    }else{wide.extend_from_slice(&units);}
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}
#[cfg(not(windows))]
fn cache_io_path(path:&Path)->std::io::Result<PathBuf>{Ok(path.to_owned())}

#[cfg(windows)]
fn replace_cache_meta(temp:&Path,target:&Path,replace:bool)->std::io::Result<()>{
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW,MOVEFILE_REPLACE_EXISTING,MOVEFILE_WRITE_THROUGH};
    let from:Vec<u16>=temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to:Vec<u16>=target.as_os_str().encode_wide().chain(Some(0)).collect();
    let flags=MOVEFILE_WRITE_THROUGH|if replace{MOVEFILE_REPLACE_EXISTING}else{0};
    if unsafe{MoveFileExW(from.as_ptr(),to.as_ptr(),flags)}==0{return Err(std::io::Error::last_os_error());}
    Ok(())
}
#[cfg(not(windows))]
fn replace_cache_meta(temp:&Path,target:&Path,replace:bool)->std::io::Result<()>{
    if replace{fs::rename(temp,target)}else{fs::hard_link(temp,target)?;fs::remove_file(temp)}
}

/// Write the mutable stream index (or immutable, content-addressed backup)
/// without deriving a temporary filename from the long final filename.
fn atomic_cache_meta(path:&Path,bytes:&[u8],replace:bool)->std::io::Result<()>{
    let target=cache_io_path(path)?;
    if !replace{
        match fs::read(&target){
            Ok(existing) if existing==bytes=>return Ok(()),
            Ok(_)=>return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists,"immutable cache metadata collision")),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),
            Err(e)=>return Err(e),
        }
    }
    let parent=path.parent().ok_or_else(||std::io::Error::new(std::io::ErrorKind::InvalidInput,"cache metadata parent missing"))?;
    let parent=cache_io_path(parent)?;
    let mut created=None;
    for _ in 0..64{
        let id=CACHE_META_TEMP_ID.fetch_add(1,Ordering::Relaxed);
        let temp=parent.join(format!(".harbor-stream-meta-{}-{id:x}.tmp",std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&temp){
            Ok(file)=>{created=Some((temp,file));break;},
            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
            Err(e)=>return Err(e),
        }
    }
    let (temp,mut file)=created.ok_or_else(||std::io::Error::new(std::io::ErrorKind::AlreadyExists,"cache metadata temporary name exhausted"))?;
    let result=(||{
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_cache_meta(&temp,&target,replace)
    })();
    if result.is_err(){let _=fs::remove_file(&temp);}
    result
}

fn save_cache(path:&Path,c:&Cache)->Result<(),Error>{
    // Account44's Win32 rename accepts extended absolute paths; normalize the
    // caller's long music path here without changing the frozen account crate.
    let parent=fs::canonicalize(path.parent().ok_or(error(Code::Config,"cache-parent"))?).map_err(io)?;
    let path=parent.join(path.file_name().ok_or(error(Code::Config,"cache-name"))?);
    let lock=harbor_account_core::Store::open(&parent.join(".stream-cache-lock")).map_err(|_|error(Code::Io,"cache-lock"))?;
    let _lease=lock.lock().map_err(|_|error(Code::Busy,"cache-lock"))?;
    let meta=path.with_extension("stream-cache-v1.json");
    let meta_io=cache_io_path(&meta).map_err(io)?;
    if meta_io.try_exists().map_err(io)? {
        let bytes=harbor_account_core::storage::read_bounded(&meta_io,16384).map_err(|_|error(Code::Contract,"cache-meta-size"))?;
        if serde_json::from_slice::<Value>(&bytes).ok().is_some_and(|v|v["version"].as_u64().unwrap_or(0)>1){return Err(error(Code::Version,"stream-cache"));}
        // Preserve the exact preimage before replacing the recoverable v1 index.
        let backup=meta.with_extension(format!("prior-{:x}.json",Sha256::digest(&bytes)));
        atomic_cache_meta(&backup,&bytes,false).map_err(|e|if e.kind()==std::io::ErrorKind::AlreadyExists{error(Code::Busy,"immutable-cache-collision")}else{io(e)})?;
    }
    let bytes=serde_json::to_vec_pretty(c).map_err(|_|error(Code::Contract,"stream-cache-meta"))?;
    atomic_cache_meta(&meta,&bytes,true).map_err(|_|error(Code::Io,"stream-cache-meta"))
}
impl Client {
    pub(crate) fn cache_scope(&self)->Result<String,Error>{
        let identity=if let Some(p)=&self.config.credential_store{
            let (epoch,session)=crate::credentials::Vault::open(p)?.load(&self.config.provider)?;
            format!("{}|{}|{epoch}",self.config.provider,session.subject)
        }else if let Some(name)=&self.config.cookie_env {
            let value=std::env::var(name).map_err(|_|error(Code::Unauthorized,"configured-cookie-missing"))?;
            format!("{}|cookie|{:x}",self.config.provider,Sha256::digest(value.as_bytes()))
        }else{format!("{}|anonymous",self.config.provider)};
        Ok(format!("{:x}",Sha256::digest(identity.as_bytes())))
    }
    /// Restore only completed, hashed media for the same account generation and quality.
    pub fn cached_stream(&self,entry:&Entry,path:&Path)->Result<Option<PathBuf>,Error>{
        let meta=cache_io_path(&path.with_extension("stream-cache-v1.json")).map_err(io)?;if !meta.try_exists().map_err(io)?{return Ok(None);}
        let bytes=harbor_account_core::storage::read_bounded(&meta,16384).map_err(|_|error(Code::Contract,"stream-cache-read"))?;
        let v=harbor_account_core::strict_json::parse(&bytes,16384).map_err(|_|error(Code::Contract,"stream-cache-json"))?;
        if v["version"].as_u64()!=Some(1){return Err(error(Code::Version,"stream-cache-version"));}
        let cache:Cache=serde_json::from_value(v).map_err(|_|error(Code::Contract,"stream-cache-fields"))?;
        if cache.entry.provider!=entry.provider||cache.entry.track.id!=entry.track.id||cache.entry.quality!=entry.quality||cache.scope!=self.cache_scope()? {return Ok(None);}
        let root=fs::canonicalize(path.parent().ok_or(error(Code::Config,"stream-root"))?).map_err(io)?;
        let file=fs::canonicalize(&cache.path).map_err(|_|error(Code::Contract,"stream-cache-file"))?;
        if file.parent()!=Some(root.as_path())||cache.bytes>self.config.max_media_bytes as u64||cache.sha256.len()!=64{return Err(error(Code::Contract,"stream-cache-origin"));}
        let mut f=fs::File::open(&file).map_err(io)?;
        if f.metadata().map_err(io)?.len()!=cache.bytes{return Err(error(Code::Contract,"stream-cache-length"));}
        let mut hash=Sha256::new();let mut bytes=[0u8;32768];
        loop{let n=f.read(&mut bytes).map_err(io)?;if n==0{break;}hash.update(&bytes[..n]);}
        if format!("{:x}",hash.finalize())!=cache.sha256{return Err(error(Code::Contract,"stream-cache-hash"));}
        Ok(Some(file))
    }
    pub fn open_stream(&self,entry:&Entry,entry_path:&Path,cancel:&Cancel)->Result<Prepared,Error> {
        if entry.provider!=self.config.provider{return Err(error(Code::Provider,"stream-provider"));}
        cancel.check()?;
        let scope=self.cache_scope()?;
        let r=self.resolve(&entry.track.id,entry.quality,cancel)?;
        if r.size.is_some_and(|n|n>self.config.max_media_bytes as u64){return Err(error(Code::TooLarge,"stream-size"));}
        let first=range(&r.url,0,BLOCK-1,0,self.config.timeout_ms,"",cancel)?;
        let (_,_,total)=parse_range(&first.range)?;
        if total>self.config.max_media_bytes as u64||r.size.is_some_and(|n|n!=total){return Err(error(Code::TooLarge,"stream-length"));}
        validate_media(&first.bytes,r.extension)?;
        // A strong validator prevents stitching changed CDN representations together.
        if !first.etag.starts_with('"')||!first.etag.ends_with('"')||first.etag.contains(['\r','\n']){return Err(error(Code::Contract,"stream-strong-etag-required"));}
        let parent=entry_path.parent().ok_or(error(Code::Config,"stream-root"))?;
        fs::create_dir_all(parent).map_err(io)?;
        if self.cache_scope()?!=scope{return Err(error(Code::Busy,"stream-session-changed-during-resolve"));}
        let part=parent.join(format!(".owned-stream-{}-{}.part",std::process::id(),TEMP_ID.fetch_add(1,Ordering::Relaxed)));
        let mut f=fs::OpenOptions::new().create_new(true).read(true).write(true).open(&part).map_err(io)?;
        f.write_all(&first.bytes).map_err(io)?;
        let mut seen=vec![false;total.div_ceil(BLOCK) as usize];seen[0]=true;
        let size=first.bytes.len();
        let source=Source(Arc::new(Inner{url:r.url,total,meta:Mutex::new((None,None)),entry:entry.clone(),entry_path:entry_path.to_owned(),actual:r.actual,scope,client:self.clone(),cache_warning:Mutex::new(None),extension:r.extension,timeout:self.config.timeout_ms,etag:first.etag,cancel:cancel.clone(),unique:AtomicU64::new(size as u64),requests:AtomicU64::new(1),blocks:Mutex::new(Blocks{cache:VecDeque::from([(0,first.bytes)]),seen,part:Some((part,f)),complete:None,failure:None})}));
        let warning=match self.lyrics(&entry.track.id,cancel){
            Ok(Some(doc))=>{
                let bytes=serde_json::to_vec(&doc).map_err(|_|error(Code::Lyrics,"stream-lyrics"))?;
                // Immutable sidecars retain older damaged/future evidence rather than replacing it.
                atomic_write(&entry_path.with_extension("lyrics-v1.json"),&bytes).err().map(|e|e.to_string())
            }
            Ok(None)=>None,Err(e) if e.code==Code::Cancelled=>return Err(e),Err(e)=>Some(e.to_string()),
        };
        Ok(Prepared{source,requested:r.requested,actual:r.actual,lyric_warning:warning})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fresh_test_dir(label:&str)->PathBuf{
        std::env::temp_dir().join(format!("harbor-{label}-{}-{:x}",std::process::id(),CACHE_META_TEMP_ID.fetch_add(1,Ordering::Relaxed)))
    }
    #[test] fn content_range_strictness(){
        assert_eq!(parse_range("bytes 0-99/100").unwrap(),(0,99,100));
        for s in ["bytes 0-100/100","bytes 9-2/100","bytes */100","bytes 0-0/0","bytes 0-1/2 trailing"]{assert!(parse_range(s).is_err(),"{s}");}
    }
    #[test] fn cache_metadata_replace_and_immutable_backup(){
        let root=fresh_test_dir("stream-meta");
        let io_root=cache_io_path(&root).unwrap();
        fs::create_dir_all(&io_root).unwrap();
        let index=root.join("owned.stream-cache-v1.json");
        let backup=root.join("owned.prior-content.json");
        atomic_cache_meta(&index,b"first index",true).unwrap();
        atomic_cache_meta(&backup,b"first index",false).unwrap();
        atomic_cache_meta(&backup,b"first index",false).unwrap();
        assert_eq!(fs::read(cache_io_path(&index).unwrap()).unwrap(),b"first index");
        assert_eq!(fs::read(cache_io_path(&backup).unwrap()).unwrap(),b"first index");
        assert_eq!(atomic_cache_meta(&backup,b"different bytes",false).unwrap_err().kind(),std::io::ErrorKind::AlreadyExists);
        atomic_cache_meta(&index,b"replacement index",true).unwrap();
        assert_eq!(fs::read(cache_io_path(&index).unwrap()).unwrap(),b"replacement index");
        fs::remove_dir_all(io_root).unwrap();
    }
    #[cfg(windows)]
    #[test] fn cache_metadata_atomic_write_supports_long_absolute_paths(){
        let cleanup_root=fresh_test_dir("stream-meta-long");
        let mut root=cleanup_root.clone();
        let cleanup_io=cache_io_path(&cleanup_root).unwrap();
        fs::create_dir_all(&cleanup_io).unwrap();
        for part in 0..4{root=root.join(format!("segment-{part}-{}","x".repeat(72)));}
        let io_root=cache_io_path(&root).unwrap();
        fs::create_dir_all(&io_root).unwrap();
        let index=root.join("owned-stream-cache-entry.stream-cache-v1.json");
        assert!(index.as_os_str().len()>260);
        atomic_cache_meta(&index,b"long path cache metadata",true).unwrap();
        assert_eq!(fs::read(cache_io_path(&index).unwrap()).unwrap(),b"long path cache metadata");
        atomic_cache_meta(&index,b"updated long path metadata",true).unwrap();
        assert_eq!(fs::read(cache_io_path(&index).unwrap()).unwrap(),b"updated long path metadata");
        fs::remove_dir_all(cleanup_io).unwrap();
    }
}
