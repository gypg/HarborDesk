//! Minimal WinHTTP GET used for place search and forecasts.
//! No proxy override, no credentials, no cookies, no client location.

use crate::model::FetchError;
use std::fmt;
use std::time::Duration;

pub const USER_AGENT: &str = "HarborDesk-Weather-Panel/0.1 (WinHTTP; Windows desktop)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    Timeout,
    Status(u16),
    Unavailable,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("请求超时"),
            Self::Status(code) => write!(f, "HTTP {code}"),
            Self::Unavailable => f.write_str("WinHTTP 连接失败"),
        }
    }
}

pub trait Transport {
    /// Performs one bounded HTTPS GET. `deadline` includes DNS, connect, send
    /// and the complete read; callers never rely on a per-operation timeout.
    fn get(&self, url: &str, limit: usize, deadline: Duration) -> Result<Vec<u8>, TransportError>;
}

pub struct WinHttp;

impl Transport for WinHttp {
    fn get(&self, url: &str, limit: usize, deadline: Duration) -> Result<Vec<u8>, TransportError> {
        #[cfg(windows)]
        {
            imp::get(url, limit, deadline)
        }
        #[cfg(not(windows))]
        {
            let _ = (url, limit, deadline);
            Err(TransportError::Unavailable)
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{TransportError, USER_AGENT};
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn remaining(deadline: Instant) -> Result<u32, TransportError> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(TransportError::Timeout);
        }
        Ok(left.as_millis().clamp(1, i32::MAX as u128) as u32)
    }

    fn status(request: *mut c_void) -> Result<u16, TransportError> {
        let mut code: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut code as *mut u32).cast(),
                &mut size,
                null_mut(),
            )
        };
        if ok == 0 {
            Err(TransportError::Unavailable)
        } else {
            Ok(code as u16)
        }
    }

    pub(super) fn get(
        url: &str,
        limit: usize,
        deadline: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        let deadline = Instant::now() + deadline;
        let (https, rest) = url
            .strip_prefix("https://")
            .map(|rest| (true, rest))
            .or_else(|| url.strip_prefix("http://").map(|rest| (false, rest)))
            .ok_or(TransportError::Unavailable)?;
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (
                host,
                port.parse::<u16>()
                    .map_err(|_| TransportError::Unavailable)?,
            ),
            None => (authority, if https { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(TransportError::Unavailable);
        }
        let agent = wide(USER_AGENT);
        // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY honors the user's own proxy setting.
        let session = Handle(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        });
        if session.0.is_null() {
            return Err(TransportError::Unavailable);
        }
        let connect = Handle(unsafe { WinHttpConnect(session.0, wide(host).as_ptr(), port, 0) });
        if connect.0.is_null() {
            return Err(TransportError::Unavailable);
        }
        let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
        let verb = wide("GET");
        let target = wide(path);
        let request = Handle(unsafe {
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        });
        if request.0.is_null() {
            return Err(TransportError::Unavailable);
        }
        let timeout = remaining(deadline)?;
        unsafe {
            WinHttpSetTimeouts(
                request.0,
                timeout as i32,
                timeout as i32,
                timeout as i32,
                timeout as i32,
            );
        }
        let headers = wide("Accept: application/json\r\nAccept-Encoding: identity\r\n");
        let sent = unsafe {
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                u32::MAX,
                std::ptr::null(),
                0,
                0,
                0,
            )
        };
        if sent == 0 {
            return Err(classify());
        }
        if unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0 {
            return Err(classify());
        }
        let code = status(request.0)?;
        if !(200..=299).contains(&code) {
            return Err(TransportError::Status(code));
        }
        let mut body = Vec::new();
        loop {
            let wait = remaining(deadline)?;
            unsafe {
                WinHttpSetTimeouts(
                    request.0,
                    wait as i32,
                    wait as i32,
                    wait as i32,
                    wait as i32,
                );
            }
            let mut available: u32 = 0;
            if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
                return Err(classify());
            }
            if available == 0 {
                break;
            }
            let take = (available as usize).min(limit.saturating_sub(body.len()) + 1);
            let mut chunk = vec![0u8; take];
            let mut read: u32 = 0;
            if unsafe {
                WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), take as u32, &mut read)
            } == 0
            {
                return Err(classify());
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return Err(TransportError::Unavailable);
            }
        }
        Ok(body)
    }

    fn classify() -> TransportError {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        match code {
            ERROR_WINHTTP_TIMEOUT | 1460 => TransportError::Timeout,
            _ => TransportError::Unavailable,
        }
    }
}

pub fn fetch_json(
    transport: &dyn Transport,
    url: &str,
    limit: usize,
    deadline: Duration,
) -> Result<serde_json::Value, FetchError> {
    let bytes = transport
        .get(url, limit, deadline)
        .map_err(|error| match error {
            TransportError::Timeout => FetchError::Timeout,
            TransportError::Status(code) => FetchError::Http(code),
            TransportError::Unavailable => FetchError::Network("WinHTTP 请求失败".to_owned()),
        })?;
    if bytes.len() > limit {
        return Err(FetchError::TooLarge);
    }
    serde_json::from_slice(&bytes).map_err(|e| FetchError::BadData(format!("JSON：{e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake {
        body: Result<&'static [u8], TransportError>,
        calls: Mutex<u32>,
    }

    impl Transport for Fake {
        fn get(
            &self,
            _url: &str,
            limit: usize,
            _deadline: Duration,
        ) -> Result<Vec<u8>, TransportError> {
            *self.calls.lock().unwrap() += 1;
            match self.body {
                Ok(bytes) if bytes.len() > limit => Ok(bytes[..limit + 1].to_vec()),
                Ok(bytes) => Ok(bytes.to_vec()),
                Err(error) => Err(error),
            }
        }
    }

    #[test]
    fn json_errors_are_classified() {
        let timeout = Fake {
            body: Err(TransportError::Timeout),
            calls: Mutex::new(0),
        };
        let error = fetch_json(
            &timeout,
            "https://example.invalid",
            1024,
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(error, FetchError::Timeout);

        let broken = Fake {
            body: Ok(b"{ nope"),
            calls: Mutex::new(0),
        };
        assert!(matches!(
            fetch_json(
                &broken,
                "https://example.invalid",
                1024,
                Duration::from_secs(1)
            ),
            Err(FetchError::BadData(_))
        ));

        let huge = Fake {
            body: Ok(b"[]"),
            calls: Mutex::new(0),
        };
        assert_eq!(
            fetch_json(&huge, "https://example.invalid", 1, Duration::from_secs(1)).unwrap_err(),
            FetchError::TooLarge
        );
    }
}
