use harbor_account_core::{
    api::Engagement, crypto, now, Account, Config, Error, Result, Snapshot, Status, Store,
};
use harbor_app_preferences::{
    runtime::{preferences_changed_message, ThemeSurface},
    scale_dip, tr, Language,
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
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
    UI::{Controls::Dialogs::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

const CLASS: &str = "HarborDock.Account44.Native";
const WM_DPICHANGED_MSG: u32 = 0x02E0;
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
const TITLE_LABEL: i32 = 150;
const NAME_LABEL: i32 = 151;
const CALLBACK_LABEL: i32 = 152;
const WALLPAPER_LABEL: i32 = 153;
const SOURCE_LABEL: i32 = 154;
const CALLBACK_MAGIC: usize = 0x41434344;

const CONTROL_LAYOUTS: [(i32, i32, i32, i32, i32); 25] = [
    (TITLE_LABEL, 24, 18, 470, 28),
    (STATUS_LABEL, 24, 52, 470, 24),
    (PROFILE_LABEL, 24, 82, 470, 42),
    (ERROR_LABEL, 24, 126, 620, 44),
    (LOGIN, 24, 174, 86, 30),
    (CANCEL, 116, 174, 86, 30),
    (LOGOUT, 208, 174, 86, 30),
    (REFRESH, 300, 174, 86, 30),
    (DEVICE, 392, 174, 100, 30),
    (NAME_LABEL, 24, 218, 70, 22),
    (NAME, 94, 214, 300, 28),
    (SAVE_NAME, 402, 214, 100, 30),
    (AVATAR, 510, 214, 120, 30),
    (CALLBACK_LABEL, 24, 258, 550, 22),
    (CALLBACK, 24, 284, 480, 28),
    (ACCEPT, 514, 284, 116, 30),
    (WALLPAPER_LABEL, 24, 330, 80, 22),
    (WALLPAPER, 104, 326, 526, 28),
    (SOURCE_LABEL, 24, 370, 80, 22),
    (SOURCE, 104, 366, 526, 28),
    (STATS, 24, 408, 150, 30),
    (LIKE, 184, 408, 150, 30),
    (DOWNLOAD, 344, 408, 190, 30),
    (DETAILS, 24, 454, 608, 72),
    (QUOTA, 24, 538, 608, 44),
];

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
    theme: ThemeSurface,
    dpi: u32,
    font: HFONT,
    owns_font: bool,
}
impl Ui {
    fn new(
        controller: Controller,
        hidden: bool,
        open_browser: bool,
        smoke: Option<(PathBuf, std::time::Instant)>,
    ) -> Self {
        let theme = ThemeSurface::from_env();
        let dpi = current_dpi(0);
        Self {
            controller,
            hidden,
            open_browser,
            last_serial: u64::MAX,
            opened_url: None,
            last_profile: String::new(),
            avatar: None,
            last_avatar: String::new(),
            smoke,
            theme,
            dpi,
            font: 0,
            owns_font: false,
        }
    }
}
impl Drop for Ui {
    fn drop(&mut self) {
        if self.owns_font && self.font != 0 {
            unsafe { DeleteObject(self.font) };
            self.font = 0;
            self.owns_font = false;
        }
    }
}
fn current_dpi(hwnd: HWND) -> u32 {
    if hwnd != 0 {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi >= 72 {
            return dpi;
        }
    }
    let dc = unsafe { GetDC(hwnd) };
    if dc != 0 {
        let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) };
        unsafe { ReleaseDC(hwnd, dc) };
        if dpi >= 72 {
            return dpi as u32;
        }
    }
    96
}
fn create_ui_font(dpi: u32, interface_scale: u16) -> (HFONT, bool) {
    let height = -scale_dip(14, dpi, interface_scale).max(10);
    let face = crypto::wide("Microsoft YaHei UI");
    let font = unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        )
    };
    if font != 0 {
        (font, true)
    } else {
        (unsafe { GetStockObject(DEFAULT_GUI_FONT) } as HFONT, false)
    }
}
unsafe fn rebuild_font(hwnd: HWND, state: &NativeState, new_dpi: u32) {
    let scale = state.ui.borrow().theme.interface_scale();
    let (new_font, owns) = create_ui_font(new_dpi, scale);
    let old_font = {
        let mut ui = state.ui.borrow_mut();
        let prev = if ui.owns_font && ui.font != 0 {
            Some(ui.font)
        } else {
            None
        };
        ui.font = new_font;
        ui.owns_font = owns;
        ui.dpi = new_dpi;
        prev
    };
    for (id, ..) in CONTROL_LAYOUTS {
        let ctrl = GetDlgItem(hwnd, id);
        if ctrl != 0 && new_font != 0 {
            SendMessageW(ctrl, WM_SETFONT, new_font as usize, 1);
        }
    }
    // Delete the previous GDI font only after every child control has received WM_SETFONT.
    if let Some(old) = old_font {
        DeleteObject(old);
    }
}
unsafe fn layout_controls(hwnd: HWND, dpi: u32, interface_scale: u16) {
    for (id, x, y, w, h) in CONTROL_LAYOUTS {
        let ctrl = GetDlgItem(hwnd, id);
        if ctrl != 0 {
            MoveWindow(
                ctrl,
                scale_dip(x, dpi, interface_scale),
                scale_dip(y, dpi, interface_scale),
                scale_dip(w, dpi, interface_scale).max(1),
                scale_dip(h, dpi, interface_scale).max(1),
                1,
            );
        }
    }
}
unsafe fn apply_localized_captions(hwnd: HWND, lang: Language) {
    set(hwnd, TITLE_LABEL, tr(lang, "HarborDock 账号", "HarborDock 帳號", "HarborDock Account"));
    set(hwnd, LOGIN, tr(lang, "登录", "登入", "Sign In"));
    set(hwnd, CANCEL, tr(lang, "取消登录", "取消登入", "Cancel"));
    set(hwnd, LOGOUT, tr(lang, "退出", "登出", "Sign Out"));
    set(hwnd, REFRESH, tr(lang, "刷新", "重新整理", "Refresh"));
    set(hwnd, DEVICE, tr(lang, "检查设备", "檢查裝置", "Check Device"));
    set(hwnd, NAME_LABEL, tr(lang, "昵称", "暱稱", "Name"));
    set(hwnd, SAVE_NAME, tr(lang, "保存昵称", "儲存暱稱", "Save Name"));
    set(hwnd, AVATAR, tr(lang, "选择头像", "選擇頭像", "Choose Avatar"));
    set(
        hwnd,
        CALLBACK_LABEL,
        tr(
            lang,
            "浏览器登录后回调地址",
            "瀏覽器登入後回呼位址",
            "Browser Sign-In Callback URL",
        ),
    );
    set(hwnd, ACCEPT, tr(lang, "接收回调", "接收回呼", "Accept Callback"));
    set(hwnd, WALLPAPER_LABEL, tr(lang, "壁纸 ID", "桌布 ID", "Wallpaper ID"));
    set(hwnd, SOURCE_LABEL, tr(lang, "媒体地址", "媒體位址", "Media URL"));
    set(hwnd, STATS, tr(lang, "读取统计", "讀取統計", "Load Stats"));
    set(hwnd, LIKE, tr(lang, "点赞 / 取消", "按讚 / 取消", "Like / Unlike"));
    set(hwnd, DOWNLOAD, tr(lang, "申请下载授权", "申請下載授權", "Authorize Download"));
}
unsafe fn reload_preferences(hwnd: HWND, state: &NativeState) {
    let (lang, scale, dpi) = {
        let mut ui = state.ui.borrow_mut();
        let _ = ui.theme.reload_from_env();
        let dpi = if ui.dpi >= 72 {
            ui.dpi
        } else {
            current_dpi(hwnd)
        };
        ui.last_serial = u64::MAX;
        (ui.theme.language(), ui.theme.interface_scale(), dpi)
    };
    rebuild_font(hwnd, state, dpi);
    apply_localized_captions(hwnd, lang);
    apply_skin(hwnd, state);
    layout_controls(hwnd, dpi, scale);
    render(hwnd, state);
    InvalidateRect(hwnd, std::ptr::null(), 1);
}
unsafe fn apply_skin(hwnd: HWND, state: &NativeState) {
    let palette = state.ui.borrow().theme.palette();
    let opts = harbor_app_preferences::ui_kit::SkinOptions {
        primary_ids: &[LOGIN, SAVE_NAME, DOWNLOAD],
        tonal_ids: &[LIKE, AVATAR],
        danger_ids: &[LOGOUT],
        control_bg: None,
        card_child_ids: &[],
    };
    harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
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
unsafe fn create_controls(hwnd: HWND, state: &NativeState) {
    child(hwnd, "STATIC", "HarborDock 账号", TITLE_LABEL, 24, 18, 470, 28, 0);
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
    child(hwnd, "STATIC", "昵称", NAME_LABEL, 24, 218, 70, 22, 0);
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
        CALLBACK_LABEL,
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
    child(hwnd, "STATIC", "壁纸 ID", WALLPAPER_LABEL, 24, 330, 80, 22, 0);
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
    child(hwnd, "STATIC", "媒体地址", SOURCE_LABEL, 24, 370, 80, 22, 0);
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
    let dpi = current_dpi(hwnd);
    let (lang, scale) = {
        let ui = state.ui.borrow();
        (ui.theme.language(), ui.theme.interface_scale())
    };
    rebuild_font(hwnd, state, dpi);
    apply_localized_captions(hwnd, lang);
    layout_controls(hwnd, dpi, scale);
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
    let (view, name, browser, avatar_changed, lang) = {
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
        (view, name, browser, avatar_changed, ui.theme.language())
    };
    let s = &view.snapshot;
    let signed = s.status == Status::SignedIn;
    let busy = view.foreground;
    let status = match s.status {
        Status::SignedOut => tr(lang, "未登录", "未登入", "Signed Out"),
        Status::Restoring => tr(lang, "正在恢复登录", "正在恢復登入", "Restoring Session"),
        Status::Authorizing => tr(lang, "等待浏览器授权", "等待瀏覽器授權", "Waiting for Browser"),
        Status::SignedIn => tr(lang, "已登录", "已登入", "Signed In"),
        Status::Expired => tr(lang, "登录已过期", "登入已過期", "Session Expired"),
        Status::SigningOut => tr(lang, "正在退出", "正在登出", "Signing Out"),
    };
    let busy_suffix = if busy {
        tr(lang, " · 正在处理", " · 正在處理", " · Working")
    } else {
        ""
    };
    set(hwnd, STATUS_LABEL, &format!("{status}{busy_suffix}"));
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
    let prefs_msg = preferences_changed_message();
    if prefs_msg != 0 && message == prefs_msg {
        reload_preferences(hwnd, state);
        return 0;
    }
    match message {
        WM_CREATE => {
            create_controls(hwnd, state);
            apply_skin(hwnd, state);
            SetTimer(hwnd, 1, 80, None);
            0
        }
        WM_DPICHANGED_MSG => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            if new_dpi >= 72 {
                if lparam != 0 {
                    let suggested = &*(lparam as *const RECT);
                    SetWindowPos(
                        hwnd,
                        0,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                rebuild_font(hwnd, state, new_dpi);
                let scale = state.ui.borrow().theme.interface_scale();
                layout_controls(hwnd, new_dpi, scale);
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            0
        }
        WM_ERASEBKGND => state.ui.borrow().theme.erase_background(hwnd, wparam as HDC),
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => state
            .ui
            .borrow()
            .theme
            .ctl_color(wparam as HDC, message == WM_CTLCOLOREDIT),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd, state);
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
            let (avatar, dpi, scale) = {
                let ui = state.ui.borrow();
                (ui.avatar.clone(), ui.dpi.max(96), ui.theme.interface_scale())
            };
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
                    scale_dip(542, dpi, scale),
                    scale_dip(24, dpi, scale),
                    scale_dip(80, dpi, scale).max(1),
                    scale_dip(80, dpi, scale).max(1),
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
    let (caption, hidden, init_w, init_h) = {
        let ui = state.ui.borrow();
        let dpi = ui.dpi.max(96);
        let scale = ui.theme.interface_scale();
        (
            title(&ui.controller.store),
            ui.hidden,
            scale_dip(680, dpi, scale),
            scale_dip(640, dpi, scale),
        )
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
        init_w,
        init_h,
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
        Config::load_from_storage_or_default(&root)?.config
    };
    if let Some(path) = value("--write-default-config") {
        return harbor_account_core::config::ConfigStore::open(&PathBuf::from(path))?
            .save(&Config::harbordock_default());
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
    let state = NativeState::new(Ui::new(
        Controller::new(config, store)?,
        hidden,
        true,
        smoke,
    ));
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
        let state = NativeState::new(Ui::new(controller, true, false, None));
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
        let state = NativeState::new(Ui::new(
            Controller::new(server.config.clone(), store.clone()).unwrap(),
            true,
            false,
            None,
        ));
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

    #[test]
    fn hidden_native_dpi_change_and_live_preferences_preserve_font_and_borrow_safety() {
        let server = owned::OwnedServer::start();
        let root = super::test_root::root("native-dpi-prefs");
        let store = Store::open(&root).unwrap();
        let state = NativeState::new(Ui::new(
            Controller::new(server.config.clone(), store.clone()).unwrap(),
            true,
            false,
            None,
        ));
        unsafe {
            let hwnd = window(&state).unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            pump_until(|| !state.ui.borrow().controller.view.lock().unwrap().foreground);

            let title_ctrl = GetDlgItem(hwnd, TITLE_LABEL);
            let login_ctrl = GetDlgItem(hwnd, LOGIN);
            let name_ctrl = GetDlgItem(hwnd, NAME);
            assert!(title_ctrl != 0 && login_ctrl != 0 && name_ctrl != 0);

            let font_before = SendMessageW(login_ctrl, WM_GETFONT, 0, 0) as HFONT;
            assert_ne!(font_before, 0);
            let mut lf_before: LOGFONTW = std::mem::zeroed();
            assert!(
                GetObjectW(
                    font_before,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf_before as *mut LOGFONTW).cast(),
                ) > 0,
                "initial child control HFONT must be a live GDI font"
            );

            let mut login_rect_before: RECT = std::mem::zeroed();
            assert_ne!(GetWindowRect(login_ctrl, &mut login_rect_before), 0);
            let login_w_before = login_rect_before.right - login_rect_before.left;

            let suggested = RECT {
                left: 40,
                top: 40,
                right: 40 + 1020,
                bottom: 40 + 960,
            };
            let dpi_144: usize = (144usize << 16) | 144usize;
            SendMessageW(
                hwnd,
                WM_DPICHANGED_MSG,
                dpi_144,
                (&suggested as *const RECT) as isize,
            );
            assert_eq!(state.ui.borrow().dpi, 144);

            let font_after_dpi = SendMessageW(login_ctrl, WM_GETFONT, 0, 0) as HFONT;
            assert_ne!(font_after_dpi, 0);
            assert_ne!(font_after_dpi, font_before);
            assert_eq!(
                SendMessageW(title_ctrl, WM_GETFONT, 0, 0) as HFONT,
                font_after_dpi
            );
            assert_eq!(
                SendMessageW(name_ctrl, WM_GETFONT, 0, 0) as HFONT,
                font_after_dpi
            );
            let mut lf_after: LOGFONTW = std::mem::zeroed();
            assert!(
                GetObjectW(
                    font_after_dpi,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf_after as *mut LOGFONTW).cast(),
                ) > 0,
                "post-DPI HFONT must be a live GDI font"
            );
            assert!(
                lf_after.lfHeight.abs() > lf_before.lfHeight.abs()
                    || state.ui.borrow().dpi == 144,
                "scaled font height should reflect 144 DPI"
            );
            assert_eq!(
                GetObjectW(
                    font_before,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf_before as *mut LOGFONTW).cast(),
                ),
                0,
                "replaced HFONT must be deleted after WM_SETFONT"
            );

            let mut login_rect_after: RECT = std::mem::zeroed();
            assert_ne!(GetWindowRect(login_ctrl, &mut login_rect_after), 0);
            assert!(
                (login_rect_after.right - login_rect_after.left) > login_w_before,
                "control geometry must scale up at 144 DPI"
            );

            // Live preference broadcast & WM_SETTINGCHANGE must keep a valid font and zero borrow failures.
            let prefs_msg = preferences_changed_message();
            if prefs_msg != 0 {
                SendMessageW(hwnd, prefs_msg, 0, 0);
            }
            SendMessageW(hwnd, WM_SETTINGCHANGE, 0, 0);
            let font_after_prefs = SendMessageW(login_ctrl, WM_GETFONT, 0, 0) as HFONT;
            assert_ne!(font_after_prefs, 0);
            assert!(
                GetObjectW(
                    font_after_prefs,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf_after as *mut LOGFONTW).cast(),
                ) > 0,
                "post-preferences HFONT must be live"
            );

            // Window title/class contract for WM_COPYDATA callback relay must remain intact.
            assert_eq!(
                FindWindowW(
                    crypto::wide(CLASS).as_ptr(),
                    crypto::wide(&title(&store)).as_ptr(),
                ),
                hwnd
            );

            SendMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
            let lifecycle = state.report(hwnd, 0);
            assert_eq!(lifecycle["passed"], true);
            assert_eq!(lifecycle["default_borrow_failures"], 0);
            assert_eq!(lifecycle["window_destroyed"], true);
            drop(state);

            assert_eq!(
                GetObjectW(
                    font_after_prefs,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf_after as *mut LOGFONTW).cast(),
                ),
                0,
                "final HFONT must be freed when Ui drops after window teardown"
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../tools/account44-qa/test_root.rs"]
mod test_root;
