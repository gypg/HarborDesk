//! Native loopback callback receiver for a redirect URI registered by the server owner.
use crate::{
    config::{Config, Url},
    Error, Result,
};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};
pub struct Receiver {
    listener: TcpListener,
    redirect: String,
    authority: String,
}
impl Receiver {
    pub fn bind(c: &Config) -> Result<Option<Self>> {
        if !c.redirect_uri.starts_with("http://") {
            return Ok(None);
        }
        let url = Url::parse(&c.redirect_uri)?;
        if !url.loopback() || url.path != "/callback" {
            return Err(Error::InvalidConfig);
        }
        let listener =
            TcpListener::bind(("127.0.0.1", url.port)).map_err(|_| Error::CallbackInvalid)?;
        listener
            .set_nonblocking(true)
            .map_err(|_| Error::CallbackInvalid)?;
        Ok(Some(Self {
            listener,
            redirect: c.redirect_uri.clone(),
            authority: format!("127.0.0.1:{}", url.port),
        }))
    }
    pub fn receive(&self, wait: Duration) -> Result<Option<String>> {
        let started = Instant::now();
        loop {
            match self.listener.accept() {
                Ok((mut stream, peer)) => {
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(|_| Error::CallbackInvalid)?;
                    let result = self.read(&mut stream);
                    let (status, body) = if result.is_ok() {
                        (
                            "200 OK",
                            "登录回调已交给 HarborDock，请回到账号面板查看结果。",
                        )
                    } else {
                        ("400 Bad Request", "回调格式错误。")
                    };
                    let response=format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'\r\n\r\n{body}",body.len());
                    let _ = stream.write_all(response.as_bytes());
                    if let Ok(uri) = result {
                        return Ok(Some(uri));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(Error::CallbackInvalid),
            }
            if started.elapsed() >= wait {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn read(&self, stream: &mut TcpStream) -> Result<String> {
        let mut data = Vec::new();
        let mut buffer = [0u8; 2048];
        while !data.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream
                .read(&mut buffer)
                .map_err(|_| Error::CallbackInvalid)?;
            if n == 0 || data.len() + n > 12288 {
                return Err(Error::CallbackInvalid);
            }
            data.extend_from_slice(&buffer[..n]);
        }
        let header = std::str::from_utf8(&data).map_err(|_| Error::CallbackInvalid)?;
        let mut lines = header.split("\r\n");
        let request: Vec<_> = lines
            .next()
            .ok_or(Error::CallbackInvalid)?
            .split(' ')
            .collect();
        if request.len() != 3
            || request[0] != "GET"
            || !matches!(request[2], "HTTP/1.1" | "HTTP/1.0")
            || !request[1].starts_with("/callback?")
            || request[1].len() > 8192
        {
            return Err(Error::CallbackInvalid);
        }
        let mut host = None;
        for line in lines.take_while(|l| !l.is_empty()) {
            let (k, v) = line.split_once(':').ok_or(Error::CallbackInvalid)?;
            if k.eq_ignore_ascii_case("host") {
                if host.replace(v.trim()).is_some() {
                    return Err(Error::CallbackInvalid);
                }
            }
            if k.eq_ignore_ascii_case("transfer-encoding")
                || (k.eq_ignore_ascii_case("content-length") && v.trim() != "0")
            {
                return Err(Error::CallbackInvalid);
            }
        }
        if host != Some(self.authority.as_str()) {
            return Err(Error::CallbackInvalid);
        }
        Ok(format!(
            "{}?{}",
            self.redirect,
            request[1].split_once('?').unwrap().1
        ))
    }
}
