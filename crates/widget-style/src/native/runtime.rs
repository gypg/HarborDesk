//! Production adapter: Store, HWND, commands and monitor share one identity.
use super::*;
use crate::runtime::{Identity, Seed};
use harbor_widget_layout::{native as layout, Prefs};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};

pub use crate::runtime::should_restore;
pub const THEME_FIRST: u32 = 0x6040;
pub const LOCK: u32 = 0x6050;
pub const SCALE_FIRST: u32 = 0x6060;
pub const RELOAD: u32 = 0x6080;
pub const SCALES: &[u16] = &[
    50, 60, 70, 75, 80, 90, 100, 110, 120, 125, 130, 140, 150, 160, 170, 180, 190, 200, 210, 220,
    230, 240, 250, 260, 270, 280, 290, 300,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaintMode {
    Background,
    Content,
}

#[derive(Clone, Copy)]
pub struct Consumer {
    /// Apply memory + actual window layout, without writing feature sidecars.
    /// Win32 can re-enter: release the feature's state borrow before resizing.
    pub layout: fn(HWND, Prefs) -> Result<(), String>,
    pub paint: PaintMode,
}

#[derive(Clone)]
struct Entry {
    identity: Identity,
    consumer: Consumer,
}
#[derive(Clone)]
struct Published {
    identity: Identity,
    snapshot: Snapshot,
}
thread_local! {
    static ENTRIES: RefCell<HashMap<HWND, Entry>> = RefCell::new(HashMap::new());
    static BUSY: RefCell<std::collections::HashSet<HWND>> = RefCell::new(std::collections::HashSet::new());
}
fn published() -> &'static Mutex<HashMap<HWND, Published>> {
    static MAP: OnceLock<Mutex<HashMap<HWND, Published>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
fn entry(hwnd: HWND) -> Option<Entry> {
    ENTRIES.with(|e| e.borrow().get(&hwnd).cloned())
}
pub fn is_attached(hwnd: HWND) -> bool {
    entry(hwnd).is_some()
}
fn busy(hwnd: HWND) -> bool {
    BUSY.with(|b| b.borrow().contains(&hwnd))
}
struct Guard(HWND);
impl Guard {
    fn enter(hwnd: HWND) -> Self {
        BUSY.with(|b| b.borrow_mut().insert(hwnd));
        Self(hwnd)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        BUSY.with(|b| b.borrow_mut().remove(&self.0));
    }
}
fn publish(hwnd: HWND) {
    let Some(e) = entry(hwnd) else { return };
    if let Some(snapshot) = super::snapshot(hwnd) {
        published()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                hwnd,
                Published {
                    identity: e.identity,
                    snapshot,
                },
            );
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Monitor {
    pub identity: Identity,
    pub applied: Preferences,
    pub persisted: Option<Preferences>,
    pub storage_error: Option<String>,
    pub bounds: Bounds,
    pub visible: bool,
    pub backend: String,
    pub notice: String,
    pub writable: bool,
}

/// Cross-thread readback; never sends a message while holding the registry lock.
pub fn monitor(hwnd: HWND) -> Result<Monitor, String> {
    let p = published()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&hwnd)
        .cloned()
        .ok_or("窗口没有统一样式身份")?;
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != std::process::id() || unsafe { IsWindow(hwnd) } == 0 {
        return Err("统一样式窗口已经退出".into());
    }
    let (persisted, storage_error) = match p.identity.open() {
        Ok(s) => (s.is_persisted().then(|| s.preferences().clone()), None),
        Err(error) => (None, Some(error)),
    };
    Ok(Monitor {
        identity: p.identity,
        applied: p.snapshot.preferences,
        persisted,
        storage_error,
        bounds: capture(hwnd)?,
        visible: unsafe { IsWindowVisible(hwnd) } != 0,
        backend: p.snapshot.backend.label().into(),
        notice: p.snapshot.notice,
        writable: p.snapshot.writable,
    })
}

/// Snapshot all owned identities without enumerating or touching foreign HWNDs.
pub fn monitors() -> Vec<Result<Monitor, String>> {
    let windows: Vec<_> = published()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .copied()
        .collect();
    windows.into_iter().map(monitor).collect()
}

/// Host monitoring can target the same owned HWND instead of matching titles.
pub fn owned_windows() -> Vec<(HWND, Monitor)> {
    let windows: Vec<_> = published()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .copied()
        .collect();
    windows
        .into_iter()
        .filter_map(|h| monitor(h).ok().map(|m| (h, m)))
        .collect()
}

fn append_runtime_menu(hwnd: HWND, profiles: usize) -> Result<(), String> {
    unsafe {
        let root = GetMenu(hwnd);
        if root == 0 {
            return Err("组件缺少原生菜单".into());
        }
        let pop = CreatePopupMenu();
        if pop == 0 {
            return Err("创建统一实例菜单失败".into());
        }
        let append = |id: u32, text: &str| {
            AppendMenuW(pop, MF_STRING, id as usize, wide(text).as_ptr()) != 0
        };
        let ok = append(LOCK, "锁定此实例位置")
            && append(RELOAD, "重新读取此实例样式")
            && (0..profiles).all(|i| append(THEME_FIRST + i as u32, &format!("主题 {}", i + 1)))
            && SCALES
                .iter()
                .enumerate()
                .all(|(i, n)| append(SCALE_FIRST + i as u32, &format!("此实例缩放 {n}%")))
            && AppendMenuW(root, MF_POPUP, pop as usize, wide("统一实例(&I)").as_ptr()) != 0;
        if !ok {
            DestroyMenu(pop);
            return Err("写入统一实例菜单失败".into());
        }
        // The existing material menu remains last: style42's menu lookup stays valid.
        super::append_menu(root)?;
        DrawMenuBar(hwnd);
        Ok(())
    }
}

pub fn attach(
    hwnd: HWND,
    identity: Identity,
    seed: Seed,
    consumer: Consumer,
) -> Result<(), String> {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    // The adapter and the feature's TLS must live on the HWND owner thread.
    if pid != std::process::id()
        || tid != unsafe { GetCurrentThreadId() }
        || is_attached(hwnd)
        || super::snapshot(hwnd).is_some()
    {
        return Err("样式只能绑定本线程自有、尚未绑定的组件窗口".into());
    }
    let mut map = published().lock().unwrap_or_else(|e| e.into_inner());
    if map.values().any(|e| e.identity == identity) {
        return Err("同一组件实例样式已经绑定窗口".into());
    }
    let store = identity.open().and_then(|mut s| {
        s.seed(seed.preferences(identity.kind())?)?;
        Ok(s)
    });
    let e = Entry {
        identity: identity.clone(),
        consumer,
    };
    let mut h = host(identity.kind(), 0, store, false);
    h.profile = h.prefs.theme;
    let prefs = h.prefs.clone();
    let writable = h.store.is_some();
    // Reserve the identity before any re-entrant window operation.
    map.insert(
        hwnd,
        Published {
            identity,
            snapshot: Snapshot {
                preferences: prefs.clone(),
                profile: h.profile,
                backend: h.backend,
                notice: h.notice.clone(),
                writable,
            },
        },
    );
    drop(map);
    ENTRIES.with(|entries| entries.borrow_mut().insert(hwnd, e));
    let result = (|| {
        let _guard = Guard::enter(hwnd);
        append_runtime_menu(hwnd, prefs.kind.profiles())?;
        attach_host(hwnd, h)?;
        (consumer.layout)(
            hwnd,
            Prefs {
                locked: prefs.locked,
                scale: prefs.scale,
            },
        )?;
        if prefs.placed {
            restore_bounds(hwnd, prefs.bounds)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        detach(hwnd);
        return Err(error);
    }
    // Corrupt/future style opens a readable window with its exact error in monitor.
    if writable {
        if let Err(error) = activate(hwnd) {
            with(hwnd, |h| h.notice = error);
        }
    }
    sync(hwnd);
    publish(hwnd);
    Ok(())
}

fn detach(hwnd: HWND) {
    ENTRIES.with(|e| e.borrow_mut().remove(&hwnd));
    HOSTS.with(|h| h.borrow_mut().remove(&hwnd));
    published()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&hwnd);
}

/// All material/color/layout edits use the same Store transaction and identity.
pub(super) fn edit(hwnd: HWND, change: impl FnOnce(&mut Preferences)) -> Result<(), String> {
    let e = entry(hwnd).ok_or("组件样式未绑定")?;
    if busy(hwnd) {
        return Err("组件样式正在应用".into());
    }
    let _guard = Guard::enter(hwnd);
    let result = outside(hwnd, |h| {
        if h.store.is_none() {
            return Err(format!("组件样式只读：{}", h.notice));
        }
        let old = h.prefs.clone();
        let old_bounds = capture(hwnd)?;
        let old_profile = h.profile;
        let mut next = old.clone();
        change(&mut next);
        next.validate(next.kind)?;
        if next.kind != old.kind {
            return Err("组件样式身份不可更改".into());
        }
        let layout_changed = (old.locked, old.scale) != (next.locked, next.scale);
        let bounds_changed = old.bounds != next.bounds && next.placed;
        h.prefs = next;
        h.profile = h.prefs.theme;
        let apply: Result<(), String> = (|| {
            prepare(hwnd, h)?;
            if layout_changed {
                (e.consumer.layout)(
                    hwnd,
                    Prefs {
                        locked: h.prefs.locked,
                        scale: h.prefs.scale,
                    },
                )?;
            }
            if bounds_changed {
                restore_bounds(hwnd, h.prefs.bounds)?;
            }
            if h.prefs.placed {
                h.prefs.bounds = capture(hwnd)?;
            }
            h.store.as_mut().ok_or("组件样式只读")?.save(&h.prefs)?;
            Ok(())
        })();
        if let Err(error) = apply {
            h.prefs = old;
            h.profile = old_profile;
            let material = prepare(hwnd, h);
            let layout = if layout_changed {
                (e.consumer.layout)(
                    hwnd,
                    Prefs {
                        locked: h.prefs.locked,
                        scale: h.prefs.scale,
                    },
                )
            } else {
                Ok(())
            };
            let bounds = restore_exact(hwnd, old_bounds);
            let rollback = material.and(layout).and(bounds);
            return Err(match rollback {
                Ok(()) => format!("统一样式未保存：{error}"),
                Err(r) => format!("统一样式未保存：{error}；回退失败：{r}"),
            });
        }
        h.notice.clear();
        Ok(())
    })
    .unwrap_or_else(|| Err("组件样式宿主正在退出".into()));
    if let Err(error) = &result {
        with(hwnd, |h| h.notice = error.clone());
    }
    drop(_guard);
    sync(hwnd);
    redraw(hwnd);
    publish(hwnd);
    result
}

fn restore_exact(hwnd: HWND, b: Bounds) -> Result<(), String> {
    if unsafe {
        SetWindowPos(
            hwnd,
            0,
            b.x,
            b.y,
            b.width,
            b.height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    } == 0
    {
        Err("回退统一样式窗口边界失败".into())
    } else {
        Ok(())
    }
}

pub fn set_layout(hwnd: HWND, prefs: Prefs) -> Result<(), String> {
    edit(hwnd, |p| {
        p.locked = prefs.locked;
        p.scale = prefs.scale;
    })
}
pub fn set_bounds(hwnd: HWND, bounds: Bounds) -> Result<(), String> {
    edit(hwnd, |p| {
        p.placed = true;
        p.bounds = bounds;
    })
}
pub fn set_theme(hwnd: HWND, theme: usize) -> Result<(), String> {
    edit(hwnd, |p| p.theme = theme)
}

/// Transaction for an existing feature editor that changes several common fields.
pub fn update(hwnd: HWND, change: impl FnOnce(&mut Preferences)) -> Result<(), String> {
    edit(hwnd, change)
}

/// Hidden owned-window replay, shared by the production consumer crate tests.
#[doc(hidden)]
pub fn verify_consumer(hwnd: HWND) -> Result<(), String> {
    let initial = monitor(hwnd)?;
    let original_kind = initial.identity.kind();
    if initial.visible {
        return Err("D08 消费者复验必须使用自有隐藏窗口".into());
    }
    fixture_source(hwnd, true);
    let old = capture(hwnd)?;
    let scale = if original_kind == Kind::Clock {
        150
    } else {
        125
    };
    set_layout(
        hwnd,
        Prefs {
            locked: true,
            scale,
        },
    )?;
    if capture(hwnd)? == old {
        return Err("生产消费者没有应用缩放到原生窗口".into());
    }
    if dispatch(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0) != Some(0) {
        return Err("生产消费者没有应用锁定到原生移动".into());
    }
    unsafe {
        SendMessageW(hwnd, WM_COMMAND, (THEME_FIRST + 2) as usize, 0);
    }
    verify_materials(hwnd, original_kind.directory())?;
    select_color(hwnd, PANEL_COLOR, 0x28496a)?;
    let same_identity = monitor(hwnd)?;
    let watched = std::thread::spawn(move || monitor(hwnd))
        .join()
        .map_err(|_| "监控线程异常")??;
    if same_identity.identity != watched.identity
        || same_identity.applied != watched.applied
        || watched.persisted.as_ref() != Some(&watched.applied)
        || (
            watched.applied.scale,
            watched.applied.locked,
            watched.applied.theme,
        ) != (scale, true, 2)
    {
        return Err("生产消费者与跨线程监控/Store 身份或状态不一致".into());
    }
    // A normal position persistence pass must not replace a selected material.
    remember_bounds(hwnd)?;
    if super::snapshot(hwnd)
        .is_none_or(|s| s.preferences.appearances[s.profile].material != Material::Solid)
    {
        return Err("保存窗口位置覆盖了已选择的统一材质".into());
    }
    if let Some(output) = std::env::var_os("HARBOR_D08_EVIDENCE") {
        let directory = std::path::PathBuf::from(output);
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        std::fs::write(
            directory.join(format!("{}-consumer.json", original_kind.directory())),
            serde_json::to_vec_pretty(&watched).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn reload(hwnd: HWND) -> Result<(), String> {
    let e = entry(hwnd).ok_or("组件样式未绑定")?;
    let store = e.identity.open()?;
    let next = store.preferences().clone();
    let enabled = next.enabled;
    let _guard = Guard::enter(hwnd);
    let result = outside(hwnd, |h| {
        let old = h.prefs.clone();
        let b = capture(hwnd)?;
        h.prefs = next;
        h.profile = h.prefs.theme;
        let result = prepare(hwnd, h)
            .and_then(|()| {
                (e.consumer.layout)(
                    hwnd,
                    Prefs {
                        locked: h.prefs.locked,
                        scale: h.prefs.scale,
                    },
                )
            })
            .and_then(|()| {
                if h.prefs.placed {
                    restore_bounds(hwnd, h.prefs.bounds)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = result {
            h.prefs = old;
            h.profile = h.prefs.theme;
            let _ = prepare(hwnd, h);
            let _ = (e.consumer.layout)(
                hwnd,
                Prefs {
                    locked: h.prefs.locked,
                    scale: h.prefs.scale,
                },
            );
            let _ = restore_exact(hwnd, b);
            return Err(error);
        }
        h.store = Some(store);
        h.notice.clear();
        Ok(())
    })
    .unwrap_or_else(|| Err("组件样式宿主正在退出".into()));
    drop(_guard);
    sync(hwnd);
    publish(hwnd);
    redraw(hwnd);
    if result.is_ok() && !enabled {
        // External disable uses the same identity and leaves its persisted bounds.
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    result
}

fn sync(hwnd: HWND) {
    super::sync_menu(hwnd);
    let Some(s) = super::snapshot(hwnd) else {
        return;
    };
    unsafe {
        let root = GetMenu(hwnd);
        let pop = GetSubMenu(root, GetMenuItemCount(root) - 2);
        CheckMenuItem(
            pop,
            LOCK,
            MF_BYCOMMAND
                | if s.preferences.locked {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
        );
        for i in 0..s.preferences.kind.profiles() {
            CheckMenuItem(
                pop,
                THEME_FIRST + i as u32,
                MF_BYCOMMAND
                    | if i == s.profile {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
            );
            EnableMenuItem(
                pop,
                THEME_FIRST + i as u32,
                MF_BYCOMMAND | if s.writable { MF_ENABLED } else { MF_GRAYED },
            );
        }
        for (i, scale) in SCALES.iter().enumerate() {
            CheckMenuItem(
                pop,
                SCALE_FIRST + i as u32,
                MF_BYCOMMAND
                    | if *scale == s.preferences.scale {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
            );
            EnableMenuItem(
                pop,
                SCALE_FIRST + i as u32,
                MF_BYCOMMAND
                    | if s.writable && (s.preferences.kind != Kind::Clock || *scale % 10 == 0) {
                        MF_ENABLED
                    } else {
                        MF_GRAYED
                    },
            );
        }
        EnableMenuItem(
            pop,
            LOCK,
            MF_BYCOMMAND | if s.writable { MF_ENABLED } else { MF_GRAYED },
        );
        EnableMenuItem(
            GetSystemMenu(hwnd, 0),
            SC_MOVE,
            MF_BYCOMMAND
                | if s.preferences.locked {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                },
        );
    }
}

/// Forward at the beginning of the production WndProc, outside feature borrows.
pub fn dispatch(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let e = entry(hwnd)?;
    if busy(hwnd) {
        return None;
    }
    if msg == WM_NCDESTROY {
        detach(hwnd);
        return None;
    }
    let s = super::snapshot(hwnd)?;
    if s.preferences.locked {
        if let Some(result) = unsafe { layout::locked_move(hwnd, msg, w, l) } {
            return Some(result);
        }
    }
    if msg == WM_COMMAND && l == 0 && w >> 16 == 0 {
        let id = w as u32;
        let result = if id == LOCK {
            Some(set_layout(
                hwnd,
                Prefs {
                    locked: !s.preferences.locked,
                    scale: s.preferences.scale,
                },
            ))
        } else if let Some(scale) = id
            .checked_sub(SCALE_FIRST)
            .and_then(|i| SCALES.get(i as usize))
        {
            Some(set_layout(
                hwnd,
                Prefs {
                    locked: s.preferences.locked,
                    scale: *scale,
                },
            ))
        } else if (THEME_FIRST..THEME_FIRST + s.preferences.kind.profiles() as u32).contains(&id) {
            Some(set_theme(hwnd, (id - THEME_FIRST) as usize))
        } else if id == RELOAD {
            Some(reload(hwnd))
        } else {
            None
        };
        if let Some(result) = result {
            if let Err(error) = result {
                with(hwnd, |h| h.notice = error);
                publish(hwnd);
            }
            return Some(0);
        }
    }
    // Content consumers keep clock/media painting. They call native::paint first.
    if msg == WM_PAINT && e.consumer.paint == PaintMode::Content {
        return None;
    }
    if msg == WM_COMMAND && l != 0 {
        return None;
    }
    if matches!(msg, WM_MOVE | WM_SIZE) {
        with(hwnd, |h| h.frame = None);
        publish(hwnd);
        return None;
    }
    if msg == WM_DPICHANGED {
        with(hwnd, |h| h.frame = None);
        return None;
    }
    let result = super::handle_message(hwnd, msg, w, l);
    if msg == WM_INITMENUPOPUP {
        sync(hwnd);
    }
    publish(hwnd);
    result
}

// kernel32 import kept local; no extra windows-sys feature required by consumers.
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[cfg(test)]
mod tests;
