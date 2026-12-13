//! Bounded WinHTTP transport; active requests are aborted by the shared cancellation lease.
use super::{deadline, error, Cancel, Code, Error};
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};
use url::Url;
pub(crate) struct Active(AtomicUsize);
impl Active {
    pub(crate) fn close(&self) {
        let h = self.0.swap(0, Ordering::AcqRel);
        #[cfg(windows)]
        if h != 0 { unsafe { windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(h as _); } }
    }
}
impl Drop for Active { fn drop(&mut self) { self.close(); } }
pub(crate) struct Response {
    pub status: u32,
    pub bytes: Vec<u8>,
    pub range: String,
    pub etag: String,
}
pub(crate) fn get(url:&Url,limit:usize,timeout:u32,cancel:&Cancel)->Result<Response,Error> {
    request(url,"GET",&[],&[],limit,timeout,cancel)
}
#[cfg(windows)]
pub(crate) fn request(url:&Url,method:&str,headers:&[(&str,String)],body:&[u8],limit:usize,timeout:u32,cancel:&Cancel)->Result<Response,Error> {
    use std::{ffi::c_void,ptr::{null,null_mut},time::Instant};
    use windows_sys::Win32::{Foundation::GetLastError,Networking::WinHttp::*};
    struct Handle(*mut c_void);
    impl Drop for Handle { fn drop(&mut self) { unsafe { WinHttpCloseHandle(self.0); } } }
    fn last(cancel:&Cancel)->Error {
        if let Err(e)=cancel.check() { return e; }
        let n=unsafe{GetLastError()};let mut e=error(if n==12002{Code::Timeout}else{Code::Network},"winhttp");e.status=Some(n);e
    }
    fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
    let ok=|v:i32|if v==0{Err(last(cancel))}else{Ok(())};
    let handle=|h:*mut c_void|if h.is_null(){Err(last(cancel))}else{Ok(Handle(h))};
    let start=Instant::now();deadline(start,timeout,cancel)?;
    unsafe {
        let agent=wide("HarborDesk-Music50/1.0");
        let local=matches!(url.host_str(),Some("127.0.0.1"|"[::1]"));
        let session=handle(WinHttpOpen(agent.as_ptr(),if local{WINHTTP_ACCESS_TYPE_NO_PROXY}else{WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY},null(),null(),0))?;
        ok(WinHttpSetTimeouts(session.0,timeout as i32,timeout as i32,timeout as i32,timeout as i32))?;
        let host=wide(url.host_str().ok_or(error(Code::Config,"host"))?.trim_matches(['[',']']));
        let conn=handle(WinHttpConnect(session.0,host.as_ptr(),url.port_or_known_default().ok_or(error(Code::Config,"port"))?,0))?;
        let verb=wide(method);let path=wide(&url[url::Position::BeforePath..url::Position::AfterQuery]);
        let raw=WinHttpOpenRequest(conn.0,verb.as_ptr(),path.as_ptr(),null(),null(),null(),if url.scheme()=="https"{WINHTTP_FLAG_SECURE}else{0});
        if raw.is_null(){return Err(last(cancel));}
        let active=Arc::new(Active(AtomicUsize::new(raw as usize)));cancel.register(&active)?;
        let disable=WINHTTP_DISABLE_REDIRECTS|WINHTTP_DISABLE_COOKIES|WINHTTP_DISABLE_AUTHENTICATION;
        ok(WinHttpSetOption(raw,WINHTTP_OPTION_DISABLE_FEATURE,(&disable as *const u32).cast(),4))?;
        let mut text=String::from("Accept: */*\r\nAccept-Encoding: identity\r\n");
        for (k,v) in headers {
            if k.is_empty()||!k.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')||v.contains(['\r','\n','\0']){return Err(error(Code::Config,"http-headers"));}
            text.push_str(k);text.push_str(": ");text.push_str(v);text.push_str("\r\n");
        }
        let text=wide(&text);deadline(start,timeout,cancel)?;
        ok(WinHttpSendRequest(raw,text.as_ptr(),u32::MAX,if body.is_empty(){null()}else{body.as_ptr().cast()},body.len() as u32,body.len() as u32,0))?;
        ok(WinHttpReceiveResponse(raw,null_mut()))?;deadline(start,timeout,cancel)?;
        let mut status=0u32;let mut size=4;
        ok(WinHttpQueryHeaders(raw,WINHTTP_QUERY_STATUS_CODE|WINHTTP_QUERY_FLAG_NUMBER,null(),(&mut status as *mut u32).cast(),&mut size,null_mut()))?;
        let header=|name:u32|->String{
            let mut data=[0u16;4096];let mut n=(data.len()*2) as u32;
            if WinHttpQueryHeaders(raw,name,null(),data.as_mut_ptr().cast(),&mut n,null_mut())==0 {String::new()}
            else {String::from_utf16_lossy(&data[..n as usize/2]).trim_end_matches('\0').to_owned()}
        };
        let range=header(WINHTTP_QUERY_CONTENT_RANGE);let etag=header(WINHTTP_QUERY_ETAG);let encoding=header(WINHTTP_QUERY_CONTENT_ENCODING);
        if !encoding.is_empty()&&encoding!="identity" {return Err(error(Code::Contract,"content-encoding"));}
        let length=header(WINHTTP_QUERY_CONTENT_LENGTH);
        let declared=if length.is_empty(){None}else{Some(length.parse::<usize>().map_err(|_|error(Code::Contract,"content-length"))?)};
        if declared.is_some_and(|n|n>limit){return Err(error(Code::TooLarge,"http-length"));}
        let mut bytes=Vec::new();let mut chunk=[0u8;32768];
        loop {
            deadline(start,timeout,cancel)?;let mut got=0;
            ok(WinHttpReadData(raw,chunk.as_mut_ptr().cast(),chunk.len() as u32,&mut got))?;
            if got==0{break;}
            if bytes.len()+got as usize>limit{return Err(error(Code::TooLarge,"http-body"));}
            bytes.extend_from_slice(&chunk[..got as usize]);
        }
        deadline(start,timeout,cancel)?;
        if declared.is_some_and(|n|n!=bytes.len()){return Err(error(Code::Contract,"http-truncated"));}
        Ok(Response{status,bytes,range,etag})
    }
}
#[cfg(not(windows))]
pub(crate) fn request(_: &Url,_:&str,_:&[(&str,String)],_:&[u8],_:usize,_:u32,_:&Cancel)->Result<Response,Error>{Err(error(Code::Config,"Windows-WinHTTP-required"))}
