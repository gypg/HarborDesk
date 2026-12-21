use crate::{FetchContext, Offer};
use harbor_update_installer::{atomic_json, prepare, safe_directory, Prepared};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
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

#[derive(Clone, Debug, Default)]
pub struct ResumeRequest {
    pub offset: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StreamStart {
    pub resumed: bool,
    pub total_length: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StreamResult {
    pub bytes_written: u64,
    pub total_length: Option<u64>,
    pub resumed: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

pub enum TransferEvent<'a> {
    Start(StreamStart),
    Chunk(&'a [u8]),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResumeMeta {
    schema: u32,
    version: String,
    commit: String,
    expected_sha256: String,
    url: String,
    bytes_received: u64,
    total_length: Option<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
}

pub trait Downloader: Send + Sync + 'static {
    fn transfer(
        &self,
        offer: &Offer,
        context: &FetchContext,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u64, String>;

    fn supports_resume(&self) -> bool {
        false
    }

    fn transfer_resumable(
        &self,
        offer: &Offer,
        _resume: &ResumeRequest,
        context: &FetchContext,
        on_event: &mut dyn FnMut(TransferEvent<'_>) -> Result<(), String>,
    ) -> Result<StreamResult, String> {
        on_event(TransferEvent::Start(StreamStart {
            resumed: false,
            total_length: None,
            etag: None,
            last_modified: None,
        }))?;
        let bytes_written = self.transfer(offer, context, &mut |chunk| {
            on_event(TransferEvent::Chunk(chunk))
        })?;
        Ok(StreamResult {
            bytes_written,
            total_length: Some(bytes_written),
            resumed: false,
            etag: None,
            last_modified: None,
        })
    }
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

    fn supports_resume(&self) -> bool {
        cfg!(windows)
    }

    fn transfer_resumable(
        &self,
        offer: &Offer,
        resume: &ResumeRequest,
        context: &FetchContext,
        on_event: &mut dyn FnMut(TransferEvent<'_>) -> Result<(), String>,
    ) -> Result<StreamResult, String> {
        #[cfg(windows)]
        {
            crate::http::download_resumable(offer.portable(), resume, context, on_event)
        }
        #[cfg(not(windows))]
        {
            let _ = (offer, resume, context, on_event);
            Err("download requires Windows".into())
        }
    }
}

fn resume_key(offer: &Offer) -> &str {
    let sha = offer.portable().sha256();
    &sha[..sha.len().min(16)]
}

fn resume_paths(cache: &Path, offer: &Offer) -> (PathBuf, PathBuf) {
    let key = resume_key(offer);
    (
        cache.join(format!("HarborUpdate-resume-{key}.part")),
        cache.join(format!("HarborUpdate-resume-{key}.json")),
    )
}

fn is_reparse_or_non_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x0400 != 0
    };
    #[cfg(not(windows))]
    let reparse = meta.file_type().is_symlink();
    reparse || !meta.is_file()
}

fn remove_if_regular(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    if is_reparse_or_non_file(path) {
        return Err("refusing unsafe resume path".into());
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn cleanup_stale_resume_files(cache: &Path, active_key: &str) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let active_part = format!("HarborUpdate-resume-{active_key}.part");
    let active_json = format!("HarborUpdate-resume-{active_key}.json");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("HarborUpdate-resume-")
            && (name.ends_with(".part") || name.ends_with(".json"))
            && name != active_part
            && name != active_json
        {
            let _ = remove_if_regular(&entry.path());
        }
    }
}

fn load_resume_state(cache: &Path, offer: &Offer) -> Option<(ResumeMeta, u64)> {
    let (part, meta_path) = resume_paths(cache, offer);
    if !part.exists() || !meta_path.exists() {
        return None;
    }
    if is_reparse_or_non_file(&part) || is_reparse_or_non_file(&meta_path) {
        return None;
    }
    let raw = fs::read(&meta_path).ok()?;
    let meta: ResumeMeta = serde_json::from_slice(&raw).ok()?;
    if meta.schema != 1
        || meta.version != offer.version().to_string()
        || meta.commit != offer.artifact_commit()
        || meta.expected_sha256 != offer.portable().sha256()
        || meta.url != offer.portable().url()
    {
        return None;
    }
    let len = fs::symlink_metadata(&part).ok()?.len();
    if len == 0 || len > harbor_update_installer::MAX_PACKAGE_BYTES {
        return None;
    }
    if let Some(total) = meta.total_length {
        if len > total || total > harbor_update_installer::MAX_PACKAGE_BYTES {
            return None;
        }
    }
    Some((meta, len))
}

pub fn resumable_bytes(cache: &Path, offer: &Offer) -> Option<(u64, Option<u64>)> {
    safe_directory(cache).ok()?;
    let (meta, len) = load_resume_state(cache, offer)?;
    Some((len, meta.total_length))
}

pub fn clear_resume_cache(cache: &Path, offer: &Offer) {
    if safe_directory(cache).is_ok() {
        let (part, meta_path) = resume_paths(cache, offer);
        let _ = remove_if_regular(&part);
        let _ = remove_if_regular(&meta_path);
    }
}

fn hash_file_prefix(file: &mut File, expected_len: u64) -> Result<Sha256, String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        total += n as u64;
    }
    if total != expected_len {
        return Err("resume partial length changed on disk".into());
    }
    file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    Ok(hash)
}

fn is_resumable_interruption(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    if lower.contains("redirect")
        || lower.contains("encoded")
        || lower.contains("exceeds bound")
        || lower.contains("content-range")
        || lower.contains("etag mismatch")
        || lower.contains("sha-256")
        || lower.contains("range mismatch")
        || error.contains("取消")
        || lower.contains("cancel")
    {
        return false;
    }
    lower.contains("truncated")
        || lower.contains("timeout")
        || error.contains("超时")
        || error.contains("网络")
        || lower.contains("network")
        || lower.contains("reset")
        || lower.contains("closed")
}

pub fn download_prepare(
    offer: &Offer,
    cache: &Path,
    context: &FetchContext,
    port: &dyn Downloader,
    progress: &AtomicU64,
) -> Result<Prepared, String> {
    safe_directory(cache)?;
    if !port.supports_resume() {
        return download_prepare_ephemeral(offer, cache, context, port, progress);
    }
    download_prepare_resumable(offer, cache, context, port, progress)
}

fn download_prepare_ephemeral(
    offer: &Offer,
    cache: &Path,
    context: &FetchContext,
    port: &dyn Downloader,
    progress: &AtomicU64,
) -> Result<Prepared, String> {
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

fn download_prepare_resumable(
    offer: &Offer,
    cache: &Path,
    context: &FetchContext,
    port: &dyn Downloader,
    progress: &AtomicU64,
) -> Result<Prepared, String> {
    let key = resume_key(offer);
    cleanup_stale_resume_files(cache, key);
    let (part, meta_path) = resume_paths(cache, offer);
    if is_reparse_or_non_file(&part) || is_reparse_or_non_file(&meta_path) {
        return Err("refusing unsafe resume path".into());
    }

    let mut resume_req = ResumeRequest::default();
    if let Some((meta, existing_len)) = load_resume_state(cache, offer) {
        // If a complete verified partial is already on disk, prepare directly.
        if meta.total_length == Some(existing_len) {
            if let Ok(actual) = harbor_update_installer::hash_file(&part) {
                if actual == offer.portable().sha256() {
                    progress.store(existing_len, Ordering::Release);
                    context.remaining().map_err(|e| e.to_string())?;
                    let prepared = prepare(&part, offer, cache)?;
                    if let Err(e) = context.remaining() {
                        let _ = prepared.remove_owned_stage();
                        let _ = remove_if_regular(&part);
                        let _ = remove_if_regular(&meta_path);
                        return Err(e.to_string());
                    }
                    let cleanup_err = remove_if_regular(&part)
                        .and_then(|()| remove_if_regular(&meta_path));
                    if let Err(e) = cleanup_err {
                        let stage_cleanup = prepared.remove_owned_stage();
                        return Err(format!(
                            "download partial cleanup failed: {e}; stage cleanup: {stage_cleanup:?}"
                        ));
                    }
                    return Ok(prepared);
                }
            }
            // Corrupt complete partial: reset from scratch.
            let _ = remove_if_regular(&part);
            let _ = remove_if_regular(&meta_path);
        } else {
            resume_req = ResumeRequest {
                offset: existing_len,
                etag: meta.etag,
                last_modified: meta.last_modified,
            };
        }
    } else {
        let _ = remove_if_regular(&part);
        let _ = remove_if_regular(&meta_path);
    }

    let mut file: Option<File> = None;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut base_offset = 0u64;
    let mut total_length: Option<u64> = None;
    let mut etag: Option<String> = None;
    let mut last_modified: Option<String> = None;

    let transfer_res = port.transfer_resumable(
        offer,
        &resume_req,
        context,
        &mut |event| match event {
            TransferEvent::Start(start) => {
                context.remaining().map_err(|e| e.to_string())?;
                if is_reparse_or_non_file(&part) || is_reparse_or_non_file(&meta_path) {
                    return Err("refusing unsafe resume path".into());
                }
                if start.resumed && resume_req.offset > 0 {
                    let mut f = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&part)
                        .map_err(|e| e.to_string())?;
                    hash = hash_file_prefix(&mut f, resume_req.offset)?;
                    count = resume_req.offset;
                    base_offset = resume_req.offset;
                    file = Some(f);
                } else {
                    let f = OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .open(&part)
                        .map_err(|e| e.to_string())?;
                    hash = Sha256::new();
                    count = 0;
                    base_offset = 0;
                    file = Some(f);
                }
                total_length = start.total_length;
                etag = start.etag.or_else(|| resume_req.etag.clone());
                last_modified = start
                    .last_modified
                    .or_else(|| resume_req.last_modified.clone());
                progress.store(count, Ordering::Release);
                let meta = ResumeMeta {
                    schema: 1,
                    version: offer.version().to_string(),
                    commit: offer.artifact_commit().to_string(),
                    expected_sha256: offer.portable().sha256().to_string(),
                    url: offer.portable().url().to_string(),
                    bytes_received: count,
                    total_length,
                    etag: etag.clone(),
                    last_modified: last_modified.clone(),
                };
                atomic_json(&meta_path, &meta)?;
                Ok(())
            }
            TransferEvent::Chunk(bytes) => {
                context.remaining().map_err(|e| e.to_string())?;
                let f = file
                    .as_mut()
                    .ok_or_else(|| "download sink called before stream start".to_string())?;
                count = count
                    .checked_add(bytes.len() as u64)
                    .ok_or("download length overflow")?;
                if count > harbor_update_installer::MAX_PACKAGE_BYTES {
                    return Err("download exceeds 256 MiB".into());
                }
                f.write_all(bytes).map_err(|e| e.to_string())?;
                hash.update(bytes);
                progress.store(count, Ordering::Release);
                Ok(())
            }
        },
    );

    let result = match transfer_res {
        Ok(stream_res) => {
            let Some(f) = file.take() else {
                let _ = remove_if_regular(&part);
                let _ = remove_if_regular(&meta_path);
                return Err("download produced no file".into());
            };
            f.sync_all().map_err(|e| e.to_string())?;
            drop(f);
            if let Err(e) = context.remaining() {
                let _ = remove_if_regular(&part);
                let _ = remove_if_regular(&meta_path);
                return Err(e.to_string());
            }
            let expected_total = base_offset + stream_res.bytes_written;
            if expected_total != count
                || format!("{:x}", hash.finalize()) != offer.portable().sha256()
            {
                let _ = remove_if_regular(&part);
                let _ = remove_if_regular(&meta_path);
                return Err("download SHA-256/length mismatch".into());
            }
            let prepared = prepare(&part, offer, cache)?;
            if let Err(e) = context.remaining() {
                let _ = prepared.remove_owned_stage();
                let _ = remove_if_regular(&part);
                let _ = remove_if_regular(&meta_path);
                return Err(e.to_string());
            }
            let cleanup_err = remove_if_regular(&part)
                .and_then(|()| remove_if_regular(&meta_path));
            if let Err(e) = cleanup_err {
                let stage_cleanup = prepared.remove_owned_stage();
                return Err(format!(
                    "download partial cleanup failed: {e}; stage cleanup: {stage_cleanup:?}"
                ));
            }
            Ok(prepared)
        }
        Err(error) => {
            if let Some(f) = file.take() {
                let _ = f.sync_all();
                drop(f);
            }
            let cancelled = matches!(
                context.remaining(),
                Err(crate::TransportError::Cancelled)
            );
            let keep_partial = !cancelled
                && count > 0
                && total_length.is_none_or(|t| count < t)
                && is_resumable_interruption(&error);
            if keep_partial {
                let meta = ResumeMeta {
                    schema: 1,
                    version: offer.version().to_string(),
                    commit: offer.artifact_commit().to_string(),
                    expected_sha256: offer.portable().sha256().to_string(),
                    url: offer.portable().url().to_string(),
                    bytes_received: count,
                    total_length,
                    etag,
                    last_modified,
                };
                if atomic_json(&meta_path, &meta).is_ok() {
                    return Err(format!(
                        "{error}（已保留 {count} 字节断点，可继续下载）"
                    ));
                }
            }
            let _ = remove_if_regular(&part);
            let _ = remove_if_regular(&meta_path);
            Err(error)
        }
    };
    result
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
    last_target: Option<(PathBuf, Offer)>,
    pub progress: Arc<AtomicU64>,
}
impl DownloadController {
    pub fn new(port: Arc<dyn Downloader>) -> Self {
        Self {
            state: DownloadState::Idle,
            port,
            active: None,
            last_target: None,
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
        self.last_target = Some((cache.clone(), offer.clone()));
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
        } else if let Some((cache, offer)) = self.last_target.take() {
            clear_resume_cache(&cache, &offer);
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
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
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

    struct ResumableLoop(u16);
    impl Downloader for ResumableLoop {
        fn transfer(
            &self,
            _: &Offer,
            c: &FetchContext,
            s: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<u64, String> {
            crate::http::loopback(self.0, c, s)
        }
        fn supports_resume(&self) -> bool {
            true
        }
        fn transfer_resumable(
            &self,
            _: &Offer,
            resume: &ResumeRequest,
            context: &FetchContext,
            on_event: &mut dyn FnMut(TransferEvent<'_>) -> Result<(), String>,
        ) -> Result<StreamResult, String> {
            crate::http::loopback_resumable(self.0, resume, context, on_event)
        }
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(entries: &[(&str, &[u8])], comment: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len() as u16;
            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // store
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);
            // Central directory header
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        let comment_bytes = comment.as_bytes();
        // End of central directory
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&(comment_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(comment_bytes);
        out
    }

    fn valid_portable_package() -> (Vec<u8>, Offer) {
        let mut pe = vec![0u8; 0x200];
        pe[0..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x94..0x96].copy_from_slice(&240u16.to_le_bytes());
        pe[0x96..0x98].copy_from_slice(&0x0002u16.to_le_bytes());
        pe[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[0x104..0x108].copy_from_slice(&16u32.to_le_bytes());
        pe.extend_from_slice(&vec![0x55u8; 1024]);
        let proof = serde_json::to_vec(&serde_json::json!({
            "version": "HarborDesk Dock 0.6.0-preview.39",
            "binary_sha256": harbor_update_installer::hash_bytes(&pe),
        }))
        .unwrap();
        let archive = stored_zip(
            &[
                ("HarborDock.exe", &pe),
                ("LICENSE", b"AGPL-3.0-only"),
                ("NOTICE.md", b"HarborDock notice"),
                ("docs/verification.json", &proof),
            ],
            &"a".repeat(40),
        );
        let hash = harbor_update_installer::hash_bytes(&archive);
        (archive, offer(&hash))
    }

    #[test]
    fn actual_http_interrupted_download_resumes_with_range_and_verifies() {
        let (archive, off) = valid_portable_package();
        let split = archive.len() / 2;
        let root = std::env::temp_dir().join(format!(
            "HarborResume-{}",
            harbor_update_installer::nonce()
        ));
        fs::create_dir(&root).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bytes_for_server = archive.clone();
        let server_worker = thread::spawn(move || -> (String, String) {
            // Request 1: send first half then close abruptly
            let (mut s1, _) = listener.accept().unwrap();
            let mut req1 = [0u8; 4096];
            let n1 = s1.read(&mut req1).unwrap();
            let hdr1 = String::from_utf8_lossy(&req1[..n1]).into_owned();
            let head1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v39-etag\"\r\nConnection: close\r\n\r\n",
                bytes_for_server.len()
            );
            s1.write_all(head1.as_bytes()).unwrap();
            s1.write_all(&bytes_for_server[..split]).unwrap();
            drop(s1);

            // Request 2: expect Range + If-Range and respond 206 Partial Content
            let (mut s2, _) = listener.accept().unwrap();
            let mut req2 = [0u8; 4096];
            let n2 = s2.read(&mut req2).unwrap();
            let hdr2 = String::from_utf8_lossy(&req2[..n2]).into_owned();
            let total = bytes_for_server.len();
            let tail = &bytes_for_server[split..];
            let head2 = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nETag: \"v39-etag\"\r\nConnection: close\r\n\r\n",
                split,
                total - 1,
                total,
                tail.len()
            );
            s2.write_all(head2.as_bytes()).unwrap();
            s2.write_all(tail).unwrap();
            (hdr1, hdr2)
        });

        let progress = AtomicU64::new(0);
        let err = download_prepare(
            &off,
            &root,
            &FetchContext::new(Duration::from_secs(5)),
            &ResumableLoop(port),
            &progress,
        )
        .unwrap_err();
        assert!(err.contains("断点"), "expected resume hint: {err}");
        assert_eq!(resumable_bytes(&root, &off), Some((split as u64, Some(archive.len() as u64))));

        let prepared = download_prepare(
            &off,
            &root,
            &FetchContext::new(Duration::from_secs(5)),
            &ResumableLoop(port),
            &progress,
        )
        .unwrap();
        let (_req1, req2) = server_worker.join().unwrap();
        assert!(
            req2.contains(&format!("Range: bytes={split}-")),
            "missing Range header: {req2}"
        );
        assert!(
            req2.contains("If-Range: \"v39-etag\""),
            "missing If-Range header: {req2}"
        );
        assert_eq!(progress.load(Ordering::Acquire), archive.len() as u64);
        assert!(resumable_bytes(&root, &off).is_none());
        prepared.validate().unwrap();
        prepared.remove_owned_stage().unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn actual_http_resume_falls_back_cleanly_when_server_returns_200_on_etag_change() {
        let (archive, off) = valid_portable_package();
        let split = archive.len() / 3;
        let root = std::env::temp_dir().join(format!(
            "HarborResumeFallback-{}",
            harbor_update_installer::nonce()
        ));
        fs::create_dir(&root).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bytes_for_server = archive.clone();
        let server_worker = thread::spawn(move || {
            let (mut s1, _) = listener.accept().unwrap();
            let mut req1 = [0u8; 4096];
            let _ = s1.read(&mut req1);
            let head1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"old-etag\"\r\nConnection: close\r\n\r\n",
                bytes_for_server.len()
            );
            s1.write_all(head1.as_bytes()).unwrap();
            s1.write_all(&bytes_for_server[..split]).unwrap();
            drop(s1);

            let (mut s2, _) = listener.accept().unwrap();
            let mut req2 = [0u8; 4096];
            let _ = s2.read(&mut req2);
            let head2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"new-etag\"\r\nConnection: close\r\n\r\n",
                bytes_for_server.len()
            );
            s2.write_all(head2.as_bytes()).unwrap();
            s2.write_all(&bytes_for_server).unwrap();
        });

        let progress = AtomicU64::new(0);
        let _ = download_prepare(
            &off,
            &root,
            &FetchContext::new(Duration::from_secs(5)),
            &ResumableLoop(port),
            &progress,
        )
        .unwrap_err();
        let prepared = download_prepare(
            &off,
            &root,
            &FetchContext::new(Duration::from_secs(5)),
            &ResumableLoop(port),
            &progress,
        )
        .unwrap();
        server_worker.join().unwrap();
        prepared.validate().unwrap();
        prepared.remove_owned_stage().unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
    }
}
