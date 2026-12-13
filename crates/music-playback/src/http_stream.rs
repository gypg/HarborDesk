//! Read-only COM stream. Each clone owns its cursor; all share bounded ranges and cancellation.
use harbor_online_music::stream::Source;
use std::sync::Mutex;
use windows::{core::{implement,ComObject,Ref,HRESULT},Win32::{Foundation::{E_ABORT,E_FAIL,E_INVALIDARG,E_NOTIMPL,E_POINTER,S_FALSE,S_OK,STG_E_ACCESSDENIED},System::Com::*}};

#[implement(IStream)]
struct HttpStream {source:Source,cursor:Mutex<u64>}
impl ISequentialStream_Impl for HttpStream_Impl {
    fn Read(&self,pv:*mut std::ffi::c_void,cb:u32,read:*mut u32)->HRESULT {
        if !read.is_null(){unsafe{*read=0;}}
        if cb==0{return S_OK;}
        if pv.is_null(){return E_POINTER;}
        if cb>16*1024*1024{return E_INVALIDARG;}
        let mut cursor=self.cursor.lock().unwrap_or_else(|e|e.into_inner());
        let out=unsafe{std::slice::from_raw_parts_mut(pv.cast::<u8>(),cb as usize)};
        match self.source.read_at(*cursor,out){
            Ok(n)=>{*cursor+=n as u64;if !read.is_null(){unsafe{*read=n as u32;}}if n==cb as usize{S_OK}else{S_FALSE}}
            Err(e)=>if e.code==harbor_online_music::Code::Cancelled{E_ABORT}else{E_FAIL},
        }
    }
    fn Write(&self,_:*const std::ffi::c_void,_:u32,written:*mut u32)->HRESULT {
        if !written.is_null(){unsafe{*written=0;}}STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for HttpStream_Impl {
    fn Seek(&self,offset:i64,origin:STREAM_SEEK,result:*mut u64)->windows::core::Result<()> {
        let mut cursor=self.cursor.lock().unwrap_or_else(|e|e.into_inner());
        let base=match origin{STREAM_SEEK_SET=>0,STREAM_SEEK_CUR=>*cursor,STREAM_SEEK_END=>self.source.length(),_=>return Err(E_INVALIDARG.into())};
        let pos=base as i128+offset as i128;
        if pos<0||pos>self.source.length() as i128{return Err(E_INVALIDARG.into());}
        *cursor=pos as u64;if !result.is_null(){unsafe{*result=*cursor;}}Ok(())
    }
    fn SetSize(&self,_:u64)->windows::core::Result<()>{Err(STG_E_ACCESSDENIED.into())}
    fn CopyTo(&self,_:Ref<IStream>,_:u64,_:*mut u64,_:*mut u64)->windows::core::Result<()>{Err(E_NOTIMPL.into())}
    fn Commit(&self,_:&STGC)->windows::core::Result<()>{Ok(())}
    fn Revert(&self)->windows::core::Result<()>{Err(E_NOTIMPL.into())}
    fn LockRegion(&self,_:u64,_:u64,_:&LOCKTYPE)->windows::core::Result<()>{Err(E_NOTIMPL.into())}
    fn UnlockRegion(&self,_:u64,_:u64,_:u32)->windows::core::Result<()>{Err(E_NOTIMPL.into())}
    fn Stat(&self,state:*mut STATSTG,flags:&STATFLAG)->windows::core::Result<()> {
        if state.is_null(){return Err(E_POINTER.into());}
        if *flags!=STATFLAG_DEFAULT&&*flags!=STATFLAG_NONAME{return Err(E_INVALIDARG.into());}
        unsafe{*state=STATSTG::default();(*state).r#type=STGTY_STREAM.0 as u32;(*state).cbSize=self.source.length();(*state).grfMode=STGM_READ;}Ok(())
    }
    fn Clone(&self)->windows::core::Result<IStream>{
        let cursor=*self.cursor.lock().unwrap_or_else(|e|e.into_inner());
        Ok(ComObject::new(HttpStream{source:self.source.clone(),cursor:Mutex::new(cursor)}).to_interface())
    }
}
pub(super) fn create(source:Source)->IStream {ComObject::new(HttpStream{source,cursor:Mutex::new(0)}).to_interface()}
