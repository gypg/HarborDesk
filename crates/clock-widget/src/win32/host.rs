//! A supervisor owns the registry; each clock owns an independent native UI thread.
//! UI requests never hold a state borrow while awaiting the supervisor.
use super::*;
use crate::instances::{InstanceStore, Life, Registry, NAME};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread::JoinHandle,
};
pub(super) const SUSPEND: u32 = WM_APP + 40;
#[derive(Clone, Copy)]
pub(super) enum Action {
    Create,
    Pause,
    Close(usize),
}
enum Event {
    Request(Action, mpsc::SyncSender<Result<(), String>>),
    Ready(usize, HWND),
    End(usize, Result<(), String>),
}
struct Endpoint {
    index: usize,
    tx: mpsc::Sender<Event>,
    readonly: bool,
}
thread_local! {static ENDPOINT:RefCell<Option<Endpoint>>=const{RefCell::new(None)};}
pub(super) fn can_manage() -> bool {
    ENDPOINT.with(|e| e.borrow().as_ref().is_some_and(|e| !e.readonly))
}
pub(super) fn readonly() -> bool {
    ENDPOINT.with(|e| e.borrow().as_ref().is_some_and(|e| e.readonly))
}
pub(super) fn request(action: Action) -> Result<(), String> {
    let tx = ENDPOINT
        .with(|e| e.borrow().as_ref().map(|e| e.tx.clone()))
        .ok_or("此窗口没有实例管理器")?;
    let (a, b) = mpsc::sync_channel(1);
    tx.send(Event::Request(action, a))
        .map_err(|e| e.to_string())?;
    b.recv().map_err(|e| e.to_string())?
}
pub(super) fn close_current() -> Result<(), String> {
    let index = ENDPOINT.with(|e| e.borrow().as_ref().map(|e| e.index));
    if let Some(i) = index {
        request(Action::Close(i))
    } else {
        Ok(())
    }
}
pub(super) type Watch = Arc<Mutex<HashMap<usize, HWND>>>;
struct Supervisor {
    root: PathBuf,
    store: Option<InstanceStore>,
    registry: Registry,
    readonly: bool,
    cfg: Config,
    visible: bool,
    tx: mpsc::Sender<Event>,
    workers: HashMap<usize, JoinHandle<()>>,
    live: usize,
    busy: std::collections::HashSet<usize>,
    windows: HashMap<usize, HWND>,
    paused: bool,
    watch: Option<Watch>,
}
impl Supervisor {
    fn save(&mut self, next: Registry) -> Result<(), String> {
        if self.readonly {
            return Err("实例目录只读，原记录已保留".into());
        }
        self.store
            .as_mut()
            .ok_or("没有实例目录")?
            .save(next.clone())?;
        self.registry = next;
        Ok(())
    }
    fn spawn(&mut self, index: usize) {
        let tx = self.tx.clone();
        let dir = self.registry.directory(&self.root, index);
        let cfg = self.cfg.clone();
        let visible = self.visible;
        self.live += 1;
        self.busy.insert(index);
        let readonly = self.readonly;
        self.workers.insert(
            index,
            std::thread::spawn(move || {
                ENDPOINT.with(|e| {
                    *e.borrow_mut() = Some(Endpoint {
                        index,
                        tx: tx.clone(),
                        readonly,
                    })
                });
                SUPPRESS_UI.with(|s| s.set(!visible));
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_window(cfg, &dir, visible, |hwnd| {
                        let _ = tx.send(Event::Ready(index, hwnd));
                    })
                }))
                .unwrap_or_else(|_| Err("时钟 UI 线程异常".into()));
                ENDPOINT.with(|e| e.borrow_mut().take());
                let _ = tx.send(Event::End(index, r));
            }),
        );
    }
    fn action(&mut self, a: Action) -> Result<(), String> {
        match a {
            Action::Create => {
                if self.paused {
                    return Err("时钟组正在暂停".into());
                }
                let mut next = self.registry.clone();
                let busy: Vec<_> = self.busy.iter().copied().collect();
                let i = next.create_available(&busy)?;
                self.save(next)?;
                self.spawn(i);
                Ok(())
            }
            Action::Pause => {
                let mut next = self.registry.clone();
                next.pause_all();
                self.save(next)?;
                self.paused = true;
                for &hwnd in self.windows.values() {
                    unsafe {
                        PostMessageW(hwnd, SUSPEND, 0, 0);
                    }
                }
                Ok(())
            }
            Action::Close(i) => {
                if self.readonly {
                    return Ok(());
                }
                let mut next = self.registry.clone();
                next.slots[i].life = Life::Closed;
                self.save(next)
            }
        }
    }
}
pub(super) fn run(cfg: Config, root: &Path, visible: bool) -> Result<(), String> {
    run_observed(cfg, root, visible, None, None)
}
pub(super) fn run_restored(cfg: Config, root: &Path, visible: bool) -> Result<(), String> {
    run_mode(cfg, root, visible, None, None, true)
}
fn run_observed(
    cfg: Config,
    root: &Path,
    visible: bool,
    watch: Option<Watch>,
    shutdown: Option<Arc<std::sync::atomic::AtomicBool>>,
) -> Result<(), String> {
    run_mode(cfg, root, visible, watch, shutdown, false)
}
fn restore_indices(root: &Path, registry: &Registry) -> Result<Vec<usize>, String> {
    let mut indices = Vec::new();
    for i in 0..crate::instances::LIMIT {
        if registry.slots[i].life == Life::Closed { continue; }
        let id = harbor_widget_style::runtime::Identity::new(
            &registry.directory(root, i), harbor_widget_style::Kind::Clock, "primary")?;
        if harbor_widget_style::runtime::should_restore(&id)? { indices.push(i); }
    }
    Ok(indices)
}
fn run_mode(
    cfg: Config,
    root: &Path,
    visible: bool,
    watch: Option<Watch>,
    shutdown: Option<Arc<std::sync::atomic::AtomicBool>>,
    restore: bool,
) -> Result<(), String> {
    let (store, mut registry, readonly) = match InstanceStore::open(root, NAME) {
        Ok(s) => {
            let r = s.value.clone().unwrap_or_default();
            (Some(s), r, false)
        }
        Err(error) if restore => return Err(error),
        Err(_) => (None, Registry::default(), true),
    };
    let indices = if restore {
        restore_indices(root, &registry)?
    } else {
        registry.launch();
        (0..crate::instances::LIMIT).filter(|&i| registry.slots[i].life == Life::Active).collect()
    };
    let (tx, rx) = mpsc::channel();
    let mut s = Supervisor {
        root: root.into(),
        store,
        registry: registry.clone(),
        readonly,
        cfg,
        visible,
        tx,
        workers: HashMap::new(),
        live: 0,
        busy: std::collections::HashSet::new(),
        windows: HashMap::new(),
        paused: false,
        watch,
    };
    if !restore && !readonly && s.store.as_ref().and_then(|x| x.value.as_ref()).is_some() {
        s.save(registry)?;
    }
    for i in indices { s.spawn(i); }
    let mut errors = Vec::new();
    while s.live > 0 {
        if shutdown
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
            && !s.paused
        {
            s.paused = true;
            for &hwnd in s.windows.values() {
                unsafe {
                    PostMessageW(hwnd, SUSPEND, 0, 0);
                }
            }
        }
        let event = match rx.recv_timeout(std::time::Duration::from_millis(20)) {
            Ok(e) => e,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(e) => return Err(e.to_string()),
        };
        match event {
            Event::Request(a, reply) => {
                let result = s.action(a);
                let _ = reply.send(result);
            }
            Event::Ready(i, h) => {
                s.windows.insert(i, h);
                if let Some(w) = &s.watch {
                    w.lock().map_err(|e| e.to_string())?.insert(i, h);
                }
                if s.paused {
                    unsafe {
                        PostMessageW(h, SUSPEND, 0, 0);
                    }
                }
            }
            Event::End(i, result) => {
                if let Some(thread) = s.workers.remove(&i) {
                    if thread.join().is_err() {
                        errors.push(format!("实例 {} 线程回收失败", i + 1));
                    }
                }
                s.busy.remove(&i);
                s.windows.remove(&i);
                if let Some(w) = &s.watch {
                    w.lock().map_err(|e| e.to_string())?.remove(&i);
                }
                s.live -= 1;
                if let Err(e) = result {
                    #[cfg(test)]
                    eprintln!("private clock40 instance {} startup/end: {e}", i + 1);
                    errors.push(format!("实例 {}：{e}", i + 1));
                }
            }
        }
    }
    for (_, t) in s.workers {
        if t.join().is_err() {
            errors.push("时钟 UI 线程异常".into());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Scratch;
    pub(super) fn wait(w: &Watch, n: usize) -> Result<Vec<(usize, HWND)>, String> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let a: Vec<_> = w.lock().unwrap().iter().map(|(&i, &h)| (i, h)).collect();
            if a.len() == n {
                return Ok(a);
            }
            if std::time::Instant::now() >= until {
                return Err(format!("expected {n} private windows, got {}", a.len()));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    #[derive(Debug)]
    pub(super) struct TestSession {
        thread: Option<JoinHandle<Result<(), String>>>,
        stop: Arc<std::sync::atomic::AtomicBool>,
    }
    impl TestSession {
        pub(super) fn join(mut self) -> std::thread::Result<Result<(), String>> {
            self.thread.take().unwrap().join()
        }
    }
    impl Drop for TestSession {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                self.stop.store(true, std::sync::atomic::Ordering::Release);
                let _ = thread.join();
            }
        }
    }
    pub(super) fn launch(root: &Path) -> (Watch, TestSession) {
        let watch: Watch = Arc::new(Mutex::new(HashMap::new()));
        let w = watch.clone();
        let root = root.to_owned();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let signal = stop.clone();
        let thread = std::thread::spawn(move || {
            run_observed(Config::default(), &root, false, Some(w), Some(signal))
        });
        (
            watch,
            TestSession {
                thread: Some(thread),
                stop,
            },
        )
    }
    #[test]
    fn native_instances_create_edit_close_reuse_pause_and_restart() {
        let d = Scratch::new();
        let (w, t) = launch(&d.0);
        let result = (|| -> Result<(), String> {
            let first = wait(&w, 1)?[0].1;
            unsafe {
                if IsWindowVisible(first) != 0 {
                    return Err("fixture visible".into());
                }
                SendMessageW(first, WM_COMMAND, ui::NEW as usize, 0);
            }
            let both = wait(&w, 2)?;
            let child = both.iter().find(|v| v.0 == 1).unwrap().1;
            unsafe {
                SendMessageW(child, WM_COMMAND, ui::STYLE_GLASS as usize + 9, 0);
                SetDlgItemTextW(child, ID_EDIT, wide("17.25").as_ptr());
                SendMessageW(
                    child,
                    WM_COMMAND,
                    ID_START as usize,
                    GetDlgItem(child, ID_START),
                );
                SendMessageW(
                    child,
                    WM_COMMAND,
                    ID_PAUSE as usize,
                    GetDlgItem(child, ID_PAUSE),
                );
            }
            let registry = InstanceStore::open(&d.0, NAME)?.value.unwrap();
            let childdir = registry.directory(&d.0, 1);
            let a = Journal::<Preferences>::open(&childdir, APPEARANCE_FILE)?
                .value
                .unwrap();
            if a.style
                != (Style {
                    family: Family::GlassBoard,
                    slot: 9,
                })
            {
                return Err("independent child appearance missing".into());
            }
            let timer = Store::open(&childdir)?.saved.unwrap();
            if !matches!(timer.timer, crate::rules::SavedTimer::Paused { .. }) {
                return Err("independent timer missing".into());
            }
            unsafe {
                SendMessageW(child, WM_CLOSE, 0, 0);
            }
            wait(&w, 1)?;
            let retained =
                std::fs::read(childdir.join(APPEARANCE_FILE)).map_err(|e| e.to_string())?;
            unsafe {
                SendMessageW(first, WM_COMMAND, ui::NEW as usize, 0);
            }
            let both = wait(&w, 2)?;
            let child = both.iter().find(|v| v.0 == 1).unwrap().1;
            let next = InstanceStore::open(&d.0, NAME)?.value.unwrap();
            if next.directory(&d.0, 1) == childdir {
                return Err("closed slot did not get fresh generation".into());
            }
            if std::fs::read(childdir.join(APPEARANCE_FILE)).map_err(|e| e.to_string())? != retained
            {
                return Err("old generation changed".into());
            }
            unsafe {
                SendMessageW(child, WM_COMMAND, (ui::STYLE_LUME + 7) as usize, 0);
                SendMessageW(first, WM_COMMAND, ui::PAUSE_ALL as usize, 0);
            }
            wait(&w, 0)?;
            Ok(())
        })();
        if result.is_err() {
            for (_, h) in w.lock().unwrap().clone() {
                unsafe {
                    PostMessageW(h, SUSPEND, 0, 0);
                }
            }
        }
        let joined = t.join().unwrap();
        result.unwrap();
        joined.unwrap();
        let registry = InstanceStore::open(&d.0, NAME).unwrap().value.unwrap();
        assert_eq!(registry.slots[0].life, Life::Paused);
        assert_eq!(registry.slots[1].life, Life::Paused);
        let (w, t) = launch(&d.0);
        let both = wait(&w, 2).unwrap();
        for &(_, h) in &both {
            assert_eq!(unsafe { IsWindowVisible(h) }, 0);
        }
        let childdir = registry.directory(&d.0, 1);
        assert_eq!(
            Journal::<Preferences>::open(&childdir, APPEARANCE_FILE)
                .unwrap()
                .value
                .unwrap()
                .style
                .slot,
            7
        );
        for (_, h) in both {
            unsafe {
                SendMessageW(h, WM_CLOSE, 0, 0);
            }
        }
        t.join().unwrap().unwrap();
        assert_eq!(
            InstanceStore::open(&d.0, NAME)
                .unwrap()
                .value
                .unwrap()
                .slots[1]
                .life,
            Life::Closed
        );
    }
}

#[cfg(test)]
mod registry_protection_tests {
    use super::*;
    use crate::test_support::Scratch;
    #[test]
    fn empty_future_or_corrupt_registry_never_falls_back_to_writable_instances() {
        for bytes in [
            Vec::new(),
            b"{".to_vec(),
            serde_json::to_vec(&Registry {
                version: 99,
                ..Registry::default()
            })
            .unwrap(),
        ] {
            let d = Scratch::new();
            std::fs::write(d.0.join(NAME), &bytes).unwrap();
            let (w, t) = super::tests::launch(&d.0);
            let first = super::tests::wait(&w, 1).unwrap()[0].1;
            unsafe {
                SendMessageW(first, WM_COMMAND, ui::NEW as usize, 0);
                SendMessageW(first, WM_COMMAND, ui::PAUSE_ALL as usize, 0);
            }
            assert_eq!(w.lock().unwrap().len(), 1);
            assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(), bytes);
            unsafe {
                SendMessageW(first, WM_CLOSE, 0, 0);
            }
            t.join().unwrap().unwrap();
            assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(), bytes);
        }
    }
    #[test]
    fn sixteen_hidden_native_instances_restore_and_seventeenth_is_rejected() {
        let d = Scratch::new();
        let mut registry = Registry::default();
        for _ in 1..16 {
            registry.create().unwrap();
        }
        let mut seed = InstanceStore::open(&d.0, NAME).unwrap();
        seed.save(registry.clone()).unwrap();
        let (w, t) = super::tests::launch(&d.0);
        let windows = match super::tests::wait(&w, 16) {
            Ok(v) => v,
            Err(e) => {
                for (_, h) in w.lock().unwrap().clone() {
                    unsafe {
                        PostMessageW(h, SUSPEND, 0, 0);
                    }
                }
                let ended = t.join();
                panic!("{e}; supervisor={ended:?}")
            }
        };
        let first = windows.iter().find(|v| v.0 == 0).unwrap().1;
        for &(_, h) in &windows {
            assert_eq!(unsafe { IsWindowVisible(h) }, 0);
            assert_ne!(unsafe { GetForegroundWindow() }, h);
        }
        let bytes = std::fs::read(d.0.join(NAME)).unwrap();
        unsafe {
            SendMessageW(first, WM_COMMAND, ui::NEW as usize, 0);
        }
        assert_eq!(w.lock().unwrap().len(), 16);
        assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(), bytes);
        unsafe {
            SendMessageW(first, WM_COMMAND, ui::PAUSE_ALL as usize, 0);
        }
        t.join().unwrap().unwrap();
        let r = InstanceStore::open(&d.0, NAME).unwrap().value.unwrap();
        assert!(r.slots.iter().all(|s| s.life == Life::Paused));
    }
    #[test]
    fn stale_registry_blocks_native_create_pause_and_close_without_overwrite() {
        let d = Scratch::new();
        let mut seed = InstanceStore::open(&d.0, NAME).unwrap();
        seed.save(Registry::default()).unwrap();
        let (w, t) = super::tests::launch(&d.0);
        let first = super::tests::wait(&w, 1).unwrap()[0].1;
        let mut bytes = std::fs::read(d.0.join(NAME)).unwrap();
        bytes.push(b' ');
        std::fs::write(d.0.join(NAME), &bytes).unwrap();
        unsafe {
            SendMessageW(first, WM_COMMAND, ui::NEW as usize, 0);
            SendMessageW(first, WM_COMMAND, ui::PAUSE_ALL as usize, 0);
            SendMessageW(first, WM_CLOSE, 0, 0);
        }
        assert_ne!(unsafe { IsWindow(first) }, 0);
        assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(), bytes);
        unsafe {
            PostMessageW(first, SUSPEND, 0, 0);
        }
        t.join().unwrap().unwrap();
        assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(), bytes);
    }
}

#[cfg(test)]
mod automatic_restore_tests {
    use super::*;
    use crate::test_support::Scratch;
    #[test]
    fn restore_plan_preserves_sixteen_slots_generation_and_disabled_closed_identities() {
        let d=Scratch::new();let mut registry=Registry::default();
        for _ in 1..16 {registry.create().unwrap();}
        registry.pause_all();registry.slots[15].generation=7;registry.slots[14].life=Life::Closed;
        for i in 0..16 {
            let id=harbor_widget_style::runtime::Identity::new(&registry.directory(&d.0,i),harbor_widget_style::Kind::Clock,"primary").unwrap();
            let mut store=id.open().unwrap();let mut p=store.preferences().clone();p.enabled=i==1||i==14||i==15;store.save(&p).unwrap();
        }
        let before=registry.clone();assert_eq!(restore_indices(&d.0,&registry).unwrap(),vec![1,15]);assert_eq!(registry,before);
        let stale=d.0.join("instances/slot-16/generation-6");let id=harbor_widget_style::runtime::Identity::new(&stale,harbor_widget_style::Kind::Clock,"primary").unwrap();
        let mut store=id.open().unwrap();let mut p=store.preferences().clone();p.enabled=true;store.save(&p).unwrap();
        assert_eq!(restore_indices(&d.0,&registry).unwrap(),vec![1,15]);
    }
    #[test]
    fn native_restore_of_disabled_profile_exits_without_creating_any_window_or_registry() {
        let d=Scratch::new();run_restored(Config::default(),&d.0,false).unwrap();
        assert!(!d.0.join(NAME).exists());assert!(!d.0.join("WidgetStyles").exists());
        assert!(harbor_widget_style::native::runtime::owned_windows().iter().all(|(_,m)|m.identity.directory()!=d.0));
    }
    #[test]
    fn automatic_restore_keeps_corrupt_registry_bytes_and_does_not_fallback() {
        let d=Scratch::new();std::fs::write(d.0.join(NAME),b"{").unwrap();
        assert!(run_restored(Config::default(),&d.0,false).is_err());assert_eq!(std::fs::read(d.0.join(NAME)).unwrap(),b"{");
    }
}
