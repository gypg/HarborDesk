//! Only explicit changes write a bookmark. File and lock waits run off the UI thread.
use super::*;
use harbor_tray_favorites::{Error, Key, Store};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

pub(in crate::win) const BOOKMARK_READY: u32 = WM_APP + 103;
enum Backend {
    File(Arc<Store>),
    Fixture,
    Unavailable,
}

type Keys = Result<Vec<Key>, Error>;
pub(in crate::win) struct Bookmarks {
    backend: Backend,
    pub(in crate::win) view: bool,
    pub(in crate::win) saved: Vec<(String, usize)>,
    pub(in crate::win) notice: Option<String>,
    writable: bool,
    pending: Option<mpsc::Receiver<Keys>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Bookmarks {
    fn drop(&mut self) {
        // An explicit click immediately followed by closing the center still reaches storage.
        // The worker sends into an unbounded channel and posts, never SendMessages to this UI.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Bookmarks {
    pub(in crate::win) fn new(fixture: bool) -> Self {
        if fixture {
            Self::with_backend(Backend::Fixture)
        } else {
            let dir = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute());
            match dir {
                Some(p) => Self::directory(p.join("HarborDesk").join("Tray")),
                None => Self::with_backend(Backend::Unavailable),
            }
        }
    }

    pub(in crate::win) fn directory(dir: PathBuf) -> Self {
        Self::with_backend(
            Store::open_in(dir)
                .map(|s| Backend::File(Arc::new(s)))
                .unwrap_or(Backend::Unavailable),
        )
    }

    fn with_backend(backend: Backend) -> Self {
        let writable = !matches!(backend, Backend::Unavailable);
        Self {
            backend,
            view: false,
            saved: vec![],
            writable,
            pending: None,
            worker: None,
            notice: (!writable).then(|| "常用项只读：找不到本地配置目录。".into()),
        }
    }

    pub(super) fn can_set(&self) -> bool {
        self.writable && self.pending.is_none()
    }

    pub(in crate::win) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn apply(&mut self, result: Keys) {
        match result {
            Ok(keys) => {
                self.saved = keys
                    .into_iter()
                    .map(|k| (k.name().to_owned(), k.ordinal() as usize))
                    .collect();
                self.notice = None;
                self.writable = true;
            }
            Err(e) => {
                self.writable = !matches!(
                    e,
                    Error::CorruptConfig
                        | Error::UnsupportedVersion(_)
                        | Error::ProfileDirectoryMustBeAbsolute
                );
                self.notice = Some(match e {
                    Error::UnsupportedVersion(v) => {
                        format!("常用项配置版本 {v} 较新；保留原文件。修复后按 F5 重读。")
                    }
                    Error::CorruptConfig => "常用项配置损坏；保留原文件。修复后按 F5 重读。".into(),
                    Error::LimitExceeded => "最多可保存 24 个常用项。先移除一项再添加。".into(),
                    Error::InvalidKey => "该名称过长或含控制字符，不能添加到常用。".into(),
                    _ => "常用项读写失败；请稍后按 F5 重试。".into(),
                });
            }
        }
    }

    pub(in crate::win) fn poll(&mut self) {
        let Some(rx) = &self.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(x) => x,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(Error::Io("worker stopped".into())),
        };
        self.pending = None;
        self.worker.take();
        self.apply(result);
    }

    fn dispatch(&mut self, h: HWND, change: Option<(Key, bool)>) {
        if self.busy() {
            return;
        }
        match &self.backend {
            Backend::Unavailable => (),
            Backend::Fixture => {
                if let Some((key, want)) = change {
                    let key = (key.name().to_owned(), key.ordinal() as usize);
                    if want && !self.saved.contains(&key) {
                        if self.saved.len() >= harbor_tray_favorites::LIMIT {
                            self.apply(Err(Error::LimitExceeded));
                            return;
                        }
                        self.saved.push(key);
                    } else if !want {
                        self.saved.retain(|x| x != &key);
                    }
                    self.notice = None;
                }
            }
            Backend::File(store) => {
                let store = Arc::clone(store);
                let (tx, rx) = mpsc::channel();
                let result = std::thread::Builder::new()
                    .name("HarborDesk tray bookmarks".into())
                    .spawn(move || {
                        let result = match change {
                            None => store.read(),
                            Some((key, enabled)) => store.set(&key, enabled),
                        };
                        if tx.send(result).is_ok() {
                            unsafe {
                                PostMessageW(h, BOOKMARK_READY, 0, 0);
                            }
                        }
                    });
                match result {
                    Ok(worker) => {
                        self.pending = Some(rx);
                        self.worker = Some(worker);
                    }
                    Err(e) => self.apply(Err(Error::Io(e.to_string()))),
                }
            }
        }
    }

    pub(in crate::win) fn reload(&mut self, h: HWND) {
        self.dispatch(h, None);
    }

    pub(super) fn set(&mut self, h: HWND, row: &shortlist::Item) {
        if !self.can_set() {
            return;
        }
        let key = u32::try_from(row.ordinal)
            .map_err(|_| Error::InvalidKey)
            .and_then(|ordinal| Key::new(&row.name, ordinal));
        match key {
            Ok(key) => self.dispatch(h, Some((key, !row.favorite))),
            Err(e) => self.apply(Err(e)),
        }
    }
}
