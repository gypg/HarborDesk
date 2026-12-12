use harbor_account_core::{
    api::Engagement, crypto, now, Account, Config, Error, Result, Snapshot, Status, Store,
};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
    UI::{Controls::Dialogs::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

const CLASS: &str = "HarborDock.Account44.Native";
const LOGIN: i32 = 101;
const CANCEL: i32 = 102;
const LOGOUT: i32 = 103;
const REFRESH: i32 = 104;
const DEVICE: i32 = 105;
const NAME: i32 = 110;
const SAVE_NAME: i32 = 111;
const AVATAR: i32 = 112;
const CALLBACK: i32 = 120;
const ACCEPT: i32 = 121;
const WALLPAPER: i32 = 130;
const SOURCE: i32 = 131;
const STATS: i32 = 132;
const LIKE: i32 = 133;
const DOWNLOAD: i32 = 134;
const STATUS_LABEL: i32 = 140;
const PROFILE_LABEL: i32 = 141;
const ERROR_LABEL: i32 = 142;
const DETAILS: i32 = 143;
const QUOTA: i32 = 144;
const CALLBACK_MAGIC: usize = 0x41434344;

enum Action {
    Restore,
    Login,
    Callback(String),
    Cancel,
    Logout,
    Refresh,
    Device,
    Name(String),
    Avatar(Vec<u8>),
    Stats(String),
    Like(String, bool),
    Download(String, String),
    Stop,
}
#[derive(Clone)]
struct View {
    snapshot: Snapshot,
    authorization_url: Option<String>,
    details: String,
    quota: String,
    liked: bool,
    foreground: bool,
    serial: u64,
}
struct Controller {
    sender: mpsc::SyncSender<(usize, Action)>,
    view: Arc<Mutex<View>>,
    generation: Arc<AtomicUsize>,
    store: Store,
    worker: Option<thread::JoinHandle<()>>,
    callback_stop: Arc<AtomicBool>,
    callback_worker: Option<thread::JoinHandle<()>>,
}
impl Controller {
    fn new(config: Config, store: Store) -> Result<Self> {
        let receiver = harbor_account_core::callback::Receiver::bind(&config)?;
        let mut account = Account::new(config, store.clone())?;
        let view = Arc::new(Mutex::new(View {
            snapshot: account.snapshot(),
            authorization_url: None,
            details: String::new(),
            quota: String::new(),
            liked: false,
            foreground: false,
            serial: 0,
        }));
        let generation = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel(32);
        let (v, g) = (view.clone(), generation.clone());
        let worker = thread::spawn(move || loop {
            let (epoch, action) = match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(a) => a,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let epoch = g.load(Ordering::SeqCst);
                    let _ = account.tick(now());
                    if epoch == g.load(Ordering::SeqCst) {
                        let mut v = v.lock().unwrap();
                        let snapshot = account.snapshot();
                        if v.snapshot != snapshot {
                            v.snapshot = snapshot;
                            v.serial += 1;
                        }
                    }
                    continue;
                }
                Err(_) => break,
            };
            if matches!(action, Action::Stop) {
                break;
            }
            if epoch != g.load(Ordering::SeqCst) {
                continue;
            }
            let mut url = None;
            let mut details = None;
            let mut liked = None;
            let result = match action {
                Action::Restore => account.restore(now()),
                Action::Login => account.begin_login(now()).map(|u| url = Some(u)),
                Action::Callback(uri) => account.callback(&uri, now()),
                Action::Cancel => account.cancel_login(),
                Action::Logout => account.logout(),
                Action::Refresh => account.refresh(now()),
                Action::Device => account.check_device(now()),
                Action::Name(n) => account.update_name(&n, now()),
                Action::Avatar(bytes) => account.upload_avatar(bytes, now()),
                Action::Stats(id) => account.stats(&id, None, now()).map(|e| {
                    liked = Some(e.liked);
                    details = Some(engagement(&e));
                }),
                Action::Like(id, target) => account.stats(&id, Some(target), now()).map(|e| {
                    liked = Some(e.liked);
                    details = Some(engagement(&e));
                }),
                Action::Download(id, source) => account
                    .authorize_download(&id, &source, now())
                    .map(|_| details = Some("已消费下载授权票据，可开始媒体下载。".into())),
                Action::Stop => break,
            };
            if epoch != g.load(Ordering::SeqCst) {
                continue;
            }
            let quota = account
                .quota()
                .map(|q| {
                    format!(
                        "本设备游客累计：{}；北京时间当日授权预留：{}",
                        q.guest, q.total
                    )
                })
                .unwrap_or_else(|e| format!("额度状态读取失败：{}", error_text(e)));
            let mut view = v.lock().unwrap();
            view.snapshot = account.snapshot();
            view.foreground = false;
            view.serial += 1;
            view.quota = quota;
            if let Some(url) = url {
                view.authorization_url = Some(url)
            }
            if view.snapshot.status != Status::Authorizing {
                view.authorization_url = None;
            }
            if let Some(details) = details {
                view.details = details
            }
            if let Some(liked) = liked {
                view.liked = liked
            }
            if let Err(e) = result {
                view.details = format!("操作失败：{}", error_text(e));
            }
        });
        let callback_stop = Arc::new(AtomicBool::new(false));
        let callback_worker = receiver.map(|receiver| {
            let (stop, tx, g) = (callback_stop.clone(), tx.clone(), generation.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    if let Ok(Some(uri)) = receiver.receive(Duration::from_millis(50)) {
                        let _ = tx.try_send((g.load(Ordering::SeqCst), Action::Callback(uri)));
                    }
                }
            })
        });
        let controller = Self {
            sender: tx,
            view,
            generation,
            store,
            worker: Some(worker),
            callback_stop,
            callback_worker,
        };
        controller.send(Action::Restore)?;
        Ok(controller)
    }
    fn send(&self, action: Action) -> Result<()> {
        let epoch = self.generation.load(Ordering::SeqCst);
        if matches!(action, Action::Logout | Action::Cancel) {
            // Erase on the UI thread before the serialized worker can commit a late rotation.
            self.store.clear()?;
            let epoch = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            {
                let mut v = self.view.lock().unwrap();
                v.snapshot.status = Status::SignedOut;
                v.snapshot.profile = None;
                v.snapshot.access_expires_at = None;
                v.snapshot.retry_at = None;
                v.snapshot.error = Some(if matches!(action, Action::Cancel) {
                    Error::Cancelled
                } else {
                    Error::LocalLogout
                });
                v.authorization_url = None;
                v.foreground = false;
                v.serial += 1;
            }
            return self
                .sender
                .try_send((epoch, action))
                .map_err(|_| Error::ServiceUnavailable);
        }
        self.sender
            .try_send((epoch, action))
            .map_err(|_| Error::ServiceUnavailable)?;
        self.view.lock().unwrap().foreground = true;
        Ok(())
    }
    fn close(&mut self) {
        self.callback_stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.callback_worker.take() {
            let _ = t.join();
        }
        if let Some(t) = self.worker.take() {
            let _ = self
                .sender
                .send((self.generation.load(Ordering::SeqCst), Action::Stop));
            let _ = t.join();
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.close();
    }
}
fn engagement(e: &Engagement) -> String {
    format!(
        "壁纸 {}：{} 个赞，{} 次下载授权；{}",
        e.id,
        e.likes,
        e.downloads,
        if e.liked { "已点赞" } else { "未点赞" }
    )
}
fn error_text(e: Error) -> String {
    match e {
        Error::NetworkUnavailable => "网络不可用，请稍后重试",
        Error::ServiceUnavailable => "服务暂时不可用",
        Error::AuthRequired | Error::TokenExpired => "登录已过期，请重新登录",
        Error::DeviceInactive => "此设备已被其他会话替换，请重新登录",
        Error::StorageFailed => "本地账号数据保存或清理失败",
        Error::CredentialCorrupt => "本地账号数据损坏",
        Error::FutureVersion => "账号数据来自更新版本，请使用相应版本打开",
        Error::InvalidToken => "服务端身份验证失败",
        Error::InvalidResponse => "服务端响应格式错误",
        Error::CallbackState => "回调不属于当前登录",
        Error::CallbackExpired => "登录等待时间已结束",
        Error::CallbackInactive => "没有等待中的登录",
        Error::CallbackInvalid => "回调格式错误",
        Error::AuthorizationDenied => "浏览器授权已取消",
        Error::InvalidName => "昵称需要 2 至 32 个字符",
        Error::InvalidAvatar => "图片无效或解码失败",
        Error::AvatarTooLarge => "头像需要小于 2 MiB",
        Error::AvatarUploadFailed => "头像上传失败，可重新选择上传",
        Error::WallpaperDownloadQuota => "下载额度已用尽",
        Error::LocalLogout => "已退出本地账号",
        Error::Cancelled => "已取消登录",
        Error::ConcurrentChange => "账号会话已变更，请重新操作",
        Error::BrowserFailed => "浏览器打开失败",
        Error::InvalidTarget => "服务地址不符合账号配置",
        Error::InvalidConfig => "账号配置无效",
        Error::InvalidCommand => "操作参数无效",
    }
    .into()
}
struct Ui {
    controller: Controller,
    hidden: bool,
    open_browser: bool,
    last_serial: u64,
    opened_url: Option<String>,
    last_profile: String,
    avatar: Option<Arc<harbor_account_core::avatar::Avatar>>,
    last_avatar: String,
    smoke: Option<(PathBuf, std::time::Instant)>,
}
unsafe fn text(hwnd: HWND, id: i32) -> String {
    let edit = GetDlgItem(hwnd, id);
    let len = GetWindowTextLengthW(edit).clamp(0, 32768) as usize;
    let mut s = vec![0u16; len + 1];
    let n = GetWindowTextW(edit, s.as_mut_ptr(), s.len() as i32);
    String::from_utf16_lossy(&s[..n.max(0) as usize])
}
unsafe fn set(hwnd: HWND, id: i32, s: &str) {
    SetWindowTextW(GetDlgItem(hwnd, id), crypto::wide(s).as_ptr());
}
unsafe fn child(
    hwnd: HWND,
    class: &str,
    label: &str,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    extra: u32,
) {
    let handle = CreateWindowExW(
        if class == "EDIT" { WS_EX_CLIENTEDGE } else { 0 },
        crypto::wide(class).as_ptr(),
        crypto::wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | extra,
        x,
        y,
        w,
        h,
        hwnd,
        id as isize,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    SendMessageW(
        handle,
        WM_SETFONT,
        GetStockObject(DEFAULT_GUI_FONT) as usize,
        1,
    );
    if class == "EDIT" {
        SendMessageW(handle, 0x00C5, 8192, 0);
    }
}
unsafe fn create_controls(hwnd: HWND) {
    child(hwnd, "STATIC", "HarborDock 账号", 0, 24, 18, 470, 28, 0);
    child(hwnd, "STATIC", "未登录", STATUS_LABEL, 24, 52, 470, 24, 0);
    child(hwnd, "STATIC", "", PROFILE_LABEL, 24, 82, 470, 42, 0);
    child(hwnd, "STATIC", "", ERROR_LABEL, 24, 126, 620, 44, 0);
    for (label, id, x, w) in [
        ("登录", LOGIN, 24, 86),
        ("取消登录", CANCEL, 116, 86),
        ("退出", LOGOUT, 208, 86),
        ("刷新", REFRESH, 300, 86),
        ("检查设备", DEVICE, 392, 100),
    ] {
        child(hwnd, "BUTTON", label, id, x, 174, w, 30, WS_TABSTOP);
    }
    child(hwnd, "STATIC", "昵称", 0, 24, 218, 70, 22, 0);
    child(
        hwnd,
        "EDIT",
        "",
        NAME,
        94,
        214,
        300,
        28,
        WS_TABSTOP | ES_AUTOHSCROLL as u32,
    );
    child(
        hwnd,
        "BUTTON",
        "保存昵称",
        SAVE_NAME,
        402,
        214,
        100,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "选择头像",
        AVATAR,
        510,
        214,
        120,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "浏览器登录后回调地址",
        0,
        24,
        258,
        550,
        22,
        0,
    );
    child(
        hwnd,
        "EDIT",
        "",
        CALLBACK,
        24,
        284,
        480,
        28,
        WS_TABSTOP | ES_AUTOHSCROLL as u32,
    );
    child(
        hwnd,
        "BUTTON",
        "接收回调",
        ACCEPT,
        514,
        284,
        116,
        30,
        WS_TABSTOP,
    );
    child(hwnd, "STATIC", "壁纸 ID", 0, 24, 330, 80, 22, 0);
    child(
        hwnd,
        "EDIT",
        "",
        WALLPAPER,
        104,
        326,
        526,
        28,
        WS_TABSTOP | ES_AUTOHSCROLL as u32,
    );
    child(hwnd, "STATIC", "媒体地址", 0, 24, 370, 80, 22, 0);
    child(
        hwnd,
        "EDIT",
        "",
        SOURCE,
        104,
        366,
        526,
        28,
        WS_TABSTOP | ES_AUTOHSCROLL as u32,
    );
    child(
        hwnd,
        "BUTTON",
        "读取统计",
        STATS,
        24,
        408,
        150,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "点赞 / 取消",
        LIKE,
        184,
        408,
        150,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "申请下载授权",
        DOWNLOAD,
        344,
        408,
        190,
        30,
        WS_TABSTOP,
    );
    child(hwnd, "STATIC", "", DETAILS, 24, 454, 608, 72, 0);
    child(hwnd, "STATIC", "", QUOTA, 24, 538, 608, 44, 0);
}
unsafe fn choose_avatar(hwnd: HWND) -> Result<Option<Vec<u8>>> {
    let mut path = vec![0u16; 32768];
    let filter = crypto::wide("图像 (*.png;*.jpg;*.jpeg;*.webp)\0*.png;*.jpg;*.jpeg;*.webp\0\0");
    let mut opts: OPENFILENAMEW = std::mem::zeroed();
    opts.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    opts.hwndOwner = hwnd;
    opts.lpstrFilter = filter.as_ptr();
    opts.lpstrFile = path.as_mut_ptr();
    opts.nMaxFile = path.len() as u32;
    opts.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT;
    if GetOpenFileNameW(&mut opts) == 0 {
        return if CommDlgExtendedError() == 0 {
            Ok(None)
        } else {
            Err(Error::InvalidAvatar)
        };
    }
    let len = path
        .iter()
        .position(|c| *c == 0)
        .ok_or(Error::InvalidAvatar)?;
    let path = PathBuf::from(String::from_utf16_lossy(&path[..len]));
    harbor_account_core::storage::read_bounded(&path, harbor_account_core::avatar::MAX_BYTES)
        .map(Some)
}
/// All UI and view borrows end before calling a Win32 API that can dispatch messages.
unsafe fn render(hwnd: HWND, state: &NativeState) {
    let (view, name, browser, avatar_changed) = {
        let mut ui = state.ui.borrow_mut();
        let view = ui.controller.view.lock().unwrap().clone();
        if ui.last_serial == view.serial {
            return;
        }
        ui.last_serial = view.serial;
        let profile = view.snapshot.profile.as_ref();
        let profile_id = profile.map(|p| p.id.as_str()).unwrap_or("");
        let name = if ui.last_profile != profile_id {
            ui.last_profile = profile_id.into();
            Some(profile.map(|p| p.display_name.clone()).unwrap_or_default())
        } else {
            None
        };
        let avatar = profile.map(|p| p.avatar_data_url.as_str()).unwrap_or("");
        let avatar_changed = ui.last_avatar != avatar;
        if avatar_changed {
            ui.last_avatar = avatar.into();
            ui.avatar = avatar
                .split_once(',')
                .and_then(|(_, b)| decode_standard(b).ok())
                .and_then(|b| harbor_account_core::avatar::validate(b).ok())
                .map(Arc::new);
        }
        let browser = view
            .authorization_url
            .as_ref()
            .filter(|url| ui.opened_url.as_ref() != Some(url))
            .cloned();
        let browser = browser.and_then(|url| {
            ui.opened_url = Some(url.clone());
            ui.open_browser.then_some(url)
        });
        (view, name, browser, avatar_changed)
    };
    let s = &view.snapshot;
    let signed = s.status == Status::SignedIn;
    let busy = view.foreground;
    let status = match s.status {
        Status::SignedOut => "未登录",
        Status::Restoring => "正在恢复登录",
        Status::Authorizing => "等待浏览器授权",
        Status::SignedIn => "已登录",
        Status::Expired => "登录已过期",
        Status::SigningOut => "正在退出",
    };
    set(
        hwnd,
        STATUS_LABEL,
        &format!("{status}{}", if busy { " · 正在处理" } else { "" }),
    );
    set(
        hwnd,
        PROFILE_LABEL,
        &s.profile
            .as_ref()
            .map(|p| {
                format!(
                    "{}\n账号：{}  {}",
                    p.display_name,
                    p.id,
                    if p.vip { "VIP" } else { "" }
                )
            })
            .unwrap_or_default(),
    );
    set(
        hwnd,
        ERROR_LABEL,
        &s.error.map(error_text).unwrap_or_default(),
    );
    set(hwnd, DETAILS, &view.details);
    set(hwnd, QUOTA, &view.quota);
    EnableWindow(
        GetDlgItem(hwnd, LOGIN),
        (!signed && !busy && s.status != Status::Authorizing) as i32,
    );
    for id in [REFRESH, DEVICE, SAVE_NAME, AVATAR, LIKE] {
        EnableWindow(GetDlgItem(hwnd, id), (signed && !busy) as i32);
    }
    EnableWindow(
        GetDlgItem(hwnd, LOGOUT),
        (signed || busy || s.status == Status::Expired) as i32,
    );
    EnableWindow(
        GetDlgItem(hwnd, CANCEL),
        (s.status == Status::Authorizing || busy) as i32,
    );
    EnableWindow(
        GetDlgItem(hwnd, ACCEPT),
        (s.status == Status::Authorizing && !busy) as i32,
    );
    for id in [STATS, DOWNLOAD] {
        EnableWindow(GetDlgItem(hwnd, id), (!busy) as i32);
    }
    if let Some(name) = name {
        set(hwnd, NAME, &name);
    }
    if avatar_changed {
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
    if let Some(url) = browser {
        let result = ShellExecuteW(
            hwnd,
            crypto::wide("open").as_ptr(),
            crypto::wide(&url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        if result as isize <= 32 {
            let ui = state.ui.borrow();
            let mut view = ui.controller.view.lock().unwrap();
            view.details = error_text(Error::BrowserFailed);
            view.serial += 1;
        }
    }
}
fn decode_standard(s: &str) -> Result<Vec<u8>> {
    let url = s.trim_end_matches('=').replace('+', "-").replace('/', "_");
    crypto::unb64(&url)
}
#[derive(Default)]
struct Lifecycle {
    events: Vec<&'static str>,
    default_dispatches: u64,
    default_borrow_failures: u64,
    userdata_cleared: bool,
    workers_stopped: bool,
}
struct NativeState {
    ui: RefCell<Ui>,
    lifecycle: RefCell<Lifecycle>,
}
impl NativeState {
    fn new(ui: Ui) -> Box<Self> {
        Box::new(Self {
            ui: RefCell::new(ui),
            lifecycle: RefCell::new(Lifecycle::default()),
        })
    }
    fn stop(&self) {
        // Joining workers uses no window dispatch. This guard ends before DestroyWindow/default.
        let mut ui = self.ui.borrow_mut();
        ui.controller.close();
        let stopped = ui.controller.worker.is_none() && ui.controller.callback_worker.is_none();
        drop(ui);
        self.lifecycle.borrow_mut().workers_stopped = stopped;
    }
    fn event(&self, event: &'static str) {
        self.lifecycle.borrow_mut().events.push(event);
    }
    fn report(&self, hwnd: HWND, message_loop_exit: i32) -> serde_json::Value {
        let life = self.lifecycle.borrow();
        serde_json::json!({"passed":life.userdata_cleared && life.workers_stopped && life.default_borrow_failures == 0 && message_loop_exit == 0,
            "real_hwnd":hwnd,"events":life.events,"default_dispatches":life.default_dispatches,
            "default_borrow_failures":life.default_borrow_failures,"userdata_cleared":life.userdata_cleared,
            "workers_stopped":life.workers_stopped,"message_loop_exit":message_loop_exit,
            "window_destroyed":unsafe { IsWindow(hwnd) == 0 },"external_platform":"pending"})
    }
}
unsafe fn default_proc(
    state: &NativeState,
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let borrow_free = state.ui.try_borrow_mut().is_ok();
    {
        let mut life = state.lifecycle.borrow_mut();
        life.default_dispatches += 1;
        life.default_borrow_failures += (!borrow_free) as u64;
        if message == WM_SYSCOMMAND && wparam & 0xfff0 == SC_CLOSE as usize {
            life.events.push("SC_CLOSE:DefWindowProc");
        }
        if message == WM_NCDESTROY {
            life.events.push("WM_NCDESTROY:DefWindowProc");
        }
    }
    // No Ui, lifecycle or view guard crosses this call. SC_CLOSE naturally reenters WM_CLOSE.
    DefWindowProcW(hwnd, message, wparam, lparam)
}
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let c = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, c.lpCreateParams as isize);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const NativeState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let state = &*ptr;
    match message {
        WM_CREATE => {
            create_controls(hwnd);
            SetTimer(hwnd, 1, 80, None);
            0
        }
        WM_TIMER => {
            render(hwnd, state);
            let smoke = {
                let mut ui = state.ui.borrow_mut();
                if ui
                    .smoke
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(2))
                {
                    let (path, _) = ui.smoke.take().unwrap();
                    let snapshot = ui.controller.view.lock().unwrap().snapshot.clone();
                    Some((path, snapshot))
                } else {
                    None
                }
            };
            if let Some((path, snapshot)) = smoke {
                let report = serde_json::json!({"passed":true,"window_visible":IsWindowVisible(hwnd)!=0,"real_hwnd":hwnd,"snapshot":snapshot,"external_platform":"pending"});
                let _ = harbor_account_core::storage::atomic_write(
                    &path,
                    &serde_json::to_vec_pretty(&report).unwrap(),
                );
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            0
        }
        WM_COMMAND => {
            // File dialogs and control text can run a nested message loop; obtain inputs before borrowing Ui.
            let action = match (wparam & 0xffff) as i32 {
                LOGIN => Some(Action::Login),
                CANCEL => Some(Action::Cancel),
                LOGOUT => Some(Action::Logout),
                REFRESH => Some(Action::Refresh),
                DEVICE => Some(Action::Device),
                SAVE_NAME => Some(Action::Name(text(hwnd, NAME))),
                ACCEPT => Some(Action::Callback(text(hwnd, CALLBACK))),
                AVATAR => match choose_avatar(hwnd) {
                    Ok(Some(b)) => Some(Action::Avatar(b)),
                    Ok(None) => None,
                    Err(e) => {
                        set(hwnd, ERROR_LABEL, &error_text(e));
                        None
                    }
                },
                STATS => Some(Action::Stats(text(hwnd, WALLPAPER))),
                LIKE => {
                    let liked = state.ui.borrow().controller.view.lock().unwrap().liked;
                    Some(Action::Like(text(hwnd, WALLPAPER), !liked))
                }
                DOWNLOAD => Some(Action::Download(text(hwnd, WALLPAPER), text(hwnd, SOURCE))),
                _ => return default_proc(state, hwnd, message, wparam, lparam),
            };
            if let Some(action) = action {
                if IsWindow(hwnd) == 0 {
                    return 0;
                }
                let result = {
                    let mut ui = state.ui.borrow_mut();
                    let result = ui.controller.send(action);
                    ui.last_serial = u64::MAX;
                    result
                };
                if let Err(e) = result {
                    set(hwnd, ERROR_LABEL, &error_text(e));
                } else {
                    render(hwnd, state);
                }
            }
            0
        }
        WM_COPYDATA => {
            if lparam == 0 {
                return 0;
            }
            let data = &*(lparam as *const COPYDATASTRUCT);
            if data.dwData != CALLBACK_MAGIC
                || data.cbData == 0
                || data.cbData > 8192
                || data.lpData.is_null()
            {
                return 0;
            }
            let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
            let Ok(uri) = std::str::from_utf8(bytes) else {
                return 0;
            };
            let accepted = state
                .ui
                .borrow()
                .controller
                .send(Action::Callback(uri.into()))
                .is_ok();
            accepted as isize
        }
        WM_PAINT => {
            let avatar = state.ui.borrow().avatar.clone();
            let mut paint = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Some(a) = avatar {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = a.width as i32;
                info.bmiHeader.biHeight = -(a.height as i32);
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                StretchDIBits(
                    dc,
                    542,
                    24,
                    80,
                    80,
                    0,
                    0,
                    a.width as i32,
                    a.height as i32,
                    a.pixels.as_ptr() as _,
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
            EndPaint(hwnd, &paint);
            0
        }
        WM_CLOSE => {
            state.event("WM_CLOSE");
            KillTimer(hwnd, 1);
            state.stop();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            state.event("WM_DESTROY");
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            state.event("WM_NCDESTROY");
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            state.stop();
            state.lifecycle.borrow_mut().userdata_cleared =
                GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0;
            default_proc(state, hwnd, message, wparam, lparam)
        }
        _ => default_proc(state, hwnd, message, wparam, lparam),
    }
}
fn title(store: &Store) -> String {
    format!(
        "HarborDock 账号 · {}",
        &crypto::challenge(&store.root().to_string_lossy())[..12]
    )
}
unsafe fn window(state: &NativeState) -> Result<HWND> {
    let (caption, hidden) = {
        let ui = state.ui.borrow();
        (title(&ui.controller.store), ui.hidden)
    };
    let class = crypto::wide(CLASS);
    let instance = GetModuleHandleW(std::ptr::null());
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (COLOR_WINDOW + 1) as isize;
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        crypto::wide(&caption).as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        680,
        640,
        0,
        0,
        instance,
        state as *const _ as _,
    );
    if hwnd == 0 {
        return Err(Error::ServiceUnavailable);
    }
    if !hidden {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}
fn relay(store: &Store, uri: &str) -> Result<()> {
    unsafe {
        let hwnd = FindWindowW(
            crypto::wide(CLASS).as_ptr(),
            crypto::wide(&title(store)).as_ptr(),
        );
        if hwnd == 0 {
            return Err(Error::CallbackInactive);
        }
        let data = COPYDATASTRUCT {
            dwData: CALLBACK_MAGIC,
            cbData: uri.len() as u32,
            lpData: uri.as_ptr() as _,
        };
        let mut answer = 0;
        if SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            &data as *const _ as isize,
            SMTO_ABORTIFHUNG,
            3000,
            &mut answer,
        ) == 0
            || answer != 1
        {
            return Err(Error::CallbackInvalid);
        }
        Ok(())
    }
}
pub fn entry(args: &[String]) -> Result<()> {
    let value = |key: &str| args.windows(2).find(|p| p[0] == key).map(|p| p[1].clone());
    let root = value("--storage").map(PathBuf::from).unwrap_or(
        std::env::current_exe()?
            .parent()
            .ok_or(Error::StorageFailed)?
            .join("account44-data"),
    );
    let config = if let Some(file) = value("--config") {
        let loaded =
            harbor_account_core::config::ConfigStore::open(&PathBuf::from(file))?.load()?;
        loaded.config
    } else {
        Config::default()
    };
    if let Some(path) = value("--write-default-config") {
        return harbor_account_core::config::ConfigStore::open(&PathBuf::from(path))?
            .save(&Config::default());
    }
    let store = Store::open(&root)?;
    if let Some(uri) = value("--callback").or_else(|| value("--login-callback")) {
        return relay(&store, &uri);
    }
    if args.iter().any(|x| x == "--recover-corrupt") {
        store.recover_corrupt()?;
    }
    let smoke =
        value("--smoke-report").map(|path| (PathBuf::from(path), std::time::Instant::now()));
    let hidden = args.iter().any(|x| x == "--hidden") || smoke.is_some();
    let state = NativeState::new(Ui {
        controller: Controller::new(config, store)?,
        hidden,
        open_browser: true,
        last_serial: u64::MAX,
        opened_url: None,
        last_profile: String::new(),
        avatar: None,
        last_avatar: String::new(),
        smoke,
    });
    unsafe {
        let hwnd = window(&state)?;
        if let Some(path) = value("--ready-report") {
            let ready = serde_json::json!({"real_hwnd":hwnd,"pid":std::process::id(),"window_visible":IsWindowVisible(hwnd)!=0});
            harbor_account_core::storage::atomic_write(
                &PathBuf::from(path),
                &serde_json::to_vec_pretty(&ready).unwrap(),
            )?;
        }
        let mut msg: MSG = std::mem::zeroed();
        let exit = loop {
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result <= 0 {
                break result;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        };
        if let Some(path) = value("--lifecycle-report") {
            harbor_account_core::storage::atomic_write(
                &PathBuf::from(path),
                &serde_json::to_vec_pretty(&state.report(hwnd, exit)).unwrap(),
            )?;
        }
        if exit < 0 {
            return Err(Error::ServiceUnavailable);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tools/account44-qa/owned_server.rs"]
mod owned;
#[cfg(test)]
mod tests {
    use super::*;
    unsafe fn pump_until(mut condition: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            let mut msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if condition() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "native UI condition timed out"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn hidden_native_buttons_callback_logout_and_no_system_changes() {
        let server = owned::OwnedServer::start();
        let root = super::test_root::root("native");
        let store = Store::open(&root).unwrap();
        let controller = Controller::new(server.config.clone(), store.clone()).unwrap();
        let state = NativeState::new(Ui {
            controller,
            hidden: true,
            open_browser: false,
            last_serial: u64::MAX,
            opened_url: None,
            last_profile: String::new(),
            avatar: None,
            last_avatar: String::new(),
            smoke: None,
        });
        unsafe {
            let hwnd = window(&state).unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            SendMessageW(hwnd, WM_COMMAND, LOGIN as usize, 0);
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .authorization_url
                    .is_some()
            });
            let url = state
                .ui
                .borrow()
                .controller
                .view
                .lock()
                .unwrap()
                .authorization_url
                .clone()
                .unwrap();
            let callback = server.authorize(&url);
            // Synchronous native activation relay exercises the actual WM_COPYDATA handler.
            relay(&store, &callback).unwrap();
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .status
                    == Status::SignedIn
            });
            state.ui.borrow_mut().last_serial = u64::MAX;
            render(hwnd, &state);
            assert!(text(hwnd, PROFILE_LABEL).contains(owned::USER));
            set(hwnd, NAME, "原生面板 QA 用户");
            SendMessageW(hwnd, WM_COMMAND, SAVE_NAME as usize, 0);
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            assert_eq!(
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .profile
                    .as_ref()
                    .unwrap()
                    .display_name,
                "原生面板 QA 用户"
            );
            state
                .ui
                .borrow()
                .controller
                .send(Action::Avatar(owned::png()))
                .unwrap();
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            state.ui.borrow_mut().last_serial = u64::MAX;
            render(hwnd, &state);
            assert!(state.ui.borrow().avatar.is_some());
            set(hwnd, WALLPAPER, "qa-wallpaper");
            SendMessageW(hwnd, WM_COMMAND, STATS as usize, 0);
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            assert!(state
                .ui
                .borrow()
                .controller
                .view
                .lock()
                .unwrap()
                .details
                .contains("0 个赞"));
            SendMessageW(hwnd, WM_COMMAND, LIKE as usize, 0);
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            assert!(state.ui.borrow().controller.view.lock().unwrap().liked);
            SendMessageW(hwnd, WM_COMMAND, LOGOUT as usize, 0);
            assert!(store.load().unwrap().1.is_none());
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .error
                    == Some(Error::LocalLogout)
            });
            assert!(state
                .ui
                .borrow()
                .controller
                .view
                .lock()
                .unwrap()
                .snapshot
                .profile
                .is_none());
            assert_eq!(IsWindowVisible(hwnd), 0);
            let report = serde_json::json!({"passed":true,"window_visible":false,"real_hwnd":hwnd,"commands":["login","native-callback-relay","save-name","avatar","stats","like","logout"],"snapshot":state.ui.borrow().controller.view.lock().unwrap().snapshot,"external_platform":"pending"});
            std::fs::write(
                root.join("native-result.json"),
                serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        server.dump("hidden-native-ui");
    }
    #[test]
    fn hidden_native_registered_loopback_pkce_to_signed_in_and_natural_sc_close() {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", reserved.local_addr().unwrap().port());
        let server = owned::OwnedServer::start_with_redirect(format!("{origin}/callback"));
        let root = super::test_root::root("native");
        let store = Store::open(&root).unwrap();
        drop(reserved);
        let state = NativeState::new(Ui {
            controller: Controller::new(server.config.clone(), store.clone()).unwrap(),
            hidden: true,
            open_browser: false,
            last_serial: u64::MAX,
            opened_url: None,
            last_profile: String::new(),
            avatar: None,
            last_avatar: String::new(),
            smoke: None,
        });
        unsafe {
            let hwnd = window(&state).unwrap();
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);
            SendMessageW(hwnd, WM_COMMAND, LOGIN as usize, 0);
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .authorization_url
                    .is_some()
            });
            let url = state
                .ui
                .borrow()
                .controller
                .view
                .lock()
                .unwrap()
                .authorization_url
                .clone()
                .unwrap();
            let callback = server.authorize(&url);
            let response = owned::raw(
                &origin,
                "GET",
                callback.strip_prefix(&origin).unwrap(),
                Vec::new(),
            );
            assert_eq!(response.0, 200);
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .status
                    == Status::SignedIn
            });
            render(hwnd, &state);
            assert!(text(hwnd, PROFILE_LABEL).contains(owned::USER));
            assert!(store.load().unwrap().1.is_some());
            assert_eq!(server.control.lock().unwrap().token_requests, 1);
            // Replayed HTTP delivery reaches the same native worker, where the transaction is gone.
            assert_eq!(
                owned::raw(
                    &origin,
                    "GET",
                    callback.strip_prefix(&origin).unwrap(),
                    Vec::new()
                )
                .0,
                200
            );
            pump_until(|| {
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .error
                    == Some(Error::CallbackInactive)
            });
            assert_eq!(server.control.lock().unwrap().token_requests, 1);
            assert_eq!(
                state
                    .ui
                    .borrow()
                    .controller
                    .view
                    .lock()
                    .unwrap()
                    .snapshot
                    .status,
                Status::SignedIn
            );
            assert!(store.load().unwrap().1.is_some());
            assert_eq!(IsWindowVisible(hwnd), 0);
            // Let Windows turn SC_CLOSE into WM_CLOSE, without a test-side translation.
            SendMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
            let lifecycle = state.report(hwnd, 0);
            assert_eq!(lifecycle["passed"], true);
            assert_eq!(lifecycle["window_destroyed"], true);
            let report = serde_json::json!({"passed":true,"qualification":"owned-loopback-contract", "real_hwnd":hwnd,
                "commands":["login","registered-http-callback","pkce-code-exchange","signed-in","replay-rejected","SC_CLOSE"],
                "lifecycle":lifecycle,"external_platform":"pending"});
            harbor_account_core::storage::atomic_write(
                &root.join("native-result.json"),
                &serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
        }
        server.dump("hidden-native-full-loopback");
    }
}

#[cfg(test)]
#[path = "../../../tools/account44-qa/test_root.rs"]
mod test_root;
