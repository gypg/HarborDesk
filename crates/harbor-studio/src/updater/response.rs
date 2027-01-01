use super::{parse_release_feed, ReleaseInfo};

#[derive(Debug)]
pub(super) enum FetchError {
    Transport(String),
    Invalid(&'static str),
    Http(&'static str, u32),
    WinHttp(&'static str, u32),
}

impl FetchError {
    #[cfg(windows)]
    pub(super) fn last(stage: &'static str) -> Self {
        Self::WinHttp(stage, unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        })
    }

    pub(super) fn diagnostic(&self) -> String {
        match self {
            Self::Transport(_) => "地址或网络通道不可用".into(),
            Self::Invalid(reason) => (*reason).into(),
            Self::Http(stage, status) => format!("{stage}（HTTP {status}）"),
            Self::WinHttp(stage, 12002) => format!("{stage}（WinHTTP 12002 超时）"),
            Self::WinHttp(stage, code) => format!("{stage}（WinHTTP {code}）"),
        }
    }
}

impl From<String> for FetchError {
    fn from(message: String) -> Self {
        Self::Transport(message)
    }
}

impl From<&'static str> for FetchError {
    fn from(reason: &'static str) -> Self {
        Self::Invalid(reason)
    }
}

impl From<FetchError> for String {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Transport(message) => message,
            _ => error.diagnostic(),
        }
    }
}

pub(super) fn tag_assets(
    bytes: &[u8],
    tag: &str,
    include_prerelease: bool,
    official: bool,
) -> Result<ReleaseInfo, FetchError> {
    let raw = String::from_utf8_lossy(bytes);
    let release = parse_release_feed(&raw, include_prerelease, official)
        .map_err(|_| "发布清单格式无效")?
        .ok_or("没有适用的发布版本")?;
    if release.tag_name != tag {
        return Err("返回的版本标签不匹配".into());
    }
    if !release.has_download() {
        return Err("缺少更新包或校验清单".into());
    }
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_only_uses_protocol_facts() {
        let message = "https://local.invalid/app?source=private-test\n自定义代理";
        let error = FetchError::from(message.to_owned());
        assert_eq!(error.diagnostic(), "地址或网络通道不可用");
        assert_eq!(String::from(error), message);
        assert_eq!(
            FetchError::WinHttp("读取失败", 12002).diagnostic(),
            "读取失败（WinHTTP 12002 超时）"
        );
    }

    #[test]
    fn tag_lookup_distinguishes_invalid_stale_and_incomplete_results() {
        let valid = br#"{"tag_name":"v1.2.0","assets":[
            {"name":"HarborDock.exe","browser_download_url":"https://example.invalid/app"},
            {"name":"SHA256SUMS.txt","browser_download_url":"https://example.invalid/sums"}
        ]}"#;
        let read = |body| tag_assets(body, "v1.2.0", false, false);
        assert!(read(valid).unwrap().official_checksums.is_none());
        for (body, expected) in [
            (b"not-json".as_slice(), "发布清单格式无效"),
            (b"[]", "没有适用的发布版本"),
            (br#"{"tag_name":"v1.1.0"}"#, "返回的版本标签不匹配"),
            (br#"{"tag_name":"v1.2.0"}"#, "缺少更新包或校验清单"),
        ] {
            assert_eq!(read(body).unwrap_err().diagnostic(), expected);
        }
    }

    #[cfg(windows)]
    #[test]
    fn tag_http_failures_keep_status_without_echoing_the_request() {
        use super::super::{http_get_buffer, tests::serve_once, UpdateTransport};
        for status in [403, 429] {
            let url = serve_once(&format!("{status} Denied"), b"private-test");
            let failure = http_get_buffer(
                &format!("{url}?source=private-test"),
                4096,
                &UpdateTransport::DirectNoProxy,
                2000,
                None,
            )
            .err()
            .unwrap();
            assert_eq!(
                failure.diagnostic(),
                format!("更新请求未成功（HTTP {status}）")
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn stalled_range_records_the_winhttp_timeout() {
        use super::super::{http_get_buffer, ByteRange, UpdateTransport};
        use std::io::{Read, Write};
        use std::{net::TcpListener, sync::mpsc, thread, time::Duration};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/partial", listener.local_addr().unwrap());
        let (finish, wait) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut header = [0u8; 4096];
            assert!(stream.read(&mut header).unwrap() > 0);
            stream
                .write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-1/2\r\nContent-Length: 2\r\nConnection: close\r\n\r\nA")
                .unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(10));
        });
        let range = ByteRange {
            start: 0,
            total: 2,
            stopped: &|| false,
            receive: None,
        };
        let started = std::time::Instant::now();
        let failure = http_get_buffer(&url, 2, &UpdateTransport::DirectNoProxy, 2000, Some(range))
            .err()
            .unwrap();
        let _ = finish.send(());
        server.join().unwrap();
        assert!(
            matches!(failure, FetchError::WinHttp(_, 12002)),
            "{failure:?} after {:?}",
            started.elapsed()
        );
    }
}
