use super::{deadline, error, Cancel, Code, Error};
use url::Url;
pub(crate) struct Response {
    pub status: u32,
    pub bytes: Vec<u8>,
}

#[cfg(windows)]
pub(crate) fn get(
    url: &Url,
    limit: usize,
    timeout: u32,
    cancel: &Cancel,
) -> Result<Response, Error> {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
        time::Instant,
    };
    use windows_sys::Win32::{Foundation::GetLastError, Networking::WinHttp::*};
    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
    fn handle(raw: *mut c_void) -> Result<Handle, Error> {
        if raw.is_null() {
            Err(last())
        } else {
            Ok(Handle(raw))
        }
    }
    fn last() -> Error {
        let n = unsafe { GetLastError() };
        let mut e = error(
            if n == 12002 {
                Code::Timeout
            } else {
                Code::Network
            },
            "winhttp",
        );
        e.status = Some(n);
        e
    }
    fn ok(value: i32) -> Result<(), Error> {
        if value == 0 {
            Err(last())
        } else {
            Ok(())
        }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    let start = Instant::now();
    deadline(start, timeout, cancel)?;
    unsafe {
        let agent = wide("HarborDesk-Media47/1.0");
        let access = if matches!(url.host_str(), Some("127.0.0.1" | "[::1]")) {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let session = handle(WinHttpOpen(agent.as_ptr(), access, null(), null(), 0))?;
        ok(WinHttpSetTimeouts(
            session.0,
            timeout as i32,
            timeout as i32,
            timeout as i32,
            timeout as i32,
        ))?;
        let host = wide(
            url.host_str()
                .ok_or(error(Code::Config, "host"))?
                .trim_matches(['[', ']']),
        );
        let conn = handle(WinHttpConnect(
            session.0,
            host.as_ptr(),
            url.port_or_known_default()
                .ok_or(error(Code::Config, "port"))?,
            0,
        ))?;
        let verb = wide("GET");
        let object = wide(&url[url::Position::BeforePath..url::Position::AfterQuery]);
        let request = handle(WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            object.as_ptr(),
            null(),
            null(),
            null(),
            if url.scheme() == "https" {
                WINHTTP_FLAG_SECURE
            } else {
                0
            },
        ))?;
        // Credentials never leak to redirects or the OS's implicit login store.
        let disable =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        ok(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        ))?;
        let headers = wide("Accept: */*\r\nAccept-Encoding: identity\r\n");
        deadline(start, timeout, cancel)?;
        ok(WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            u32::MAX,
            null(),
            0,
            0,
            0,
        ))?;
        ok(WinHttpReceiveResponse(request.0, null_mut()))?;
        deadline(start, timeout, cancel)?;
        let mut status = 0u32;
        let mut size = 4;
        ok(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            null_mut(),
        ))?;
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 32768];
        loop {
            deadline(start, timeout, cancel)?;
            let mut read = 0;
            ok(WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            ))?;
            if read == 0 {
                break;
            }
            if bytes.len() + read as usize > limit {
                return Err(error(Code::TooLarge, "http-body"));
            }
            bytes.extend_from_slice(&chunk[..read as usize]);
        }
        deadline(start, timeout, cancel)?;
        Ok(Response { status, bytes })
    }
}
#[cfg(not(windows))]
pub(crate) fn get(_: &Url, _: usize, _: u32, _: &Cancel) -> Result<Response, Error> {
    Err(error(Code::Config, "Windows-WinHTTP-required"))
}
