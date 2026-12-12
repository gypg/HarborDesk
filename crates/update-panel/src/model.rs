use harbor_update_catalog::{evaluate, Assessment, Version, MAX_CATALOG_BYTES};
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

pub const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransportError {
    Cancelled,
    Timeout,
    Network(u32),
    Tls,
    Redirect,
    Http(u32),
    TooLarge,
    InvalidResponse,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("请求已取消"),
            Self::Timeout => f.write_str("请求超时（超过整体期限）"),
            Self::Network(code) => write!(f, "系统 HTTPS 请求失败（WinHTTP {code}）"),
            Self::Tls => f.write_str("HTTPS 证书或安全连接验证失败"),
            Self::Redirect => f.write_str("更新地址返回了重定向，已拒绝跟随"),
            Self::Http(code) => write!(f, "更新服务返回 HTTP {code}"),
            Self::TooLarge => f.write_str("更新目录超过 4096 字节"),
            Self::InvalidResponse => f.write_str("更新服务响应不完整或格式不受支持"),
        }
    }
}

impl std::error::Error for TransportError {}

/// The transport must cooperate with cancellation and the overall deadline.
/// It has no URL argument: production always requests `CATALOG_URL`.
pub trait Transport: Send + Sync + 'static {
    fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError>;
}

#[derive(Clone)]
pub struct FetchContext {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl FetchContext {
    pub fn new(timeout: Duration) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + timeout,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn remaining(&self) -> Result<Duration, TransportError> {
        if self.is_cancelled() {
            return Err(TransportError::Cancelled);
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(TransportError::Timeout)
        } else {
            Ok(remaining)
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckError {
    Transport(TransportError),
    Catalog(harbor_update_catalog::Error),
    WorkerUnavailable,
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) => error.fmt(f),
            Self::Catalog(error) => write!(f, "更新目录校验失败：{error}"),
            Self::WorkerUnavailable => f.write_str("更新检查工作线程不可用，请重试"),
        }
    }
}

impl std::error::Error for CheckError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckState {
    NeverChecked,
    Checking,
    Complete(Assessment),
    Failed(CheckError),
    Closed,
}

#[derive(Clone, Debug)]
pub struct LastSuccess {
    pub checked_at: SystemTime,
    pub assessment: Assessment,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkKind {
    Portable,
    Source,
    Checksums,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenError {
    NoCurrentOffer,
    System(u32),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCurrentOffer => f.write_str("本次检查没有可用的较新版本链接"),
            Self::System(code) => write!(f, "系统未能打开链接（错误 {code}），可再次点击重试"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Receives only URLs obtained from a validated, strictly newer Offer.
pub trait LinkOpener: Send + Sync + 'static {
    fn open(&self, url: &str) -> Result<(), OpenError>;
}

struct Completion {
    generation: u64,
    result: Result<Assessment, CheckError>,
}

struct Active {
    context: FetchContext,
    receiver: Receiver<Completion>,
    // Never joined on the UI thread. The system transport cancels its I/O;
    // the worker owns all callback/buffer lifetimes until release completes.
    _worker: JoinHandle<()>,
}

/// UI-thread state machine with an isolated channel for each explicit check.
pub struct Controller {
    current: String,
    transport: Arc<dyn Transport>,
    opener: Arc<dyn LinkOpener>,
    state: CheckState,
    last_success: Option<LastSuccess>,
    link_error: Option<OpenError>,
    active: Option<Active>,
    generation: u64,
    timeout: Duration,
}

impl Controller {
    pub fn new(
        current_version: &str,
        transport: Arc<dyn Transport>,
        opener: Arc<dyn LinkOpener>,
    ) -> Result<Self, harbor_update_catalog::Error> {
        let current = Version::parse(current_version)?.to_string();
        Ok(Self {
            current,
            transport,
            opener,
            state: CheckState::NeverChecked,
            last_success: None,
            link_error: None,
            active: None,
            generation: 0,
            timeout: CHECK_TIMEOUT,
        })
    }

    pub fn current_version(&self) -> &str {
        &self.current
    }

    pub fn state(&self) -> &CheckState {
        &self.state
    }

    pub fn last_success(&self) -> Option<&LastSuccess> {
        self.last_success.as_ref()
    }

    pub fn link_error(&self) -> Option<OpenError> {
        self.link_error
    }

    pub fn offer(&self) -> Option<&harbor_update_catalog::Offer> {
        match &self.state {
            CheckState::Complete(Assessment::Newer(offer)) => Some(offer),
            _ => None,
        }
    }

    /// Returns false while busy or after close, without spawning a worker.
    pub fn start_check(&mut self) -> bool {
        if matches!(self.state, CheckState::Checking | CheckState::Closed) {
            return false;
        }
        let Some(generation) = self.generation.checked_add(1) else {
            self.state = CheckState::Failed(CheckError::WorkerUnavailable);
            return false;
        };
        self.generation = generation;
        self.link_error = None;
        let context = FetchContext::new(self.timeout);
        let worker_context = context.clone();
        let transport = self.transport.clone();
        let current = self.current.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("harbor-update-check".to_owned())
            .spawn(move || {
                let result = (|| {
                    worker_context.remaining().map_err(CheckError::Transport)?;
                    let bytes = transport
                        .fetch(&worker_context)
                        .map_err(CheckError::Transport)?;
                    worker_context.remaining().map_err(CheckError::Transport)?;
                    if bytes.len() > MAX_CATALOG_BYTES {
                        return Err(CheckError::Transport(TransportError::TooLarge));
                    }
                    evaluate(&bytes, &current).map_err(CheckError::Catalog)
                })();
                if !worker_context.is_cancelled() {
                    let _ = sender.send(Completion { generation, result });
                }
            });
        match worker {
            Ok(worker) => {
                self.active = Some(Active {
                    context,
                    receiver,
                    _worker: worker,
                });
                self.state = CheckState::Checking;
                true
            }
            Err(_) => {
                self.state = CheckState::Failed(CheckError::WorkerUnavailable);
                false
            }
        }
    }

    /// Nonblocking; true when the displayed state changed. Call only on the
    /// owning UI thread, at short cadence while `Checking`.
    pub fn poll(&mut self) -> bool {
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        let result = match active.context.remaining() {
            Err(error) => Some(Err(CheckError::Transport(error))),
            Ok(_) => match active.receiver.try_recv() {
                Ok(completion) if completion.generation == self.generation => {
                    Some(completion.result)
                }
                Ok(_) => None,
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(CheckError::WorkerUnavailable)),
            },
        };
        let Some(result) = result else {
            return false;
        };
        self.cancel_active();
        match result {
            Ok(assessment) => {
                self.last_success = Some(LastSuccess {
                    checked_at: SystemTime::now(),
                    assessment: assessment.clone(),
                });
                self.state = CheckState::Complete(assessment);
            }
            Err(error) => self.state = CheckState::Failed(error),
        }
        true
    }

    /// Explicit link action. A previous successful offer cannot authorize a
    /// link while a new request is pending or after it has failed.
    pub fn open_link(&mut self, kind: LinkKind) -> Result<(), OpenError> {
        let (opener, url) = self.prepare_link(kind)?;
        let result = opener.open(&url);
        self.finish_link(result);
        result
    }

    pub(crate) fn prepare_link(
        &self,
        kind: LinkKind,
    ) -> Result<(Arc<dyn LinkOpener>, String), OpenError> {
        let Some(offer) = self.offer() else {
            return Err(OpenError::NoCurrentOffer);
        };
        let url = match kind {
            LinkKind::Portable => offer.portable().url(),
            LinkKind::Source => offer.source().url(),
            LinkKind::Checksums => offer.checksums_url(),
        };
        Ok((self.opener.clone(), url.to_owned()))
    }

    pub(crate) fn finish_link(&mut self, result: Result<(), OpenError>) {
        if !matches!(self.state, CheckState::Closed) {
            self.link_error = result.err();
        }
    }

    /// Idempotent and nonblocking. No worker can access this model or a HWND.
    pub fn close(&mut self) {
        self.cancel_active();
        self.state = CheckState::Closed;
        self.link_error = None;
    }

    #[cfg(any(windows, test))]
    pub(crate) fn fail_check(&mut self, error: CheckError) {
        if !matches!(self.state, CheckState::Closed) {
            self.cancel_active();
            self.state = CheckState::Failed(error);
        }
    }

    fn cancel_active(&mut self) {
        if let Some(active) = self.active.take() {
            active.context.cancel();
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
