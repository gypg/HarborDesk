use crate::{FetchContext, Offer};
use harbor_update_installer::{prepare, safe_directory, Prepared};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub trait Downloader: Send + Sync + 'static {
    fn transfer(
        &self,
        offer: &Offer,
        context: &FetchContext,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u64, String>;
}
pub struct SystemDownloader;
impl Downloader for SystemDownloader {
    fn transfer(
        &self,
        offer: &Offer,
        context: &FetchContext,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u64, String> {
        #[cfg(windows)]
        {
            crate::http::download(offer.portable(), context, sink)
        }
        #[cfg(not(windows))]
        {
            let _ = (offer, context, sink);
            Err("download requires Windows".into())
        }
    }
}
pub fn download_prepare(
    offer: &Offer,
    cache: &Path,
    context: &FetchContext,
    port: &dyn Downloader,
    progress: &AtomicU64,
) -> Result<Prepared, String> {
    safe_directory(cache)?;
    let part = cache.join(format!(
        "HarborUpdate-{}.part",
        harbor_update_installer::nonce()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut count = 0u64;
        let received = port.transfer(offer, context, &mut |bytes| {
            context.remaining().map_err(|e| e.to_string())?;
            count = count
                .checked_add(bytes.len() as u64)
                .ok_or("download length overflow")?;
            if count > harbor_update_installer::MAX_PACKAGE_BYTES {
                return Err("download exceeds 256 MiB".into());
            }
            file.write_all(bytes).map_err(|e| e.to_string())?;
            hash.update(bytes);
            progress.store(count, Ordering::Release);
            Ok(())
        })?;
        context.remaining().map_err(|e| e.to_string())?;
        if received != count || format!("{:x}", hash.finalize()) != offer.portable().sha256() {
            return Err("download SHA-256/length mismatch".into());
        }
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        context.remaining().map_err(|e| e.to_string())?;
        let prepared = prepare(&part, offer, cache)?;
        if let Err(e) = context.remaining() {
            prepared.remove_owned_stage()?;
            return Err(e.to_string());
        }
        Ok(prepared)
    })();
    let cleanup = fs::remove_file(&part);
    match (result, cleanup) {
        (Ok(prepared), Err(e)) => {
            let stage_cleanup = prepared.remove_owned_stage();
            Err(format!(
                "download partial cleanup failed: {e}; stage cleanup: {stage_cleanup:?}"
            ))
        }
        (Err(error), Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{error}; download partial cleanup failed: {e}"))
        }
        (result, _) => result,
    }
}

#[derive(Debug)]
pub enum DownloadState {
    Idle,
    Downloading,
    Ready(Prepared),
    Failed(String),
    HandedOff(PathBuf),
    Closed,
}
struct Active {
    context: FetchContext,
    receiver: Receiver<Result<Prepared, String>>,
    _worker: JoinHandle<()>,
}
pub struct DownloadController {
    pub state: DownloadState,
    port: Arc<dyn Downloader>,
    active: Option<Active>,
    pub progress: Arc<AtomicU64>,
}
impl DownloadController {
    pub fn new(port: Arc<dyn Downloader>) -> Self {
        Self {
            state: DownloadState::Idle,
            port,
            active: None,
            progress: Arc::new(AtomicU64::new(0)),
        }
    }
    pub fn start_explicit(&mut self, offer: Offer, cache: PathBuf) -> bool {
        if matches!(
            self.state,
            DownloadState::Downloading | DownloadState::Closed | DownloadState::HandedOff(_)
        ) {
            return false;
        }
        self.discard_ready();
        let context = FetchContext::new(DOWNLOAD_TIMEOUT);
        let worker_context = context.clone();
        let port = self.port.clone();
        let progress = self.progress.clone();
        progress.store(0, Ordering::Release);
        let (sender, receiver) = mpsc::sync_channel(1);
        match thread::Builder::new()
            .name("harbor-update-download".into())
            .spawn(move || {
                let result =
                    download_prepare(&offer, &cache, &worker_context, port.as_ref(), &progress);
                if let Err(mpsc::SendError(Ok(prepared))) = sender.send(result) {
                    let _ = prepared.remove_owned_stage();
                }
            }) {
            Ok(worker) => {
                self.active = Some(Active {
                    context,
                    receiver,
                    _worker: worker,
                });
                self.state = DownloadState::Downloading;
                true
            }
            Err(e) => {
                self.state = DownloadState::Failed(e.to_string());
                false
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        let result = match active.receiver.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("download worker unavailable".into()),
        };
        self.active.take();
        self.state = match result {
            Ok(p) => DownloadState::Ready(p),
            Err(e) => DownloadState::Failed(e),
        };
        true
    }
    pub fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            active.context.cancel();
        }
        self.discard_ready();
        if !matches!(
            self.state,
            DownloadState::Closed | DownloadState::HandedOff(_)
        ) {
            self.state = DownloadState::Failed("下载已取消".into());
        }
    }
    fn discard_ready(&mut self) {
        if let DownloadState::Ready(p) = &self.state {
            if let Err(e) = p.remove_owned_stage() {
                self.state = DownloadState::Failed(format!("staging cleanup failed: {e}"));
            }
        }
    }
    #[cfg(windows)]
    pub fn install_explicit(&mut self, target: &Path) -> Result<PathBuf, String> {
        let DownloadState::Ready(prepared) = &self.state else {
            return Err("no verified package ready".into());
        };
        let plan = harbor_update_installer::InstallPlan::new(target, prepared.clone())?;
        let result = harbor_update_installer::launch_helper(&plan)?;
        self.state = DownloadState::HandedOff(result.clone());
        Ok(result)
    }
    pub fn close(&mut self) {
        if let Some(active) = self.active.take() {
            active.context.cancel();
        }
        self.discard_ready();
        self.state = DownloadState::Closed;
    }
}
impl Drop for DownloadController {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Instant,
    };
    struct Loop(u16);
    impl Downloader for Loop {
        fn transfer(
            &self,
            _: &Offer,
            c: &FetchContext,
            s: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<u64, String> {
            crate::http::loopback(self.0, c, s)
        }
    }
    fn server(reply: Vec<u8>, delay: Duration) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let worker = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let end = Instant::now() + Duration::from_secs(3);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_secs(1)))
                            .unwrap();
                        let mut b = [0; 4096];
                        let _ = stream.read(&mut b);
                        thread::sleep(delay);
                        let _ = stream.write_all(&reply);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() > end {
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (port, worker)
    }
    fn offer(hash: &str) -> Offer {
        match harbor_update_catalog::evaluate(format!(r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.39","artifact_commit":"{}","portable_sha256":"{hash}","source_sha256":"{}"}}"#,"a".repeat(40),"b".repeat(64)).as_bytes(),"0.6.0-preview.38").unwrap(){crate::Assessment::Newer(o)=>o,_=>panic!()}
    }
    fn request(reply: &[u8], delay: Duration, timeout: Duration, cancel: bool) -> String {
        let root = std::env::temp_dir().join(format!(
            "HarborDownload-{}",
            harbor_update_installer::nonce()
        ));
        fs::create_dir(&root).unwrap();
        let (port, worker) = server(reply.into(), delay);
        let context = FetchContext::new(timeout);
        let copy = context.clone();
        let canceler = cancel.then(|| {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                copy.cancel();
            })
        });
        let started = Instant::now();
        let error = download_prepare(
            &offer(&"a".repeat(64)),
            &root,
            &context,
            &Loop(port),
            &AtomicU64::new(0),
        )
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(3));
        worker.join().unwrap();
        if let Some(c) = canceler {
            c.join().unwrap();
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
        println!("loopback error: {error}");
        error
    }
    #[test]
    fn actual_http_failure_redirect_and_oversize() {
        for (reply,expected) in [(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n".as_slice(),"503"),(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/private\r\nContent-Length: 0\r\n\r\n","redirect"),(b"HTTP/1.1 200 OK\r\nContent-Length: 268435457\r\n\r\n","bound")]{assert!(request(reply,Duration::ZERO,Duration::from_secs(2),false).contains(expected));}
    }
    #[test]
    fn actual_http_truncated_and_hash_mismatch_cleanup() {
        let e = request(
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc",
            Duration::ZERO,
            Duration::from_secs(2),
            false,
        );
        assert!(!e.is_empty());
        assert!(request(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc",
            Duration::ZERO,
            Duration::from_secs(2),
            false
        )
        .contains("SHA-256"));
    }
    #[test]
    fn actual_http_cancel_and_overall_timeout_cleanup() {
        assert!(request(
            b"",
            Duration::from_millis(300),
            Duration::from_secs(2),
            true
        )
        .contains("取消"));
        assert!(request(
            b"",
            Duration::from_millis(300),
            Duration::from_millis(80),
            false
        )
        .contains("超时"));
    }
}
