//! 一个 UI 线程、一个 Session/Store；每个顶层集合各有一个独立 HWND。
use crate::{
    desktop::{self, DesktopRoots, Watcher},
    model::{Appearance, Material},
    view::{self, Drag, DropAction, Rect},
    Bounds, Collection, Layout, Mode, Session, State, DEFAULT_COLLECTION_ID,
};
use harbor_app_preferences::{
    load_from_env, resolve_data_root,
    runtime::{preferences_changed_message, resolve_theme_palette},
    tr, Preferences, UiThemePalette,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr::null,
    rc::Rc,
    sync::mpsc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, GetCapture, ReleaseCapture, SetCapture},
        Shell::{
            DragAcceptFiles, DragFinish, DragQueryFileW, SHGetFileInfoW, ShellExecuteW,
            SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDockOrganizer45";
const WAKE: u32 = WM_APP + 0x451;
const TICK: usize = 451;
const LONG_PRESS: usize = 452;
const CMD_NEW: u16 = 101;
const CMD_TAB: u16 = 102;
const CMD_CLOSE: u16 = 103;
const CMD_LAYOUT: u16 = 104;
const CMD_FOLD: u16 = 105;
const CMD_LOCK: u16 = 106;
const CMD_SMALL: u16 = 107;
const CMD_LARGE: u16 = 108;
const CMD_NAMES: u16 = 109;
const CMD_LIQUID: u16 = 110;
const CMD_FROST: u16 = 111;
const CMD_CLEAR: u16 = 112;
const CMD_REMOVE: u16 = 113;
const CMD_ARCHIVE: u16 = 114;
const CMD_RESTORE: u16 = 115;
const CMD_RENAME: u16 = 116;
const CMD_SHORTCUT: u16 = 117;
const CMD_RESET: u16 = 118;
const CMD_SEARCH: u16 = 119;
const CMD_DETACH: u16 = 120;
const CMD_RENAME_TAB: u16 = 121;
const CMD_QUIT: u16 = 122;
const CMD_MOVE: u16 = 123;
const CMD_SPACING: u16 = 124;
const CMD_OPEN: u16 = 125;
const CMD_COLLECT: u16 = 126;
const CMD_ACCENT: u16 = 127;
fn rgb(color: u32) -> u32 {
    ((color & 0xff) << 16) | (color & 0x00ff00) | ((color >> 16) & 0xff)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn err(label: &str) -> String {
    format!("{label}：{}", std::io::Error::last_os_error())
}
fn physical(v: i32, dpi: u32) -> i32 {
    ((v as i64 * dpi as i64) / 96) as i32
}
fn dip(v: i32, dpi: u32) -> i32 {
    ((v as i64 * 96) / dpi.max(1) as i64) as i32
}
fn xy(l: LPARAM) -> (i32, i32) {
    (
        (l as u16) as i16 as i32,
        ((l as usize >> 16) as u16) as i16 as i32,
    )
}

#[derive(Clone)]
struct Visual {
    id: String,
    state: State,
    generation: u64,
    scroll: i32,
    tab_offset: i32,
    query: String,
    selected: Option<String>,
    drag: Option<Drag>,
    status: String,
}
struct Host {
    hwnd: Cell<HWND>,
    dpi: Cell<u32>,
    hidden: Cell<bool>,
    prefs: RefCell<Preferences>,
    palette: Cell<UiThemePalette>,
    visual: RefCell<Visual>,
    sender: mpsc::Sender<Event>,
    ghost: Cell<HWND>,
    material_backend: RefCell<String>,
    peers: RefCell<Vec<(String, HWND)>>,
    paints: Cell<usize>,
    closes: Cell<usize>,
    destroys: Cell<usize>,
    defaults: Cell<usize>,
}
#[derive(Debug)]
enum Event {
    Command(String, u16),
    Activate(String, String),
    Drop(DropAction, u64),
    Geometry(String, Bounds),
    Import(String, Vec<PathBuf>),
    Destroyed(String, HWND),
}
struct App {
    session: Session,
    hosts: BTreeMap<String, Rc<Host>>,
    roots: Option<DesktopRoots>,
    watcher: Option<Watcher>,
    sender: mpsc::Sender<Event>,
    receiver: mpsc::Receiver<Event>,
    generation: u64,
    stopping: bool,
    hidden: bool,
    quit: bool,
    errors: Vec<String>,
    native_fail_after: Option<usize>,
    created_total: usize,
}
impl App {
    fn new(session: Session, roots: Option<DesktopRoots>, hidden: bool) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            session,
            hosts: BTreeMap::new(),
            roots,
            watcher: None,
            sender,
            receiver,
            generation: 0,
            stopping: false,
            hidden,
            quit: false,
            errors: Vec::new(),
            native_fail_after: None,
            created_total: 0,
        }
    }
    // 只有消息循环修改 Session。窗口过程只拥有 Host 和显示快照，不保存 App 指针。
    unsafe fn reconcile(&mut self) -> Result<(), String> {
        let enabled = self
            .session
            .state()
            .collection(DEFAULT_COLLECTION_ID)
            .is_some_and(|c| c.appearance.enabled);
        let wanted: Vec<_> = self
            .session
            .state()
            .collections
            .iter()
            .filter(|c| enabled && c.parent.is_none() && c.appearance.enabled)
            .map(|c| c.id.clone())
            .collect();
        // 首标签提升时把原 HWND 改绑到新宿主；模型提交完成后才发同步窗口消息。
        let rekeys: Vec<_> = self
            .hosts
            .keys()
            .filter(|id| !wanted.contains(id))
            .filter_map(|id| {
                let candidate = self
                    .session
                    .state()
                    .host_id(id)
                    .filter(|next| {
                        wanted.contains(&next.to_string()) && !self.hosts.contains_key(*next)
                    })
                    .map(str::to_owned)
                    .or_else(|| {
                        self.hosts[id]
                            .visual
                            .borrow()
                            .state
                            .tabs(id)
                            .iter()
                            .map(|c| c.id.clone())
                            .find(|next| wanted.contains(next) && !self.hosts.contains_key(next))
                    });
                candidate.map(|next| (id.clone(), next))
            })
            .collect();
        for (old, new) in rekeys {
            if let Some(h) = self.hosts.remove(&old) {
                h.visual.borrow_mut().id = new.clone();
                self.hosts.insert(new, h);
            }
        }
        let mut added = Vec::new();
        for id in &wanted {
            if !self.hosts.contains_key(id) {
                if self
                    .native_fail_after
                    .is_some_and(|n| self.created_total >= n)
                {
                    for id in added {
                        if let Some(h) = self.hosts.remove(&id) {
                            h.stop();
                        }
                    }
                    return Err("QA 注入：创建独立宿主失败".into());
                }
                let h = Host::new(
                    id.clone(),
                    self.session.state().clone(),
                    self.generation,
                    self.sender.clone(),
                );
                if let Err(e) = h.create(self.hidden) {
                    for id in added {
                        if let Some(h) = self.hosts.remove(&id) {
                            h.stop();
                        }
                    }
                    return Err(e);
                }
                self.created_total += 1;
                added.push(id.clone());
                self.hosts.insert(id.clone(), h);
            }
        }
        for id in &wanted {
            self.hosts[id].configure(id, self.session.state(), self.generation, self.hidden)?;
        }
        let old: Vec<_> = self
            .hosts
            .keys()
            .filter(|id| !wanted.contains(id))
            .cloned()
            .collect();
        for id in old {
            if let Some(h) = self.hosts.remove(&id) {
                h.stop();
            }
        }
        let peers: Vec<_> = self
            .hosts
            .iter()
            .map(|(id, h)| (id.clone(), h.hwnd.get()))
            .collect();
        for h in self.hosts.values() {
            *h.peers.borrow_mut() = peers.clone();
        }
        Ok(())
    }
    unsafe fn change<T>(
        &mut self,
        f: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.stopping {
            return Err("收纳正在退出".into());
        }
        let before = self.session.state().clone();
        let keys: Vec<_> = self
            .hosts
            .iter()
            .map(|(id, h)| (id.clone(), h.clone()))
            .collect();
        let result = self.session.edit(|s| {
            let value = f(s)?;
            s.sync_presentation();
            Ok(value)
        })?;
        self.generation += 1;
        if let Err(error) = self.reconcile() {
            self.native_fail_after = None;
            let rollback = self.session.edit(|s| {
                *s = before;
                Ok(())
            });
            // 移除尚未确认的运行时映射，保留仍活着的原 HWND 后再恢复。
            let current = std::mem::take(&mut self.hosts);
            for (_, h) in &current {
                if !keys.iter().any(|(_, old)| Rc::ptr_eq(h, old)) {
                    h.stop();
                }
            }
            for (id, h) in keys {
                if IsWindow(h.hwnd.get()) != 0 {
                    h.visual.borrow_mut().id = id.clone();
                    self.hosts.insert(id, h);
                }
            }
            self.generation += 1;
            let runtime = self.reconcile();
            return Err(format!(
                "{error}；状态恢复={rollback:?}；宿主恢复={runtime:?}"
            ));
        }
        self.repaint();
        Ok(result)
    }
    unsafe fn repaint(&self) {
        for h in self.hosts.values() {
            InvalidateRect(h.hwnd.get(), null(), 0);
        }
    }
    unsafe fn poll(&mut self) {
        if self
            .hosts
            .values()
            .any(|h| h.visual.borrow().drag.is_some())
        {
            return;
        }
        if let Some(scan) = self.watcher.as_ref().and_then(Watcher::poll) {
            if !scan.snapshot.complete {
                self.notice(&format!("桌面快照未完成：{}", scan.errors.join("；")));
                return;
            }
            let mut next = self.session.state().clone();
            match next.desktop_sync(&scan.snapshot) {
                Ok(_) if next != *self.session.state() => {
                    if let Err(e) = self.change(|s| {
                        *s = next;
                        Ok(())
                    }) {
                        self.notice(&e);
                    }
                }
                Err(e) => self.notice(&e),
                _ => {}
            }
        }
    }
    fn notice(&mut self, error: &str) {
        self.errors.push(error.into());
        for h in self.hosts.values() {
            h.visual.borrow_mut().status = error.into();
        }
        unsafe {
            self.repaint();
        }
    }
    unsafe fn drop_action(&mut self, action: DropAction, generation: u64) -> Result<(), String> {
        if generation != self.generation {
            return Err("拖动期间集合已改变，保留原布局".into());
        }
        match action {
            DropAction::None => Ok(()),
            DropAction::Reorder { host, tab, to } => self.change(|s| s.move_tab(&host, &tab, to)),
            DropAction::Detach { tab, x, y } => self.change(|s| {
                s.detach_tab(&tab)?;
                let id = s.host_id(&tab).unwrap().to_owned();
                let b = s.collection(&id).unwrap().bounds.unwrap_or_default();
                s.collection_mut(&id).unwrap().bounds = Some(Bounds { x, y, ..b });
                Ok(())
            }),
            DropAction::Merge {
                source,
                target,
                tab_only,
            } => self.change(|s| {
                if tab_only {
                    s.detach_tab(&source)?;
                }
                s.merge_group(&source, &target)
            }),
        }
    }
    unsafe fn drain(&mut self) {
        while let Ok(event) = self.receiver.try_recv() {
            let result = match event {
                Event::Command(id, code) => self.command(&id, code),
                Event::Activate(host, tab) => self.change(|s| s.activate_tab(&host, &tab)),
                Event::Drop(action, generation) => self.drop_action(action, generation),
                Event::Geometry(id, b) => {
                    if self
                        .session
                        .state()
                        .collection(&id)
                        .is_some_and(|c| c.appearance.locked)
                    {
                        Ok(())
                    } else {
                        self.change(|s| {
                            b.validate()?;
                            s.collection_mut(&id).ok_or("宿主已关闭")?.bounds = Some(b);
                            Ok(())
                        })
                    }
                }
                Event::Import(id, paths) => {
                    let mut result = Ok(());
                    for path in paths {
                        if let Err(e) = self.session.import(&id, &path) {
                            result = Err(e);
                            break;
                        }
                    }
                    self.generation += 1;
                    if result.is_ok() {
                        result = self.reconcile();
                    }
                    result
                }
                Event::Destroyed(id, hwnd) => {
                    if self
                        .hosts
                        .get(&id)
                        .is_some_and(|h| h.hwnd.get() == hwnd || h.hwnd.get() == 0)
                    {
                        self.hosts.remove(&id);
                    }
                    Ok(())
                }
            };
            if let Err(e) = result {
                self.notice(&e);
            }
        }
        self.poll();
        if self.hosts.is_empty() && !self.quit {
            self.quit = true;
            PostQuitMessage(0);
        }
    }
    unsafe fn stop(&mut self) {
        self.stopping = true;
        self.watcher = None;
        let hosts = std::mem::take(&mut self.hosts);
        for h in hosts.values() {
            h.stop();
        }
    }
    unsafe fn command(&mut self, id: &str, command: u16) -> Result<(), String> {
        let h = self.hosts.get(id).cloned().ok_or("宿主已关闭")?;
        let v = h.visual.borrow().clone();
        let hwnd = h.hwnd.get();
        let current = self
            .session
            .state()
            .active(id)
            .ok_or("活动标签不存在")?
            .id
            .clone();
        let selected = v.selected.clone();
        if command >= 2000 {
            if let Some(c) = self.session.state().tabs(id).get(command as usize - 2000) {
                let tab = c.id.clone();
                self.change(|s| s.activate_tab(id, &tab))?;
            }
            return Ok(());
        }
        match command {
            CMD_NEW => {
                if let Some(title) = prompt(hwnd, "新建独立收纳", "新建收纳")? {
                    self.change(|s| s.create_collection(&title))?;
                }
            }
            CMD_TAB => {
                if let Some(title) = prompt(hwnd, "新建标签页", "新标签")? {
                    self.change(|s| s.create_tab(id, &title))?;
                }
            }
            CMD_RENAME_TAB => {
                if let Some(title) = prompt(
                    hwnd,
                    "集合改名",
                    &self.session.state().collection(&current).unwrap().title,
                )? {
                    self.change(|s| s.rename(&current, &title))?;
                }
            }
            CMD_CLOSE => {
                let c = self.session.state().collection(&current).unwrap();
                let transfer = if current == DEFAULT_COLLECTION_ID || c.items.is_empty() {
                    false
                } else {
                    match MessageBoxW(hwnd,wide("关闭此收纳？\n是：将引用移到默认集合\n否：移除引用并保留全部实际文件\n取消：保持原样").as_ptr(),wide("关闭收纳").as_ptr(),MB_YESNOCANCEL|MB_DEFBUTTON3){IDCANCEL=>return Ok(()),IDYES=>true,_=>false}
                };
                self.change(|s| s.close_tab(&current, transfer))?;
            }
            CMD_DETACH => {
                self.drop_action(
                    DropAction::Detach {
                        tab: current,
                        x: 160,
                        y: 160,
                    },
                    self.generation,
                )?;
            }
            CMD_LAYOUT | CMD_FOLD | CMD_LOCK | CMD_SMALL | CMD_LARGE | CMD_NAMES | CMD_LIQUID
            | CMD_FROST | CMD_CLEAR | CMD_SPACING => {
                self.change(|s| {
                    let c = s.collection_mut(id).ok_or("宿主已关闭")?;
                    match command {
                        CMD_LAYOUT => {
                            c.layout = if c.layout == Layout::Icons {
                                Layout::List
                            } else {
                                Layout::Icons
                            }
                        }
                        CMD_FOLD => {
                            c.mode = if c.mode == Mode::Expanded {
                                Mode::Collapsed
                            } else {
                                Mode::Expanded
                            }
                        }
                        CMD_LOCK => c.appearance.locked = !c.appearance.locked,
                        CMD_SMALL => {
                            c.appearance.icon_scale =
                                c.appearance.icon_scale.saturating_sub(10).max(50)
                        }
                        CMD_LARGE => {
                            c.appearance.icon_scale = (c.appearance.icon_scale + 10).min(120)
                        }
                        CMD_NAMES => c.appearance.show_names = !c.appearance.show_names,
                        CMD_SPACING => {
                            c.appearance.icon_spacing = (c.appearance.icon_spacing + 4) % 28
                        }
                        CMD_LIQUID => c.appearance.material = Material::Liquid,
                        CMD_FROST => c.appearance.material = Material::Frosted,
                        CMD_CLEAR => c.appearance.material = Material::Transparent,
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            CMD_ACCENT => {
                self.change(|s| {
                    let c = s.collection_mut(&current).ok_or("标签不存在")?;
                    let colors = [0, 0x3584e4, 0x37a878, 0xbc65d8, 0xe58b3d];
                    let at = colors
                        .iter()
                        .position(|v| *v == c.appearance.accent)
                        .unwrap_or(0);
                    c.appearance.accent = colors[(at + 1) % colors.len()];
                    Ok(())
                })?;
            }
            CMD_COLLECT => {
                self.change(|s| {
                    s.new_entries.enabled = !s.new_entries.enabled;
                    Ok(())
                })?;
            }
            CMD_SEARCH => {
                if let Some(q) = prompt(hwnd, "搜索名称或路径", &v.query)? {
                    let mut v = h.visual.borrow_mut();
                    v.query = q;
                    v.scroll = 0;
                }
            }
            CMD_RESET => {
                self.change(|s| {
                    s.reset(&current)?;
                    let host = s.collection_mut(id).unwrap();
                    host.appearance = Appearance::default();
                    host.mode = Mode::Expanded;
                    host.layout = Layout::Icons;
                    host.bounds = None;
                    s.applications_retired = false;
                    s.files_retired = false;
                    s.new_entries = Default::default();
                    Ok(())
                })?;
            }
            CMD_REMOVE => {
                let item = selected.ok_or("请先选择项目")?;
                self.change(|s| s.remove_item(&current, &item))?;
                h.visual.borrow_mut().selected = None;
            }
            CMD_MOVE => {
                let item = selected.ok_or("请先选择项目")?;
                let m = CreatePopupMenu();
                let targets: Vec<_> = self
                    .session
                    .state()
                    .collections
                    .iter()
                    .filter(|c| c.id != current)
                    .map(|c| (c.id.clone(), c.title.clone()))
                    .collect();
                for (n, (_, title)) in targets.iter().enumerate() {
                    AppendMenuW(m, MF_STRING, n + 1000, wide(title).as_ptr());
                }
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                let n = TrackPopupMenu(m, TPM_RETURNCMD, p.x, p.y, 0, hwnd, null());
                DestroyMenu(m);
                if n >= 1000 {
                    if let Some((to, _)) = targets.get(n as usize - 1000) {
                        self.change(|s| s.move_item(&current, to, &item))?;
                    }
                }
            }
            CMD_ARCHIVE | CMD_RESTORE | CMD_RENAME | CMD_SHORTCUT => {
                let item = selected.ok_or("请先选择项目")?;
                let path = self.session.checked_item_path(&current, &item)?;
                if MessageBoxW(
                    hwnd,
                    wide(&format!("对以下文件执行所选操作？\n{}", path.display())).as_ptr(),
                    wide("实际文件操作").as_ptr(),
                    MB_OKCANCEL | MB_DEFBUTTON2,
                ) != IDOK
                {
                    return Ok(());
                }
                match command {
                    CMD_ARCHIVE => self.session.archive(&current, &item)?,
                    CMD_RESTORE => self.session.restore(&current, &item)?,
                    CMD_RENAME => {
                        if let Some(name) = prompt(
                            hwnd,
                            "实际文件新名称（保留扩展名）",
                            &path.file_name().unwrap().to_string_lossy(),
                        )? {
                            self.session.rename_file(&current, &item, &name)?;
                        }
                    }
                    CMD_SHORTCUT => {
                        if let Some(name) = prompt(hwnd, "快捷方式名称", "新快捷方式.lnk")?
                        {
                            self.session.create_shortcut(&current, &item, &name)?;
                        }
                    }
                    _ => {}
                }
                self.generation += 1;
                self.reconcile()?;
            }
            CMD_OPEN => {
                let item = selected.ok_or("请先选择项目")?;
                let path = self.session.checked_item_path(&current, &item)?;
                if ShellExecuteW(
                    hwnd,
                    wide("open").as_ptr(),
                    wide(&path.to_string_lossy()).as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                ) <= 32
                {
                    return Err(err("打开项目"));
                }
            }
            CMD_QUIT => {
                self.stop();
            }
            _ => {}
        }
        self.repaint();
        Ok(())
    }
}
impl Host {
    fn new(id: String, state: State, generation: u64, sender: mpsc::Sender<Event>) -> Rc<Self> {
        let prefs = load_from_env();
        let palette = resolve_theme_palette(prefs.ui_theme);
        Rc::new(Self {
            hwnd: Cell::new(0),
            dpi: Cell::new(96),
            hidden: Cell::new(true),
            prefs: RefCell::new(prefs),
            palette: Cell::new(palette),
            visual: RefCell::new(Visual {
                id,
                state,
                generation,
                scroll: 0,
                tab_offset: 0,
                query: String::new(),
                selected: None,
                drag: None,
                status: String::new(),
            }),
            sender,
            ghost: Cell::new(0),
            material_backend: RefCell::new(String::new()),
            peers: RefCell::new(Vec::new()),
            paints: Cell::new(0),
            closes: Cell::new(0),
            destroys: Cell::new(0),
            defaults: Cell::new(0),
        })
    }
    fn effective_dpi(&self) -> u32 {
        let base = self.dpi.get().max(96);
        let factor = self.prefs.borrow().interface_scale.clamp(75, 200) as f32 / 100.0;
        ((base as f32 * factor).round() as u32).max(48)
    }
    unsafe fn reload_preferences(&self) {
        let next = load_from_env();
        let palette = resolve_theme_palette(next.ui_theme);
        let lang = next.language;
        *self.prefs.borrow_mut() = next;
        self.palette.set(palette);
        let hwnd = self.hwnd.get();
        if hwnd != 0 {
            let title = {
                let v = self.visual.borrow();
                v.state
                    .collection(&v.id)
                    .map(|c| c.title.clone())
                    .unwrap_or_default()
            };
            let prefix = tr(
                lang,
                "HarborDock 收纳",
                "HarborDock 收納",
                "HarborDock Organizer",
            );
            SetWindowTextW(hwnd, wide(&format!("{prefix} · {title}")).as_ptr());
            harbor_app_preferences::ui_kit::apply_window_chrome(hwnd, palette);
            InvalidateRect(hwnd, null(), 1);
        }
    }
    unsafe fn create(self: &Rc<Self>, hidden: bool) -> Result<(), String> {
        self.hidden.set(hidden);
        let class = wide(CLASS);
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.hInstance = GetModuleHandleW(null());
        wc.lpfnWndProc = Some(procedure);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.style = CS_DBLCLKS;
        if RegisterClassExW(&wc) == 0 && GetLastError() != 1410 {
            return Err(err("注册收纳窗口"));
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class.as_ptr(),
            wide("HarborDock 图标收纳").as_ptr(),
            WS_POPUP | WS_THICKFRAME,
            80,
            80,
            260,
            680,
            0,
            0,
            wc.hInstance,
            Rc::as_ptr(self).cast(),
        );
        if hwnd == 0 {
            return Err(err("创建收纳窗口"));
        }
        self.hwnd.set(hwnd);
        self.dpi.set(GetDpiForWindow(hwnd).max(96));
        SetPropW(hwnd, wide("HarborDock.Organizer45.Owned").as_ptr(), hwnd);
        DragAcceptFiles(hwnd, 1);
        SetTimer(hwnd, TICK, 50, None);
        if !hidden {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    unsafe fn configure(
        &self,
        id: &str,
        state: &State,
        generation: u64,
        hidden: bool,
    ) -> Result<(), String> {
        {
            let mut v = self.visual.borrow_mut();
            v.id = id.into();
            v.state = state.clone();
            v.generation = generation;
        }
        let c = state.collection(id).ok_or("窗口宿主不存在")?;
        let b = c.bounds.unwrap_or_else(|| {
            let n = id.as_bytes().last().copied().unwrap_or(0) as i32 % 6;
            Bounds {
                x: 100 + 32 * n,
                y: 100 + 24 * n,
                ..Bounds::default()
            }
        });
        let height = if c.mode == Mode::Collapsed {
            58
        } else {
            b.height
        };
        let hwnd = self.hwnd.get();
        let dpi = self.effective_dpi();
        if SetWindowPos(
            hwnd,
            0,
            b.x,
            b.y,
            physical(b.width, dpi),
            physical(height, dpi),
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) == 0
        {
            return Err(err("布置收纳窗口"));
        }
        let lang = self.prefs.borrow().language;
        let prefix = tr(
            lang,
            "HarborDock 收纳",
            "HarborDock 收納",
            "HarborDock Organizer",
        );
        SetWindowTextW(hwnd, wide(&format!("{prefix} · {}", c.title)).as_ptr());
        let backend = material(hwnd, &c.appearance);
        *self.material_backend.borrow_mut() = backend;
        // 活动标签保持在标题视口内，窄窗口可通过标题区滚轮浏览其他标签。
        let v = self.visual.borrow().clone();
        if let Some((_, g)) = self.geometry(&v) {
            if let Some(index) = v
                .state
                .tabs(id)
                .iter()
                .position(|c| c.id == v.state.active(id).unwrap().id)
            {
                if let Some(r) = g.tabs.get(index) {
                    let right = dip(physical(b.width, dpi), dpi) - 52;
                    let delta = if r.x < 46 {
                        r.x - 46
                    } else if r.x + r.w > right {
                        r.x + r.w - right
                    } else {
                        0
                    };
                    self.visual.borrow_mut().tab_offset = (v.tab_offset + delta).max(0);
                }
            }
        }
        // 兼容合成后端具有真实透明度；不将其记录为 Lume 的独立光学引擎。
        SetLayeredWindowAttributes(
            hwnd,
            0,
            if c.appearance.material == Material::Transparent {
                190
            } else {
                235
            },
            LWA_ALPHA,
        );
        let radius = physical(18, dpi);
        let region = CreateRoundRectRgn(
            0,
            0,
            physical(b.width, dpi) + 1,
            physical(height, dpi) + 1,
            radius,
            radius,
        );
        if region != 0 && SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        if !hidden {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        InvalidateRect(hwnd, null(), 0);
        Ok(())
    }
    unsafe fn cancel(&self) {
        self.visual.borrow_mut().drag = None;
        KillTimer(self.hwnd.get(), LONG_PRESS);
        let ghost = self.ghost.replace(0);
        if ghost != 0 {
            DestroyWindow(ghost);
        }
        if GetCapture() == self.hwnd.get() {
            ReleaseCapture();
        }
    }
    unsafe fn stop(&self) {
        self.cancel();
        let hwnd = self.hwnd.replace(0);
        if hwnd != 0 {
            KillTimer(hwnd, TICK);
            DragAcceptFiles(hwnd, 0);
            RemovePropW(hwnd, wide("HarborDock.Organizer45.Owned").as_ptr());
            DestroyWindow(hwnd);
        }
    }
    fn queue(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            unsafe {
                PostMessageW(self.hwnd.get(), WAKE, 0, 0);
            }
        }
    }
    fn geometry(&self, v: &Visual) -> Option<(Collection, view::Geometry)> {
        let mut c = v.state.active(&v.id)?.clone();
        let mut r: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.hwnd.get(), &mut r);
        }
        let titles = if v.state.tabs(&v.id).len() > 1 {
            v.state
                .tabs(&v.id)
                .iter()
                .map(|c| c.title.clone())
                .collect()
        } else {
            Vec::new()
        };
        let shown = v.state.search(&c.id, &v.query);
        let visible = shown
            .iter()
            .filter_map(|i| c.items.iter().position(|v| v.id == i.id))
            .collect::<Vec<_>>();
        let host = v.state.collection(&v.id)?;
        c.mode = host.mode;
        c.layout = host.layout;
        c.appearance = host.appearance.clone();
        let eff_dpi = self.effective_dpi();
        let mut g = view::layout(
            dip(r.right, eff_dpi),
            dip(r.bottom, eff_dpi),
            &c,
            &titles,
            &visible,
            v.scroll,
        );
        for r in &mut g.tabs {
            r.x -= v.tab_offset;
        }
        Some((c, g))
    }
    unsafe fn paint(&self) {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(self.hwnd.get(), &mut ps);
        if dc == 0 {
            return;
        }
        self.paint_to_dc(dc);
        EndPaint(self.hwnd.get(), &ps);
    }
    unsafe fn paint_to_dc(&self, dc: HDC) {
        let v = self.visual.borrow().clone();
        let s = &v.state;
        let dpi = self.effective_dpi();
        let palette = self.palette.get();
        let lang = self.prefs.borrow().language;
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd.get(), &mut r);
        let mem = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, r.right.max(1), r.bottom.max(1));
        let old = SelectObject(mem, bitmap);
        let c = s.active(&v.id);
        let host = s.collection(&v.id);
        let clear = host.is_some_and(|c| c.appearance.material == Material::Transparent);
        let (bg_color, fg_color, muted_color, status_color, tab_bg) =
            if palette.high_contrast || !palette.dark {
                (
                    if clear {
                        palette.surface
                    } else {
                        palette.background
                    },
                    palette.foreground,
                    palette.muted,
                    palette.accent,
                    palette.surface,
                )
            } else {
                (
                    if clear { 0x0018_1412 } else { 0x0026_1F1C },
                    0x00F8_F4F2,
                    0x00AA_9B94,
                    0x00FF_8F2F,
                    0x0038_2E28,
                )
            };
        let brush = CreateSolidBrush(bg_color);
        FillRect(mem, &r, brush);
        DeleteObject(brush);
        SetBkMode(mem, TRANSPARENT as i32);
        if let Some((c, g)) = self.geometry(&v) {
            let draw = |text: &str, rect: Rect, size: i32, color: u32, flags: u32| {
                let font = CreateFontW(
                    -physical(size, dpi),
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    wide("Segoe UI").as_ptr(),
                );
                let old = SelectObject(mem, font);
                SetTextColor(mem, color);
                let mut r = RECT {
                    left: physical(rect.x, dpi),
                    top: physical(rect.y, dpi),
                    right: physical(rect.x + rect.w, dpi),
                    bottom: physical(rect.y + rect.h, dpi),
                };
                DrawTextW(mem, wide(text).as_ptr(), -1, &mut r, flags);
                SelectObject(mem, old);
                DeleteObject(font);
            };
            draw(
                "▦",
                Rect {
                    x: 15,
                    y: 20,
                    w: 26,
                    h: 30,
                },
                18,
                fg_color,
                DT_CENTER,
            );
            if g.tabs.is_empty() {
                draw(
                    &c.title,
                    Rect {
                        x: 49,
                        y: 17,
                        w: (dip(r.right, dpi) - 104).max(1),
                        h: 38,
                    },
                    14,
                    fg_color,
                    DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            let title_clip = SaveDC(mem);
            IntersectClipRect(
                mem,
                physical(46, dpi),
                0,
                physical(dip(r.right, dpi) - 52, dpi),
                physical(58, dpi),
            );
            for (tab, b) in s.tabs(&v.id).iter().zip(&g.tabs) {
                if tab.id == c.id {
                    rounded(
                        mem,
                        *b,
                        dpi,
                        if tab.appearance.accent == 0 {
                            tab_bg
                        } else {
                            rgb(tab.appearance.accent)
                        },
                        9,
                    );
                }
                draw(
                    &tab.title,
                    *b,
                    13,
                    fg_color,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            RestoreDC(mem, title_clip);
            draw(
                if v.query.is_empty() { "⌕" } else { "⌕●" },
                Rect {
                    x: dip(r.right, dpi) - 48,
                    y: 20,
                    w: 28,
                    h: 28,
                },
                18,
                fg_color,
                DT_CENTER,
            );
            if host.is_some_and(|h| h.mode == Mode::Collapsed) {
                BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
                DeleteObject(bitmap);
                DeleteDC(mem);
                return;
            }
            let saved = SaveDC(mem);
            IntersectClipRect(
                mem,
                physical(g.viewport.x, dpi),
                physical(g.viewport.y, dpi),
                physical(g.viewport.x + g.viewport.w, dpi),
                physical(g.viewport.y + g.viewport.h, dpi),
            );
            for (i, b) in &g.cells {
                if b.y + b.h < g.viewport.y || b.y > g.viewport.y + g.viewport.h {
                    continue;
                }
                let item = &c.items[*i];
                if v.selected.as_deref() == Some(&item.id) {
                    rounded(mem, *b, dpi, 0x00a05a20, 7);
                }
                let list = c.layout == Layout::List;
                let scale = c.appearance.icon_scale as f32 / 100.;
                let side = if list {
                    (24. * scale) as i32
                } else {
                    (44. * scale) as i32
                };
                let ix = if list {
                    b.x + 9
                } else {
                    b.x + (b.w - side) / 2
                };
                let iy = if list {
                    b.y + (b.h - side) / 2
                } else {
                    b.y + (8.5 * scale) as i32
                };
                let mut info: SHFILEINFOW = zeroed();
                let flag = SHGFI_ICON
                    | if list {
                        SHGFI_SMALLICON
                    } else {
                        SHGFI_LARGEICON
                    };
                if SHGetFileInfoW(
                    wide(&item.path).as_ptr(),
                    0,
                    &mut info,
                    size_of::<SHFILEINFOW>() as u32,
                    flag,
                ) != 0
                    && info.hIcon != 0
                {
                    DrawIconEx(
                        mem,
                        physical(ix, dpi),
                        physical(iy, dpi),
                        info.hIcon,
                        physical(side, dpi),
                        physical(side, dpi),
                        0,
                        0,
                        DI_NORMAL,
                    );
                    DestroyIcon(info.hIcon);
                } else {
                    rounded(
                        mem,
                        Rect {
                            x: ix,
                            y: iy,
                            w: side,
                            h: side,
                        },
                        dpi,
                        if item.kind == crate::ItemKind::Folder {
                            0x0066c3e9
                        } else {
                            0x00f9ede6
                        },
                        5,
                    );
                }
                if c.appearance.show_names {
                    draw(
                        &item.name(),
                        if list {
                            Rect {
                                x: b.x + 21 + side,
                                y: b.y + 1,
                                w: (b.w - side - 38).max(1),
                                h: b.h - 2,
                            }
                        } else {
                            Rect {
                                x: b.x - 6,
                                y: iy + side + 5,
                                w: b.w + 12,
                                h: 46,
                            }
                        },
                        11,
                        fg_color,
                        if list {
                            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS
                        } else {
                            DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS
                        },
                    );
                }
            }
            if g.cells.is_empty() {
                draw(
                    if v.query.is_empty() {
                        tr(
                            lang,
                            "把图标放进来\n拖入快捷方式、文件或文件夹",
                            "把圖示放進來\n拖曳捷徑、檔案或資料夾",
                            "Drop icons here\nDrag shortcuts, files, or folders",
                        )
                    } else {
                        tr(
                            lang,
                            "没有找到匹配的项目",
                            "找不到相符的項目",
                            "No matching items",
                        )
                    },
                    Rect {
                        x: 24,
                        y: 150,
                        w: (dip(r.right, dpi) - 48).max(1),
                        h: 80,
                    },
                    13,
                    muted_color,
                    DT_CENTER | DT_WORDBREAK,
                );
            }
            RestoreDC(mem, saved);
            if !v.status.is_empty() {
                draw(
                    &v.status,
                    Rect {
                        x: 20,
                        y: dip(r.bottom, dpi) - 20,
                        w: (dip(r.right, dpi) - 40).max(1),
                        h: 18,
                    },
                    10,
                    status_color,
                    DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            if host.is_some_and(|c| c.appearance.locked) {
                draw(
                    tr(lang, "锁", "鎖", "Lock"),
                    Rect {
                        x: 1,
                        y: 1,
                        w: 24,
                        h: 20,
                    },
                    10,
                    muted_color,
                    DT_CENTER,
                );
            }
        } else if c.is_none() {
            FillRect(mem, &r, GetStockObject(BLACK_BRUSH) as HBRUSH);
        }
        BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bitmap);
        DeleteDC(mem);
    }
}
unsafe fn rounded(dc: HDC, r: Rect, dpi: u32, color: u32, radius: i32) {
    let brush = CreateSolidBrush(color);
    let old = SelectObject(dc, brush);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(
        dc,
        physical(r.x, dpi),
        physical(r.y, dpi),
        physical(r.x + r.w, dpi),
        physical(r.y + r.h, dpi),
        physical(radius * 2, dpi),
        physical(radius * 2, dpi),
    );
    SelectObject(dc, pen);
    SelectObject(dc, old);
    DeleteObject(brush);
}

unsafe fn material(hwnd: HWND, a: &Appearance) -> String {
    // 后端身份固定写入 QA；系统 Acrylic 不冒充上游的光学引擎。
    #[repr(C)]
    struct Accent {
        state: i32,
        flags: i32,
        color: u32,
        animation: i32,
    }
    #[repr(C)]
    struct Data {
        attribute: i32,
        data: *mut Accent,
        size: usize,
    }
    type Set = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    let module = GetModuleHandleW(wide("user32.dll").as_ptr());
    let proc = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
        module,
        b"SetWindowCompositionAttribute\0".as_ptr(),
    );
    let mut accent = Accent {
        state: match a.material {
            Material::Liquid => 4,
            Material::Frosted => 3,
            Material::Transparent => 0,
        },
        flags: 2,
        color: 0xc0201810,
        animation: 0,
    };
    let mut data = Data {
        attribute: 19,
        data: &mut accent,
        size: size_of::<Accent>(),
    };
    if let Some(proc) = proc {
        let set: Set = std::mem::transmute(proc);
        if set(hwnd, &mut data) != 0 {
            return if a.material == Material::Transparent {
                "transparent"
            } else {
                "system-accent"
            }
            .into();
        }
    }
    "opaque-compatible".into()
}

/// 自有编辑对话框，仅用户命令进入；QA 不启动模态输入。
unsafe fn prompt(owner: HWND, title: &str, value: &str) -> Result<Option<String>, String> {
    #[repr(C)]
    struct Dialog {
        edit: Cell<HWND>,
        done: Cell<bool>,
        result: RefCell<Option<String>>,
    }
    unsafe extern "system" fn dlg(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_NCCREATE {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
            return 1;
        }
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Dialog;
        if p.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let d = &*p;
        if msg == WM_COMMAND && (w as u16 == IDOK as u16 || w as u16 == IDCANCEL as u16) {
            if w as u16 == IDOK as u16 {
                let mut text = vec![0u16; GetWindowTextLengthW(d.edit.get()) as usize + 1];
                let n = GetWindowTextW(d.edit.get(), text.as_mut_ptr(), text.len() as i32);
                *d.result.borrow_mut() = Some(String::from_utf16_lossy(&text[..n as usize]));
            }
            d.done.set(true);
            return 0;
        }
        if msg == WM_CLOSE {
            d.done.set(true);
            return 0;
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
    let mut state = Dialog {
        edit: Cell::new(0),
        done: Cell::new(false),
        result: RefCell::new(None),
    };
    let class = wide("HarborOrganizer45Input");
    let mut wc: WNDCLASSEXW = zeroed();
    wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(dlg);
    wc.lpszClassName = class.as_ptr();
    wc.hInstance = GetModuleHandleW(null());
    wc.hbrBackground = (COLOR_WINDOW + 1) as isize;
    RegisterClassExW(&wc);
    let mut r: RECT = zeroed();
    GetWindowRect(owner, &mut r);
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.as_ptr(),
        wide(title).as_ptr(),
        WS_CAPTION | WS_SYSMENU,
        r.left + 20,
        r.top + 40,
        390,
        140,
        owner,
        0,
        wc.hInstance,
        (&mut state as *mut Dialog).cast(),
    );
    if h == 0 {
        return Err(err("创建编辑器"));
    }
    state.edit.set(CreateWindowExW(
        WS_EX_CLIENTEDGE,
        wide("EDIT").as_ptr(),
        wide(value).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        12,
        12,
        345,
        28,
        h,
        201,
        wc.hInstance,
        null(),
    ));
    CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide("确定").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        180,
        52,
        80,
        28,
        h,
        IDOK as isize,
        wc.hInstance,
        null(),
    );
    CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide("取消").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        275,
        52,
        80,
        28,
        h,
        IDCANCEL as isize,
        wc.hInstance,
        null(),
    );
    EnableWindow(owner, 0);
    ShowWindow(h, SW_SHOWNOACTIVATE);
    let mut msg: MSG = zeroed();
    while !state.done.get() {
        let n = GetMessageW(&mut msg, 0, 0, 0);
        if n <= 0 {
            if n == 0 {
                PostQuitMessage(msg.wParam as i32);
            }
            state.done.set(true);
            break;
        }
        if IsDialogMessageW(h, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    DestroyWindow(h);
    EnableWindow(owner, 1);
    Ok(state.result.into_inner())
}

// WndProc 不持有 Session 或 App。任何 Win32 调用之前，Visual 借用均已结束。
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return 1;
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(p);
    let h = Rc::from_raw(p);
    // 同步默认处理与 NCDESTROY 不获取 RefCell 借用；SC_CLOSE 可以重入 WM_CLOSE。
    match msg {
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            h.hwnd.set(0);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_DESTROY => {
            h.destroys.set(h.destroys.get() + 1);
            let id = h.visual.borrow().id.clone();
            h.queue(Event::Destroyed(id, hwnd));
            return 0;
        }
        WM_CLOSE => {
            h.closes.set(h.closes.get() + 1);
            let id = h.visual.borrow().id.clone();
            h.queue(Event::Command(id, CMD_CLOSE));
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_NCCALCSIZE if w != 0 => return 0,
        WM_PAINT => {
            h.paint();
            h.paints.set(h.paints.get() + 1);
            return 0;
        }
        0x0318 => {
            // WM_PRINTCLIENT: render into caller DC for pixel/DPI verification.
            if w != 0 {
                h.paint_to_dc(w as HDC);
            }
            return 0;
        }
        WAKE => return 0,
        WM_TIMER if w == TICK => return 0,
        WM_TIMER if w == LONG_PRESS => {
            KillTimer(hwnd, LONG_PRESS);
            {
                let mut v = h.visual.borrow_mut();
                if let Some(d) = v.drag.as_mut() {
                    d.lifted = true;
                }
            }
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        _ => {}
    }
    let v = h.visual.borrow().clone();
    let dpi = h.dpi.get();
    match msg {
        WM_COMMAND => {
            h.queue(Event::Command(v.id, w as u16));
            0
        }
        WM_CONTEXTMENU => {
            let (mut x, mut y) = xy(l);
            if x == -1 {
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                x = r.left + 20;
                y = r.top + 20;
            }
            let m = CreatePopupMenu();
            let entries = [
                (CMD_OPEN, "打开项目"),
                (CMD_NEW, "新建独立收纳"),
                (CMD_TAB, "新建标签页"),
                (CMD_RENAME_TAB, "集合改名"),
                (CMD_DETACH, "分离当前标签"),
                (CMD_MOVE, "移动选中引用到其他集合"),
                (CMD_CLOSE, "关闭当前标签"),
                (CMD_LAYOUT, "图标 / 列表"),
                (CMD_FOLD, "展开 / 折叠"),
                (CMD_LOCK, "锁定 / 解锁位置"),
                (CMD_SMALL, "图标缩小（最低 50%）"),
                (CMD_LARGE, "图标放大（最高 120%）"),
                (CMD_SPACING, "图标间距（0..24）"),
                (CMD_NAMES, "显示 / 隐藏名称"),
                (CMD_LIQUID, "液态外观 · 系统合成"),
                (CMD_FROST, "磨砂外观 · 系统合成"),
                (CMD_CLEAR, "透明外观"),
                (CMD_SEARCH, "搜索名称或路径"),
                (CMD_ACCENT, "标签强调色（循环）"),
                (CMD_REMOVE, "移出集合（保留文件）"),
                (CMD_ARCHIVE, "归档实际文件…"),
                (CMD_RESTORE, "还原实际文件…"),
                (CMD_RENAME, "实际文件改名…"),
                (CMD_SHORTCUT, "创建实际快捷方式…"),
                (CMD_RESET, "重置当前收纳"),
                (CMD_COLLECT, "开启 / 关闭新增项目收纳"),
                (CMD_QUIT, "退出全部收纳"),
            ];
            for (code, text) in entries {
                AppendMenuW(m, MF_STRING, code as usize, wide(text).as_ptr());
            }
            for (index, c) in v.state.tabs(&v.id).iter().enumerate() {
                AppendMenuW(
                    m,
                    MF_STRING,
                    2000 + index,
                    wide(&format!("切换标签 · {}", c.title)).as_ptr(),
                );
            }
            let code = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
            DestroyMenu(m);
            if code != 0 {
                h.queue(Event::Command(v.id, code as u16));
            }
            0
        }
        WM_NCHITTEST => {
            if v.state
                .collection(&v.id)
                .is_some_and(|c| c.appearance.locked)
            {
                return HTCLIENT as isize;
            }
            let (x, y) = xy(l);
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            (match (
                x < r.left + 6,
                x >= r.right - 6,
                y < r.top + 6,
                y >= r.bottom - 6,
            ) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => HTCLIENT,
            }) as isize
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(l);
            let (x, y) = (dip(x, dpi), dip(y, dpi));
            if let Some((c, g)) = h.geometry(&v) {
                let mut client: RECT = zeroed();
                GetClientRect(hwnd, &mut client);
                if x > dip(client.right, dpi) - 48 && y < 58 {
                    h.queue(Event::Command(v.id, CMD_SEARCH));
                    return 0;
                }
                let locked = v
                    .state
                    .collection(&v.id)
                    .is_some_and(|c| c.appearance.locked);
                let drag = if let Some((index, _)) =
                    g.tabs.iter().enumerate().find(|(_, r)| {
                        r.contains(x, y) && x >= 46 && x < dip(client.right, dpi) - 52
                    }) {
                    let tab = v.state.tabs(&v.id)[index].id.clone();
                    h.queue(Event::Activate(v.id.clone(), tab.clone()));
                    (!locked).then_some(Drag {
                        host: v.id.clone(),
                        tab,
                        start: (x, y),
                        lifted: false,
                        whole_group: false,
                    })
                } else if y < 58 && !locked {
                    Some(Drag {
                        host: v.id.clone(),
                        tab: c.id.clone(),
                        start: (x, y),
                        lifted: true,
                        whole_group: true,
                    })
                } else {
                    None
                };
                if let Some(d) = drag {
                    let lift = d.lifted;
                    h.visual.borrow_mut().drag = Some(d);
                    SetCapture(hwnd);
                    if !lift {
                        SetTimer(hwnd, LONG_PRESS, 350, None);
                    }
                } else if let Some((index, _)) = g
                    .cells
                    .iter()
                    .find(|(_, r)| r.contains(x, y) && g.viewport.contains(x, y))
                {
                    h.visual.borrow_mut().selected = Some(c.items[*index].id.clone());
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(l);
            if let Some(d) = v.drag.as_ref() {
                if !d.lifted
                    && ((dip(x, dpi) - d.start.0).abs() > 10
                        || (dip(y, dpi) - d.start.1).abs() > 10)
                {
                    h.cancel();
                    return 0;
                }
                if d.lifted {
                    let mut at = POINT { x, y };
                    ClientToScreen(hwnd, &mut at);
                    if d.whole_group {
                        SetWindowPos(
                            hwnd,
                            0,
                            at.x - physical(d.start.0, dpi),
                            at.y - physical(d.start.1, dpi),
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    } else if h.ghost.get() == 0 {
                        let ghost = CreateWindowExW(
                            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                            wide("STATIC").as_ptr(),
                            wide("拖动标签 · 松开以合并或分离").as_ptr(),
                            WS_POPUP | WS_BORDER | 0x1,
                            at.x + 12,
                            at.y + 12,
                            220,
                            30,
                            hwnd,
                            0,
                            GetModuleHandleW(null()),
                            null(),
                        );
                        h.ghost.set(ghost);
                        if ghost != 0 && !h.hidden.get() {
                            ShowWindow(ghost, SW_SHOWNOACTIVATE);
                        }
                    } else {
                        SetWindowPos(
                            h.ghost.get(),
                            0,
                            at.x + 12,
                            at.y + 12,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(d) = v.drag.as_ref() {
                let (x, y) = xy(l);
                let mut at = POINT { x, y };
                ClientToScreen(hwnd, &mut at);
                let peers = h.peers.borrow().clone();
                let target = peers
                    .into_iter()
                    .find(|(id, hwnd)| {
                        if id == &v.id || IsWindow(*hwnd) == 0 {
                            return false;
                        }
                        let mut r: RECT = zeroed();
                        GetWindowRect(*hwnd, &mut r) != 0
                            && at.x >= r.left
                            && at.x < r.right
                            && at.y >= r.top
                            && at.y < r.top + physical(58, GetDpiForWindow(*hwnd).max(96))
                    })
                    .map(|(id, _)| id);
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                let slot = h.geometry(&v).and_then(|(_, g)| {
                    if dip(y, dpi) < 58 && x >= 0 && x < r.right {
                        Some(
                            g.tabs
                                .iter()
                                .filter(|r| r.x + r.w / 2 < dip(x, dpi))
                                .count()
                                .min(g.tabs.len().saturating_sub(1)),
                        )
                    } else {
                        None
                    }
                });
                let action = d.release(
                    (at.x, at.y),
                    target.as_deref(),
                    slot,
                    x >= 0 && y >= 0 && x < r.right && y < r.bottom,
                );
                h.cancel();
                if d.whole_group && action == DropAction::None {
                    save_geometry(&h, &v);
                }
                // 先前的几何投递会改变 generation；仅非空拓扑动作需要第二次提交。
                if action != DropAction::None {
                    h.queue(Event::Drop(action, v.generation));
                }
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            h.cancel();
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as u16) as i16 as i32;
            let (sx, sy) = xy(l);
            let mut point = POINT { x: sx, y: sy };
            ScreenToClient(hwnd, &mut point);
            if dip(point.y, dpi) < 58 {
                let max = h
                    .geometry(&v)
                    .and_then(|(_, g)| {
                        g.tabs
                            .last()
                            .map(|r| (r.x + r.w + v.tab_offset - 200).max(0))
                    })
                    .unwrap_or(0);
                h.visual.borrow_mut().tab_offset = (v.tab_offset - delta / 120 * 64).clamp(0, max);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            let scroll = (v.scroll - delta / 120 * 42).max(0);
            let max = h.geometry(&v).map_or(0, |(_, g)| g.max_scroll);
            h.visual.borrow_mut().scroll = scroll.min(max);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let (_, y) = xy(l);
            h.queue(Event::Command(
                v.id,
                if dip(y, dpi) < 58 { CMD_FOLD } else { CMD_OPEN },
            ));
            0
        }
        WM_EXITSIZEMOVE => {
            save_geometry(&h, &v);
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (w as u32 & 0xffff).max(96);
            h.dpi.set(new_dpi);
            if l != 0 {
                let suggested = &*(l as *const RECT);
                let rw = (suggested.right - suggested.left).max(1);
                let rh = (suggested.bottom - suggested.top).max(1);
                SetWindowPos(
                    hwnd,
                    0,
                    suggested.left,
                    suggested.top,
                    rw,
                    rh,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let radius = physical(18, new_dpi);
                let region = CreateRoundRectRgn(0, 0, rw + 1, rh + 1, radius, radius);
                if region != 0 && SetWindowRgn(hwnd, region, 0) == 0 {
                    DeleteObject(region);
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DROPFILES => {
            let mut paths = Vec::new();
            let count = DragQueryFileW(w as isize, u32::MAX, std::ptr::null_mut(), 0);
            for n in 0..count {
                let len = DragQueryFileW(w as isize, n, std::ptr::null_mut(), 0);
                let mut raw = vec![0u16; len as usize + 1];
                DragQueryFileW(w as isize, n, raw.as_mut_ptr(), len + 1);
                paths.push(PathBuf::from(String::from_utf16_lossy(
                    &raw[..len as usize],
                )));
            }
            DragFinish(w as isize);
            if let Some(c) = v.state.active(&v.id) {
                h.queue(Event::Import(c.id.clone(), paths));
            }
            0
        }
        WM_KEYDOWN => {
            match w as u32 {
                0x1b => {
                    h.cancel();
                    h.visual.borrow_mut().query.clear();
                    InvalidateRect(hwnd, null(), 0);
                }
                0x2e => h.queue(Event::Command(v.id, CMD_REMOVE)),
                0x0d => h.queue(Event::Command(v.id, CMD_OPEN)),
                _ => {}
            }
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            h.reload_preferences();
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ if msg == preferences_changed_message() && msg != 0 => {
            h.reload_preferences();
            0
        }
        _ => {
            h.defaults.set(h.defaults.get() + 1);
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}
unsafe fn save_geometry(h: &Host, v: &Visual) {
    let mut r: RECT = zeroed();
    if GetWindowRect(h.hwnd.get(), &mut r) == 0 {
        return;
    }
    let Some(c) = v.state.collection(&v.id) else {
        return;
    };
    if c.appearance.locked {
        return;
    }
    let old = c.bounds.unwrap_or_default();
    let dpi = h.dpi.get();
    h.queue(Event::Geometry(
        v.id.clone(),
        Bounds {
            x: r.left,
            y: r.top,
            width: dip(r.right - r.left, dpi),
            height: if c.mode == Mode::Collapsed {
                old.height
            } else {
                dip(r.bottom - r.top, dpi)
            },
        },
    ));
}

pub fn run(root: Option<&Path>) -> Result<(), String> {
    let (session, roots) = if let Some(root) = root {
        (Session::open(root)?, None)
    } else {
        let roots = DesktopRoots::system()?;
        let local = harbor_app_preferences::local_app_data_from_env().ok_or("LOCALAPPDATA 不可用")?;
        let state = resolve_data_root(&local).join("IconCollections45");
        std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
        (Session::open_desktops(&state, &roots)?, Some(roots))
    };
    run_session(session, roots)
}
pub fn run_controlled(state: &Path, roots: DesktopRoots) -> Result<(), String> {
    run_session(Session::open_desktops(state, &roots)?, Some(roots))
}
fn run_session(session: Session, roots: Option<DesktopRoots>) -> Result<(), String> {
    let mut app = App::new(session, roots, false);
    let result = (|| unsafe {
        // 显式启动即重新开启模块，关闭行为仍保持上游默认集合的模块开关语义。
        if !app
            .session
            .state()
            .collection(DEFAULT_COLLECTION_ID)
            .unwrap()
            .appearance
            .enabled
        {
            app.session.edit(|s| {
                s.collection_mut(DEFAULT_COLLECTION_ID)
                    .unwrap()
                    .appearance
                    .enabled = true;
                let host = s.host_id(DEFAULT_COLLECTION_ID).unwrap().to_owned();
                s.collection_mut(&host).unwrap().appearance.enabled = true;
                Ok(())
            })?;
        }
        if let Some(roots) = app.roots.as_ref() {
            let snapshot = desktop::scan(roots);
            if snapshot.snapshot.complete {
                app.session.sync_desktop(&snapshot.snapshot)?;
            } else {
                app.notice(&format!("桌面快照未完成：{}", snapshot.errors.join("；")));
            }
        }
        app.reconcile()?;
        if let Some(roots) = app.roots.clone() {
            app.watcher = Some(Watcher::start(roots)?);
        }
        if app.hosts.is_empty() {
            return Err("全部独立宿主已关闭；请从保存的默认集合重新开启".into());
        }
        let mut msg: MSG = zeroed();
        loop {
            let n = GetMessageW(&mut msg, 0, 0, 0);
            if n == 0 {
                break;
            }
            if n < 0 {
                return Err(err("收纳消息循环"));
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            app.drain();
        }
        Ok(())
    })();
    unsafe {
        app.stop();
    }
    result
}

pub(crate) fn native_checks(root: &Path) -> Result<serde_json::Value, String> {
    let roots = DesktopRoots::controlled(root.join("user"), root.join("public"))?;
    let state_dir = root.join("state");
    let mut app = App::new(
        Session::open_desktops(&state_dir, &roots)?,
        Some(roots.clone()),
        true,
    );
    unsafe {
        let mut stale: MSG = zeroed();
        while PeekMessageW(&mut stale, 0, WM_QUIT, WM_QUIT, PM_REMOVE) != 0 {}
    }
    let mut checks = Vec::<String>::new();
    macro_rules! check {
        ($name:expr,$condition:expr) => {{
            if !($condition) {
                return Err(format!("原生契约失败：{}", $name));
            }
            checks.push($name.into());
        }};
    }
    fn lp(x: i32, y: i32) -> isize {
        ((x as u16 as usize) | ((y as u16 as usize) << 16)) as isize
    }
    unsafe fn tab_press(app: &mut App, h: &Rc<Host>, tab: &str) -> Result<(), String> {
        let v = h.visual.borrow().clone();
        let (_, g) = h.geometry(&v).ok_or("标签几何不可用")?;
        let index = v
            .state
            .tabs(&v.id)
            .iter()
            .position(|c| c.id == tab)
            .ok_or("目标标签不存在")?;
        let b = g.tabs.get(index).ok_or("标签缺少命中矩形")?;
        SendMessageW(
            h.hwnd.get(),
            WM_LBUTTONDOWN,
            0,
            lp(
                physical(b.x + b.w / 2, h.dpi.get()),
                physical(b.y + 15, h.dpi.get()),
            ),
        );
        app.drain();
        SendMessageW(h.hwnd.get(), WM_TIMER, LONG_PRESS, 0);
        Ok(())
    }
    let result = (|| unsafe {
        let scan = desktop::scan(&roots);
        app.session.sync_desktop(&scan.snapshot)?;
        app.reconcile()?;
        check!("initial_one_host", app.hosts.len() == 1);
        let original = app.hosts[DEFAULT_COLLECTION_ID].clone();
        let first = original.hwnd.get();
        check!(
            "owned_property",
            GetPropW(first, wide("HarborDock.Organizer45.Owned").as_ptr()) == first
        );
        let mut pid = 0;
        GetWindowThreadProcessId(first, &mut pid);
        check!("owned_pid", pid == std::process::id());
        let mut name = [0u16; 128];
        let len = GetClassNameW(first, name.as_mut_ptr(), 128);
        check!(
            "owned_class",
            String::from_utf16_lossy(&name[..len as usize]) == CLASS
        );
        check!("initial_hidden", IsWindowVisible(first) == 0);
        check!(
            "noactivate_style",
            GetWindowLongPtrW(first, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0
        );
        check!(
            "mouse_noactivate",
            SendMessageW(first, WM_MOUSEACTIVATE, 0, 0) == MA_NOACTIVATE as isize
        );
        let other = app.change(|s| {
            let id = s.create_collection("跨窗口目标")?;
            s.collection_mut(&id).unwrap().bounds = Some(Bounds {
                x: 720,
                y: 100,
                ..Bounds::default()
            });
            Ok(id)
        })?;
        let target = app.hosts[&other].clone();
        let target_hwnd = target.hwnd.get();
        check!(
            "independent_two_hwnds",
            app.hosts.len() == 2
                && first != target_hwnd
                && IsWindow(first) != 0
                && IsWindow(target_hwnd) != 0
        );
        let tab = app.change(|s| s.create_tab(DEFAULT_COLLECTION_ID, "拖动标签"))?;
        tab_press(&mut app, &original, &tab)?;
        check!(
            "tab_press_activates",
            app.session
                .state()
                .active(DEFAULT_COLLECTION_ID)
                .unwrap()
                .id
                == tab
        );
        check!(
            "long_press_lifts",
            original
                .visual
                .borrow()
                .drag
                .as_ref()
                .is_some_and(|d| d.lifted)
        );
        SendMessageW(first, WM_MOUSEMOVE, 0, lp(400, 140));
        check!(
            "owned_ghost_created",
            original.ghost.get() != 0 && IsWindow(original.ghost.get()) != 0
        );
        let ghost = original.ghost.get();
        SendMessageW(first, WM_LBUTTONUP, 0, lp(400, 140));
        app.drain();
        check!(
            "message_detach_three_hwnds",
            app.hosts.len() == 3 && app.hosts.contains_key(&tab)
        );
        check!(
            "ghost_destroyed_after_drop",
            original.ghost.get() == 0 && IsWindow(ghost) == 0
        );
        check!("source_survives_detach", IsWindow(first) != 0);
        let detached = app.hosts[&tab].clone();
        let detached_hwnd = detached.hwnd.get();
        SendMessageW(detached_hwnd, WM_LBUTTONDOWN, 0, lp(20, 25));
        let mut at = POINT { x: 760, y: 125 };
        ScreenToClient(detached_hwnd, &mut at);
        SendMessageW(detached_hwnd, WM_LBUTTONUP, 0, lp(at.x, at.y));
        app.drain();
        check!(
            "message_cross_host_merge",
            app.hosts.len() == 2 && app.session.state().host_id(&tab) == Some(other.as_str())
        );
        check!(
            "merged_source_destroyed",
            IsWindow(detached_hwnd) == 0 && detached.destroys.get() == 1
        );
        check!(
            "merge_target_retained",
            IsWindow(target_hwnd) != 0 && app.hosts[&other].hwnd.get() == target_hwnd
        );
        tab_press(&mut app, &target, &tab)?;
        SendMessageW(target_hwnd, WM_LBUTTONUP, 0, lp(47, 28));
        app.drain();
        check!(
            "message_reorder_promotes",
            app.session.state().host_id(&other) == Some(tab.as_str())
        );
        check!(
            "rekey_preserves_hwnd",
            app.hosts[&tab].hwnd.get() == target_hwnd
        );
        check!(
            "active_survives_rekey",
            app.session.state().active(&tab).unwrap().id == tab
        );
        let crossing = app.change(|s| s.create_tab(DEFAULT_COLLECTION_ID, "单标签跨窗"))?;
        tab_press(&mut app, &original, &crossing)?;
        let mut at = POINT { x: 760, y: 125 };
        ScreenToClient(first, &mut at);
        SendMessageW(first, WM_MOUSEMOVE, 0, lp(at.x, at.y));
        SendMessageW(first, WM_LBUTTONUP, 0, lp(at.x, at.y));
        app.drain();
        check!(
            "single_tab_cross_window_message",
            app.session.state().host_id(&crossing) == Some(tab.as_str())
        );
        check!(
            "single_tab_source_retained",
            app.hosts.len() == 2
                && app.hosts[DEFAULT_COLLECTION_ID].hwnd.get() == first
                && IsWindow(first) != 0
        );
        check!(
            "single_tab_target_retained",
            app.hosts[&tab].hwnd.get() == target_hwnd && IsWindow(target_hwnd) != 0
        );
        app.change(|s| {
            s.close_tab(&crossing, false)?;
            s.activate_tab(&tab, &tab)
        })?;
        SendMessageW(target_hwnd, WM_COMMAND, CMD_LOCK as usize, 0);
        app.drain();
        check!(
            "lock_saved",
            app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .locked
        );
        let mut r: RECT = zeroed();
        GetWindowRect(target_hwnd, &mut r);
        check!(
            "locked_hit_test",
            SendMessageW(target_hwnd, WM_NCHITTEST, 0, lp(r.left + 1, r.top + 1))
                == HTCLIENT as isize
        );
        SendMessageW(target_hwnd, WM_LBUTTONDOWN, 0, lp(20, 25));
        check!("locked_drag_refused", target.visual.borrow().drag.is_none());
        SendMessageW(target_hwnd, WM_COMMAND, CMD_LAYOUT as usize, 0);
        app.drain();
        check!(
            "layout_command",
            app.session.state().collection(&tab).unwrap().layout == Layout::List
        );
        for _ in 0..9 {
            SendMessageW(target_hwnd, WM_COMMAND, CMD_LARGE as usize, 0);
            app.drain();
        }
        check!(
            "icon_size_clamped",
            app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .icon_scale
                == 120
        );
        for _ in 0..7 {
            SendMessageW(target_hwnd, WM_COMMAND, CMD_SPACING as usize, 0);
            app.drain();
        }
        check!(
            "spacing_clamped",
            app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .icon_spacing
                <= 24
        );
        SendMessageW(target_hwnd, WM_COMMAND, CMD_NAMES as usize, 0);
        app.drain();
        check!(
            "names_command",
            !app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .show_names
        );
        SendMessageW(target_hwnd, WM_COMMAND, CMD_ACCENT as usize, 0);
        app.drain();
        check!(
            "accent_per_tab_command",
            app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .accent
                != 0
                && app
                    .session
                    .state()
                    .collection(DEFAULT_COLLECTION_ID)
                    .unwrap()
                    .appearance
                    .accent
                    == 0
        );
        SendMessageW(target_hwnd, WM_COMMAND, CMD_FROST as usize, 0);
        app.drain();
        check!(
            "frost_saved",
            app.session
                .state()
                .collection(&tab)
                .unwrap()
                .appearance
                .material
                == Material::Frosted
        );
        check!(
            "material_backend_recorded",
            !target.material_backend.borrow().is_empty()
        );
        SendMessageW(target_hwnd, WM_COMMAND, CMD_FOLD as usize, 0);
        app.drain();
        GetWindowRect(target_hwnd, &mut r);
        check!(
            "fold_geometry",
            dip(r.bottom - r.top, target.dpi.get()) == 58
        );
        SendMessageW(target_hwnd, WM_COMMAND, CMD_FOLD as usize, 0);
        app.drain();
        GetWindowRect(target_hwnd, &mut r);
        check!(
            "unfold_geometry",
            dip(r.bottom - r.top, target.dpi.get()) == 680
        );
        InvalidateRect(first, null(), 0);
        SendMessageW(first, WM_PAINT, 0, 0);
        InvalidateRect(target_hwnd, null(), 0);
        SendMessageW(target_hwnd, WM_PAINT, 0, 0);
        check!(
            "actual_paint_messages",
            original.paints.get() > 0 && target.paints.get() > 0
        );
        check!(
            "no_capture_after_drag",
            GetCapture() != first && GetCapture() != target_hwnd
        );
        let saved_presentation = app.session.state().clone();
        SendMessageW(target_hwnd, WM_COMMAND, CMD_RESET as usize, 0);
        app.drain();
        check!(
            "reset_restores_host_presentation",
            app.session
                .state()
                .collection(&tab)
                .is_some_and(|c| c.appearance == Appearance::default()
                    && c.mode == Mode::Expanded
                    && c.layout == Layout::Icons
                    && c.bounds.is_none())
        );
        app.change(|s| {
            *s = saved_presentation;
            Ok(())
        })?;
        let state = app.session.state().clone();
        let before_hwnds = app.hosts.len();
        app.native_fail_after = Some(app.created_total);
        check!(
            "creation_failure_reported",
            app.change(|s| s.create_collection("故意失败")).is_err()
        );
        check!(
            "creation_failure_model_rollback",
            app.session.state() == &state
        );
        check!(
            "creation_failure_hosts_preserved",
            app.hosts.len() == before_hwnds && IsWindow(first) != 0 && IsWindow(target_hwnd) != 0
        );
        let generation = app.generation;
        check!(
            "stale_drop_rejected",
            app.drop_action(
                DropAction::Detach {
                    tab: other.clone(),
                    x: 1,
                    y: 1
                },
                generation.wrapping_sub(1)
            )
            .is_err()
        );
        check!("stale_drop_model_preserved", app.session.state() == &state);
        // 重启重建相同模型与几何，先完整销毁旧 HWND 和释放会话锁。
        let backend = target.material_backend.borrow().clone();
        app.stop();
        check!(
            "restart_old_hwnds_destroyed",
            IsWindow(first) == 0 && IsWindow(target_hwnd) == 0
        );
        let placeholder = root.join("restart-placeholder");
        std::fs::create_dir(&placeholder).map_err(|e| e.to_string())?;
        let old = std::mem::replace(&mut app.session, Session::open(&placeholder)?);
        drop(old);
        app = App::new(
            Session::open_desktops(&state_dir, &roots)?,
            Some(roots.clone()),
            true,
        );
        check!("restart_model_exact", app.session.state() == &state);
        app.reconcile()?;
        check!("restart_two_hwnds", app.hosts.len() == 2);
        let restored = app.hosts[&tab].clone();
        let restored_hwnd = restored.hwnd.get();
        GetWindowRect(restored_hwnd, &mut r);
        check!(
            "restart_geometry_restored",
            r.left == 720 && r.top == 100 && dip(r.bottom - r.top, restored.dpi.get()) == 680
        );
        // 原问题：SC_CLOSE 必须经过默认处理同步进入 WM_CLOSE；关闭非默认空活动页，不弹模态窗。
        SendMessageW(restored_hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
        check!(
            "sc_close_reentered_wm_close",
            restored.closes.get() == 1 && restored.defaults.get() > 0
        );
        app.drain();
        check!(
            "sc_close_processed",
            app.session.state().collection(&tab).is_none()
        );
        check!(
            "remaining_host_rekey_alive",
            app.hosts.values().any(|h| h.hwnd.get() == restored_hwnd)
                && IsWindow(restored_hwnd) != 0
        );
        // 关闭最后的自定义空页，默认宿主继续运行。
        let custom = app.hosts.get(&other).cloned().ok_or("关闭后首子页未提升")?;
        SendMessageW(custom.hwnd.get(), WM_SYSCOMMAND, SC_CLOSE as usize, 0);
        app.drain();
        check!(
            "close_one_keeps_default_alive",
            app.hosts.len() == 1
                && IsWindow(app.hosts[DEFAULT_COLLECTION_ID].hwnd.get()) != 0
                && !app.quit
        );
        check!("closed_custom_hwnd_destroyed", IsWindow(restored_hwnd) == 0);
        let last = app.hosts[DEFAULT_COLLECTION_ID].clone();
        let last_hwnd = last.hwnd.get();
        app.change(|s| s.activate_tab(DEFAULT_COLLECTION_ID, DEFAULT_COLLECTION_ID))?;
        SendMessageW(last_hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
        app.drain();
        check!(
            "last_close_destroys_hwnd",
            last.closes.get() == 1 && last.destroys.get() == 1 && IsWindow(last_hwnd) == 0
        );
        let mut message: MSG = zeroed();
        let mut got = 1;
        let mut drained = 0;
        while got > 0 && drained < 1024 {
            got = GetMessageW(&mut message, 0, 0, 0);
            if got > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            drained += 1;
        }
        check!(
            "last_close_message_loop_quits",
            app.quit && app.hosts.is_empty() && got == 0 && message.message == WM_QUIT
        );
        Ok(
            serde_json::json!({"checks":checks,"count":checks.len(),"material_backend":backend,"independent_hwnd_peak":3,"sc_close_default_processed":true,"restart_verified":true,"synchronous_reentrancy":"snapshot-and-message-queue"}),
        )
    })();
    if let Err(error) = &result {
        let _ = crate::store::write_new(
            &root.join("native-partial.json"),
            &serde_json::to_vec_pretty(
                &serde_json::json!({"checks":checks,"count":checks.len(),"error":error}),
            )
            .map_err(|e| e.to_string())?,
        );
    }
    unsafe {
        app.stop();
        let mut msg: MSG = zeroed();
        while PeekMessageW(&mut msg, 0, WM_QUIT, WM_QUIT, PM_REMOVE) != 0 {}
    }
    result
}

pub(crate) fn restore_check(session: Session, roots: Option<DesktopRoots>) -> Result<(), String> {
    let expected = session.state().clone();
    let mut app = App::new(session, roots, true);
    let result = (|| unsafe {
        app.reconcile()?;
        let count = expected
            .collections
            .iter()
            .filter(|c| c.parent.is_none() && c.appearance.enabled)
            .count();
        if app.hosts.len() != count || app.session.state() != &expected {
            return Err("跨进程原生宿主恢复不一致".into());
        }
        for h in app.hosts.values() {
            let v = h.visual.borrow().clone();
            let c = expected.collection(&v.id).unwrap();
            let mut r: RECT = zeroed();
            GetWindowRect(h.hwnd.get(), &mut r);
            if let Some(b) = c.bounds {
                if r.left != b.x || r.top != b.y {
                    return Err("跨进程宿主位置恢复失败".into());
                }
            }
            if IsWindowVisible(h.hwnd.get()) != 0 {
                return Err("跨进程 QA 显示了窗口".into());
            }
            InvalidateRect(h.hwnd.get(), null(), 0);
            SendMessageW(h.hwnd.get(), WM_PAINT, 0, 0);
        }
        Ok(())
    })();
    unsafe {
        app.stop();
    }
    result
}
