//! Complete application preferences UI; only the explicit Save action invokes
//! Session's system writer. Native QA injects a GUID-scoped HKCU backend.
use super::*;
use app::registry::{TemporaryKey, WindowsStartup};
use harbor_app_preferences::{self as app, Consumer, Language, Preferences, Session, Theme};
use std::path::Path;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::SetScrollInfo;

// windows-sys 0.52's offline package omits the Shell_Common feature. Bind only
// these two documented shell32 functions rather than introducing a runtime.
#[repr(C)]
#[allow(non_snake_case)]
struct BROWSEINFOW {
    hwndOwner: HWND,
    pidlRoot: *const std::ffi::c_void,
    pszDisplayName: *mut u16,
    lpszTitle: *const u16,
    ulFlags: u32,
    lpfn: Option<unsafe extern "system" fn(HWND, u32, LPARAM, LPARAM) -> i32>,
    lParam: LPARAM,
    iImage: i32,
}
#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(info: *const BROWSEINFOW) -> *mut std::ffi::c_void;
    fn SHGetPathFromIDListW(pidl: *const std::ffi::c_void, path: *mut u16) -> i32;
}
const BIF_RETURNONLYFSDIRS: u32 = 1;
const BIF_NEWDIALOGSTYLE: u32 = 64;

const CLASS: &str = "HarborDesk.ApplicationSettings.v2";
const WIDTH: i32 = 780;
const HEIGHT: i32 = 730;
pub(super) const LANG: i32 = 7100;
const THEME: i32 = 7101;
const ZOOM: i32 = 7102;
const AUTOSTART: i32 = 7103;
const BALANCED: i32 = 7104;
const GAME: i32 = 7105;
const AUTO_GAME: i32 = 7106;
const UPDATES: i32 = 7107;
const GAMES: i32 = 7108;
const ADD_GAME: i32 = 7109;
const DATA: i32 = 7110;
const PICK_DATA: i32 = 7111;
const WALLPAPER: i32 = 7112;
const PICK_WALLPAPER: i32 = 7113;
const SAVE: i32 = 7114;
const CANCEL: i32 = 7115;
const REFRESH: i32 = 7116;
const EXIT: i32 = 7117;
const STATUS: i32 = 7118;
const NOTE: i32 = 7119;
const TITLE: i32 = 7120;
const LANG_LABEL: i32 = 7121;
const THEME_LABEL: i32 = 7122;
const ZOOM_LABEL: i32 = 7123;
const GAMES_LABEL: i32 = 7124;
const DATA_LABEL: i32 = 7125;
const WALL_LABEL: i32 = 7126;
const MIGRATE_DATA: i32 = 7127;
const TABS: &[i32] = &[
    LANG,
    THEME,
    ZOOM,
    AUTOSTART,
    BALANCED,
    GAME,
    AUTO_GAME,
    UPDATES,
    GAMES,
    ADD_GAME,
    DATA,
    PICK_DATA,
    MIGRATE_DATA,
    WALLPAPER,
    PICK_WALLPAPER,
    SAVE,
    CANCEL,
    REFRESH,
    EXIT,
];
const EDITABLE: &[i32] = &[
    LANG,
    THEME,
    ZOOM,
    AUTOSTART,
    BALANCED,
    GAME,
    AUTO_GAME,
    UPDATES,
    GAMES,
    ADD_GAME,
    DATA,
    PICK_DATA,
    MIGRATE_DATA,
    WALLPAPER,
    PICK_WALLPAPER,
    SAVE,
    CANCEL,
];
const ACTIONS: &[i32] = &[
    ADD_GAME,
    PICK_DATA,
    MIGRATE_DATA,
    PICK_WALLPAPER,
    SAVE,
    CANCEL,
    REFRESH,
    EXIT,
];
const LANGUAGES: &[Language] = &[
    Language::SimplifiedChinese,
    Language::TraditionalChinese,
    Language::English,
];
const THEMES: &[Theme] = &[Theme::System, Theme::Light, Theme::Dark];

pub(super) fn tr<'a>(lang: Language, cn: &'a str, tw: &'a str, en: &'a str) -> &'a str {
    match lang {
        Language::SimplifiedChinese => cn,
        Language::TraditionalChinese => tw,
        Language::English => en,
    }
}
pub(super) fn load_style(root: &Path) -> Preferences {
    app::load_for_consumer(root).unwrap_or_default()
}
pub(super) struct Visual {
    pub preferences: Preferences,
    pub palette: app::runtime::UiThemePalette,
    pub brush: HBRUSH,
    pub card_brush: HBRUSH,
    pub input_brush: HBRUSH,
    pub background: u32,
    pub foreground: u32,
    pub muted: u32,
    pub card: u32,
    pub input: u32,
}
impl Visual {
    pub(super) fn resolve_colors(
        _theme: Theme,
        palette: app::runtime::UiThemePalette,
    ) -> (u32, u32) {
        (palette.background, palette.foreground)
    }

    pub fn new(p: Preferences) -> Self {
        let palette = app::runtime::resolve_theme_palette(p.ui_theme);
        let (background, foreground) = Self::resolve_colors(p.ui_theme, palette);
        let tokens = app::ui_kit::UiTokens::from_palette(palette);
        Self {
            preferences: p,
            palette,
            brush: unsafe { CreateSolidBrush(background) },
            card_brush: unsafe { CreateSolidBrush(tokens.card) },
            input_brush: unsafe { CreateSolidBrush(tokens.card_alt) },
            background,
            foreground,
            muted: tokens.muted,
            card: tokens.card,
            input: tokens.card_alt,
        }
    }
}
impl Consumer for Visual {
    fn apply(&mut self, p: &Preferences) -> Result<Vec<&'static str>, String> {
        p.validate()?;
        let next = Self::new(p.clone());
        if next.brush == 0 {
            return Err(error("创建设置主题画刷"));
        }
        *self = next;
        Ok(vec!["language", "uiTheme", "interfaceScale"])
    }
}
impl Drop for Visual {
    fn drop(&mut self) {
        if self.brush != 0 {
            unsafe { DeleteObject(self.brush) };
        }
        if self.card_brush != 0 {
            unsafe { DeleteObject(self.card_brush) };
        }
        if self.input_brush != 0 {
            unsafe { DeleteObject(self.input_brush) };
        }
    }
}
struct GeneralState {
    session: Session,
    visual: Visual,
    fonts: Option<ControlFonts>,
    font_scale: f32,
    syncing: bool,
    scroll: [i32; 2],
    created: Option<String>,
    applied: Vec<&'static str>,
}
struct GeneralWindow {
    hwnd: HWND,
    state: Box<UnsafeCell<GeneralState>>,
}
impl GeneralWindow {
    fn alive(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self.state.get() as isize }
    }
    fn state(&self) -> &GeneralState {
        unsafe { &*self.state.get() }
    }
}
impl Drop for GeneralWindow {
    fn drop(&mut self) {
        if self.alive() {
            unsafe { DestroyWindow(self.hwnd) };
        }
        self.state.get_mut().fonts.take();
    }
}
unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut GeneralState> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GeneralState).as_mut()
}
fn get_text(hwnd: HWND, id: i32) -> String {
    let h = unsafe { GetDlgItem(hwnd, id) };
    let n = unsafe { GetWindowTextLengthW(h) }.clamp(0, 32768) as usize;
    let mut b = vec![0; n + 1];
    let got = unsafe { GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..got])
}
fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { SendMessageW(GetDlgItem(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}
fn check(hwnd: HWND, id: i32, value: bool) {
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id),
            BM_SETCHECK,
            if value { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        )
    };
}
fn language(hwnd: HWND) -> Language {
    unsafe {
        state(hwnd)
            .map(|s| s.visual.preferences.language)
            .unwrap_or(Language::SimplifiedChinese)
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let mut handles = Vec::new();
    for id in [
        TITLE,
        LANG_LABEL,
        THEME_LABEL,
        ZOOM_LABEL,
        GAMES_LABEL,
        DATA_LABEL,
        WALL_LABEL,
        NOTE,
    ] {
        handles.push(child(hwnd, "STATIC", "", id, 0, 0));
    }
    for id in TABS {
        let (class, style, ex) = if [LANG, THEME, ZOOM].contains(id) {
            ("COMBOBOX", CBS_DROPDOWNLIST as u32 | WS_VSCROLL, 0)
        } else if [AUTOSTART, BALANCED, GAME, AUTO_GAME, UPDATES].contains(id) {
            ("BUTTON", BS_AUTOCHECKBOX as u32, 0)
        } else if *id == GAMES {
            (
                "EDIT",
                ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32 | WS_VSCROLL,
                WS_EX_CLIENTEDGE,
            )
        } else if [DATA, WALLPAPER].contains(id) {
            ("EDIT", ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE)
        } else {
            ("BUTTON", BS_PUSHBUTTON as u32, 0)
        };
        handles.push(child(hwnd, class, "", *id, style | WS_TABSTOP, ex));
    }
    handles.push(child(
        hwnd,
        "EDIT",
        "",
        STATUS,
        ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
        0,
    ));
    if handles.contains(&0) {
        return Err(error("创建通用设置控件"));
    }
    for id in [DATA, WALLPAPER, GAMES] {
        unsafe {
            SendMessageW(
                GetDlgItem(hwnd, id),
                EM_SETLIMITTEXT,
                if id == GAMES { 32768 } else { 2048 },
                0,
            )
        };
    }
    fill(hwnd, LANG, ["简体中文", "繁體中文", "English"]);
    fill(
        hwnd,
        ZOOM,
        app::INTERFACE_SCALES.iter().map(|s| format!("{s}%")),
    );
    Ok(())
}
fn labels(hwnd: HWND) {
    let l = language(hwnd);
    let rows=[
        (TITLE,"通用设置","通用設定","Application settings"),
        (LANG_LABEL,"界面语言","介面語言","Language"),(THEME_LABEL,"界面主题","介面主題","Theme"),(ZOOM_LABEL,"界面缩放","介面縮放","UI scale"),
        (AUTOSTART,"登录 Windows 后启动 HarborDesk","登入 Windows 後啟動 HarborDesk","Start HarborDesk when signing in to Windows"),
        (BALANCED,"均衡模式（降低后台采样与特效频率）","均衡模式（降低背景取樣與特效頻率）","Balanced mode (reduces background sampling and effect rate)"),
        (GAME,"游戏模式（暂停壁纸/频谱动效并降低采样）","遊戲模式（暫停桌布/頻譜動效並降低取樣）","Game mode (pauses dynamic effects and lowers sampling)"),
        (AUTO_GAME,"检测下列游戏（运行时自动进入游戏模式）","偵測下列遊戲（執行時自動進入遊戲模式）","Auto game mode (suppresses effects while listed games run)"),
        (UPDATES,"自动检查更新提醒（每日检查，冷却 6 小时）","自動檢查更新提醒（每日檢查，冷卻 6 小時）","Automatic update reminders (daily check, 6h cooldown)"),
        (GAMES_LABEL,"游戏程序：每行一个绝对 .exe 路径，最多 16 个，可直接编辑删除","遊戲程式：每行一個絕對 .exe 路徑，最多 16 個，可直接編輯刪除","Games: one absolute .exe path per line, up to 16; edit lines to remove"),
        (ADD_GAME,"添加程序…","新增程式…","Add program…"),
        (DATA_LABEL,"数据目录（空=默认目录；“迁移数据”执行原子迁移，“保存”仅记录路径）","資料目錄（空白=預設目錄；「遷移資料」執行原子遷移，「儲存」僅記錄路徑）","Data directory (empty=default; Migrate moves data atomically, Save records path)"),
        (WALL_LABEL,"壁纸目录（空=数据目录下 Wallpapers；壁纸面板实时读取）","桌布目錄（空白=資料目錄下 Wallpapers；桌布面板即時讀取）","Wallpaper directory (empty=Wallpapers under data root; live in wallpaper panel)"),
        (PICK_DATA,"选择…","選擇…","Browse…"),(MIGRATE_DATA,"迁移数据","遷移資料","Migrate"),(PICK_WALLPAPER,"选择…","選擇…","Browse…"),
        (SAVE,"保存并应用(&S)","儲存並套用(&S)","Save and apply (&S)"),(CANCEL,"取消草稿(&C)","取消草稿(&C)","Cancel draft (&C)"),
        (REFRESH,"刷新(&R)","重新讀取(&R)","Reload (&R)"),(EXIT,"关闭","關閉","Close"),
        (NOTE,"保存后立即广播并应用语言、主题、缩放、均衡/游戏模式、壁纸目录与更新提醒，并读回开机启动状态。点击“迁移数据”可原子迁移数据并支持失败回退。Esc/关闭放弃草稿。",
              "儲存後立即廣播並套用語言、主題、縮放、均衡/遊戲模式、桌布目錄與更新提醒，並讀回開機啟動狀態。點擊「遷移資料」可原子遷移資料並支援失敗回退。Esc/關閉放棄草稿。",
              "Save broadcasts and applies language, theme, scale, balanced/game policy, wallpaper directory and update reminders across windows. Click Migrate to move data atomically with rollback. Esc/Close discards draft."),
    ];
    for (id, cn, tw, en) in rows {
        set_text(hwnd, id, tr(l, cn, tw, en));
    }
    unsafe {
        SetWindowTextW(
            hwnd,
            wide(tr(
                l,
                "HarborDesk · 通用设置",
                "HarborDesk · 通用設定",
                "HarborDesk · Application settings",
            ))
            .as_ptr(),
        );
    }
    let previous = selected(hwnd, THEME);
    unsafe { SendMessageW(GetDlgItem(hwnd, THEME), CB_RESETCONTENT, 0, 0) };
    fill(
        hwnd,
        THEME,
        [
            tr(l, "跟随系统", "跟隨系統", "System"),
            tr(l, "浅色", "淺色", "Light"),
            tr(l, "深色", "深色", "Dark"),
        ],
    );
    if previous < THEMES.len() {
        select(hwnd, THEME, previous);
    }
}
fn draft_from_controls(hwnd: HWND) -> Result<Preferences, String> {
    if unsafe { state(hwnd).is_none_or(|s| s.session.read_only()) } {
        return Err("preferences are read-only".into());
    }
    Ok(Preferences {
        language: *LANGUAGES
            .get(selected(hwnd, LANG))
            .ok_or("language selection invalid")?,
        ui_theme: *THEMES
            .get(selected(hwnd, THEME))
            .ok_or("theme selection invalid")?,
        interface_scale: *app::INTERFACE_SCALES
            .get(selected(hwnd, ZOOM))
            .ok_or("scale selection invalid")?,
        autostart: checked(hwnd, AUTOSTART),
        balanced_mode: checked(hwnd, BALANCED),
        game_mode: checked(hwnd, GAME),
        auto_game_mode: checked(hwnd, AUTO_GAME),
        update_reminders: checked(hwnd, UPDATES),
        game_programs: get_text(hwnd, GAMES)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        data_directory: get_text(hwnd, DATA).trim().to_owned(),
        wallpaper_directory: get_text(hwnd, WALLPAPER).trim().to_owned(),
    })
}
fn update_status(hwnd: HWND, extra: Option<&str>) {
    let l = language(hwnd);
    let Some(status) = (unsafe {
        state(hwnd).map(|s| {
            let actual = match &s.session.startup {
                Ok(_) => format!(
                    "registered={} effective={}",
                    s.session.registered(),
                    s.session.effective_autostart()
                ),
                Err(e) => format!("unavailable: {e}"),
            };
            format!(
                "{}{}\r\n{}: {actual}\r\n{}\r\n{}",
                if s.session.dirty() {
                    tr(l, "草稿未保存。 ", "草稿未儲存。 ", "Unsaved draft. ")
                } else {
                    ""
                },
                extra.unwrap_or(&s.session.notice),
                tr(l, "系统启动项", "系統啟動項", "System startup"),
                s.session.path().display(),
                s.session.backend_description()
            )
        })
    }) else {
        return;
    };
    set_text(hwnd, STATUS, &status);
}
fn render(hwnd: HWND) {
    let Some((draft, readonly)) = (unsafe {
        state(hwnd).map(|s| {
            s.syncing = true;
            (s.session.draft.clone(), s.session.read_only())
        })
    }) else {
        return;
    };
    labels(hwnd);
    for id in EDITABLE {
        enable(hwnd, *id, !readonly);
    }
    if let Some(p) = draft {
        select(
            hwnd,
            LANG,
            LANGUAGES.iter().position(|v| *v == p.language).unwrap(),
        );
        select(
            hwnd,
            THEME,
            THEMES.iter().position(|v| *v == p.ui_theme).unwrap(),
        );
        select(
            hwnd,
            ZOOM,
            app::INTERFACE_SCALES
                .iter()
                .position(|v| *v == p.interface_scale)
                .unwrap_or(1),
        );
        for (id, v) in [
            (AUTOSTART, p.autostart),
            (BALANCED, p.balanced_mode),
            (GAME, p.game_mode),
            (AUTO_GAME, p.auto_game_mode),
            (UPDATES, p.update_reminders),
        ] {
            check(hwnd, id, v);
        }
        set_text(hwnd, GAMES, &p.game_programs.join("\r\n"));
        set_text(hwnd, DATA, &p.data_directory);
        set_text(hwnd, WALLPAPER, &p.wallpaper_directory);
    }
    unsafe {
        if let Some(s) = state(hwnd) {
            s.syncing = false;
        }
    }
    update_status(hwnd, None);
    layout(hwnd);
}
fn layout(hwnd: HWND) {
    let Some((scale, offset)) = (unsafe {
        state(hwnd).map(|s| {
            (
                GetDpiForWindow(hwnd).max(96) as f32 / 96.
                    * s.visual.preferences.interface_scale as f32
                    / 100.,
                s.scroll,
            )
        })
    }) else {
        return;
    };
    let mut client: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let mut adjusted = offset;
    for (axis, content, page) in [
        (0, px(WIDTH, scale), client.right),
        (1, px(HEIGHT, scale), client.bottom),
    ] {
        adjusted[axis] = adjusted[axis].clamp(0, (content - page).max(0));
        let info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: content - 1,
            nPage: page.max(1) as u32,
            nPos: adjusted[axis],
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(hwnd, if axis == 0 { SB_HORZ } else { SB_VERT }, &info, 1) };
    }
    unsafe {
        if let Some(s) = state(hwnd) {
            s.scroll = adjusted;
        }
    }
    let placements = [
        (TITLE, 24, 14, 732, 34),
        (LANG_LABEL, 36, 68, 210, 22),
        (THEME_LABEL, 280, 68, 210, 22),
        (ZOOM_LABEL, 524, 68, 210, 22),
        (LANG, 36, 92, 210, 200),
        (THEME, 280, 92, 210, 200),
        (ZOOM, 524, 92, 210, 200),
        (AUTOSTART, 36, 148, 704, 28),
        (BALANCED, 36, 182, 704, 28),
        (GAME, 36, 216, 704, 28),
        (AUTO_GAME, 36, 250, 704, 28),
        (UPDATES, 36, 284, 704, 28),
        (GAMES_LABEL, 36, 336, 704, 22),
        (GAMES, 36, 362, 540, 74),
        (ADD_GAME, 588, 362, 152, 34),
        (DATA_LABEL, 36, 446, 704, 22),
        (DATA, 36, 472, 424, 30),
        (PICK_DATA, 470, 472, 108, 30),
        (MIGRATE_DATA, 588, 472, 152, 30),
        (WALL_LABEL, 36, 512, 704, 22),
        (WALLPAPER, 36, 538, 540, 30),
        (PICK_WALLPAPER, 588, 538, 152, 30),
        (NOTE, 24, 586, 732, 40),
        (STATUS, 24, 630, 732, 44),
        (SAVE, 24, 684, 200, 34),
        (CANCEL, 236, 684, 180, 34),
        (REFRESH, 428, 684, 152, 34),
        (EXIT, 592, 684, 164, 34),
    ];
    for (id, x, y, w, h) in placements {
        unsafe {
            MoveWindow(
                GetDlgItem(hwnd, id),
                px(x, scale) - adjusted[0],
                px(y, scale) - adjusted[1],
                px(w, scale),
                px(h, scale),
                1,
            )
        };
    }
    let replace = unsafe {
        state(hwnd).is_some_and(|s| s.fonts.is_none() || (s.font_scale - scale).abs() > 0.001)
    };
    if replace {
        let fonts = ControlFonts::new(scale);
        for (id, _, _, _, _) in placements {
            fonts.apply(
                unsafe { GetDlgItem(hwnd, id) },
                if id == TITLE {
                    FontRole::Heading
                } else if [NOTE, STATUS, GAMES_LABEL, DATA_LABEL, WALL_LABEL].contains(&id) {
                    FontRole::Caption
                } else {
                    FontRole::Body
                },
            );
        }
        unsafe {
            if let Some(s) = state(hwnd) {
                s.fonts = Some(fonts);
                s.font_scale = scale;
            }
        }
    }
}
fn scroll(hwnd: HWND, axis: usize, code: i32) {
    let bar = if axis == 0 { SB_HORZ } else { SB_VERT };
    let mut info: SCROLLINFO = unsafe { zeroed() };
    info.cbSize = size_of::<SCROLLINFO>() as u32;
    info.fMask = SIF_ALL;
    unsafe { GetScrollInfo(hwnd, bar, &mut info) };
    let next = match code {
        SB_LINEUP => info.nPos - 30,
        SB_LINEDOWN => info.nPos + 30,
        SB_PAGEUP => info.nPos - info.nPage as i32,
        SB_PAGEDOWN => info.nPos + info.nPage as i32,
        SB_TOP => 0,
        SB_BOTTOM => info.nMax,
        SB_THUMBTRACK | SB_THUMBPOSITION => info.nTrackPos,
        _ => info.nPos,
    };
    unsafe {
        if let Some(s) = state(hwnd) {
            s.scroll[axis] = next;
        }
    }
    layout(hwnd);
}
fn reveal(hwnd: HWND, id: i32) {
    let mut r: RECT = unsafe { zeroed() };
    let mut client: RECT = unsafe { zeroed() };
    unsafe {
        GetWindowRect(GetDlgItem(hwnd, id), &mut r);
        MapWindowPoints(0, hwnd, &mut r as *mut _ as *mut POINT, 2);
        GetClientRect(hwnd, &mut client);
    }
    unsafe {
        if let Some(s) = state(hwnd) {
            if r.top < 0 {
                s.scroll[1] += r.top - 8;
            } else if r.bottom > client.bottom {
                s.scroll[1] += r.bottom - client.bottom + 8;
            }
            if r.left < 0 {
                s.scroll[0] += r.left - 8;
            } else if r.right > client.right {
                s.scroll[0] += r.right - client.right + 8;
            }
        }
    }
    layout(hwnd);
}
fn pick_folder(hwnd: HWND) -> Result<Option<String>, String> {
    let title = wide(tr(
        language(hwnd),
        "选择已存在的本地目录",
        "選擇已存在的本機目錄",
        "Choose an existing local directory",
    ));
    let mut display = [0u16; 260];
    let info = BROWSEINFOW {
        hwndOwner: hwnd,
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..unsafe { zeroed() }
    };
    let pidl = unsafe { SHBrowseForFolderW(&info) };
    if pidl.is_null() {
        return Ok(None);
    }
    let mut path = [0u16; 260];
    let got = unsafe { SHGetPathFromIDListW(pidl, path.as_mut_ptr()) };
    unsafe { CoTaskMemFree(pidl as _) };
    if got == 0 {
        return Err("folder path is unavailable or exceeds picker length".into());
    }
    let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(Some(String::from_utf16_lossy(&path[..end])))
}
fn pick_program(hwnd: HWND) -> Result<Option<String>, String> {
    let mut path = [0u16; 2049];
    let filter = wide("Windows executable (*.exe)\0*.exe\0\0");
    let title = wide(tr(
        language(hwnd),
        "选择游戏程序",
        "選擇遊戲程式",
        "Choose a game executable",
    ));
    let mut info: OPENFILENAMEW = unsafe { zeroed() };
    info.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    info.hwndOwner = hwnd;
    info.lpstrFile = path.as_mut_ptr();
    info.nMaxFile = path.len() as u32;
    info.lpstrFilter = filter.as_ptr();
    info.lpstrTitle = title.as_ptr();
    info.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
    if unsafe { GetOpenFileNameW(&mut info) } == 0 {
        let code = unsafe { CommDlgExtendedError() };
        return if code == 0 {
            Ok(None)
        } else {
            Err(format!("file picker: {code}"))
        };
    }
    let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(Some(String::from_utf16_lossy(&path[..end])))
}
fn apply_saved(hwnd: HWND) -> Result<(), String> {
    let Some(p) = (unsafe { state(hwnd).and_then(|s| s.session.saved.clone()) }) else {
        return Ok(());
    };
    let applied = unsafe {
        if let Some(s) = state(hwnd) {
            let applied = s.visual.apply(&p)?;
            s.applied = applied.clone();
            s.scroll = [0, 0];
            applied
        } else {
            return Ok(());
        }
    };
    let _ = applied;
    apply_skin(hwnd);
    unsafe {
        InvalidateRect(hwnd, null(), 1);
    }
    Ok(())
}
fn apply_skin(hwnd: HWND) {
    let Some(palette) = (unsafe { state(hwnd).map(|s| s.visual.palette) }) else {
        return;
    };
    let opts = app::ui_kit::SkinOptions {
        primary_ids: &[SAVE],
        tonal_ids: &[MIGRATE_DATA],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[
            AUTOSTART,
            BALANCED,
            GAME,
            AUTO_GAME,
            UPDATES,
            ADD_GAME,
            PICK_DATA,
            MIGRATE_DATA,
            PICK_WALLPAPER,
        ],
    };
    app::ui_kit::skin_window(hwnd, palette, &opts);
}
fn format_migration_error(raw: &str) -> String {
    if let Some(detail) = raw.strip_prefix("data migration refused: target directory is not empty") {
        let entry = detail.trim().trim_start_matches('(').trim_end_matches(')');
        if entry.is_empty() {
            return "目标目录不是空目录，请先选择空目录或清理后再迁移。".to_owned();
        }
        return format!(
            "目标目录不是空目录（发现已有项目：{entry}），请先选择空目录或清理后再迁移。"
        );
    }
    if raw.contains("target and source directories overlap") {
        return "目标目录与当前数据目录存在包含关系，请选择完全独立的本地目录。".to_owned();
    }
    if raw.contains("target is not a regular directory") {
        return "目标路径不是普通文件夹（可能是文件或符号链接），请重新选择普通本地目录。".to_owned();
    }
    if raw.contains("target has no parent directory") {
        return "不能直接迁移到磁盘根目录，请选择具体的子目录（例如 D:\\HarborDockData）。".to_owned();
    }
    if raw.contains("source is not a regular directory") {
        return "当前数据目录不是普通文件夹，已取消迁移。".to_owned();
    }
    if raw.contains("reparse entry in source") {
        return format!("原数据目录包含不支持的符号链接/重解析点，已取消迁移：{raw}");
    }
    if raw.contains("data root changed externally") {
        return "迁移期间检测到其他进程修改了数据目录配置，已安全取消并保留原数据。".to_owned();
    }
    format!("数据迁移已取消/回退（原数据已保留）：{raw}")
}
fn action(hwnd: HWND, id: i32, notification: u16) {
    if unsafe { state(hwnd).is_none_or(|s| s.syncing) } {
        return;
    }
    if notification == BN_SETFOCUS as u16 && TABS.contains(&id)
        || notification == EN_SETFOCUS as u16 && [DATA, WALLPAPER, GAMES].contains(&id)
        || notification == CBN_SETFOCUS as u16 && [LANG, THEME, ZOOM].contains(&id)
    {
        reveal(hwnd, id);
        return;
    }
    let edit = ([LANG, THEME, ZOOM].contains(&id) && notification == CBN_SELCHANGE as u16)
        || ([DATA, WALLPAPER, GAMES].contains(&id) && notification == EN_CHANGE as u16)
        || ([AUTOSTART, BALANCED, GAME, AUTO_GAME, UPDATES].contains(&id)
            && notification == BN_CLICKED as u16);
    let click = ACTIONS.contains(&id) && notification == BN_CLICKED as u16;
    if (!edit && !click) || unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } == 0 {
        return;
    }
    if id == EXIT {
        unsafe {
            if let Some(s) = state(hwnd) {
                s.session.cancel();
            }
            DestroyWindow(hwnd);
        }
        return;
    }
    if [PICK_DATA, PICK_WALLPAPER, ADD_GAME].contains(&id) {
        let result = if id == ADD_GAME {
            pick_program(hwnd)
        } else {
            pick_folder(hwnd)
        };
        match result {
            Ok(Some(path)) => {
                if id == ADD_GAME {
                    let old = get_text(hwnd, GAMES);
                    let separator = if old.is_empty() { "" } else { "\r\n" };
                    set_text(hwnd, GAMES, &format!("{old}{separator}{path}"));
                } else {
                    set_text(hwnd, if id == PICK_DATA { DATA } else { WALLPAPER }, &path);
                }
            }
            Ok(None) => {}
            Err(e) => update_status(hwnd, Some(&e)),
        }
        return;
    }
    if edit {
        if let Ok(p) = draft_from_controls(hwnd) {
            unsafe {
                if let Some(s) = state(hwnd) {
                    let _ = s.session.edit(p);
                }
            }
        }
        update_status(hwnd, None);
        return;
    }
    if id == MIGRATE_DATA {
        let local_root = unsafe {
            state(hwnd)
                .and_then(|s| s.session.path().parent()?.parent()?.parent().map(Path::to_owned))
        };
        let Some(local_root) = local_root else {
            update_status(hwnd, Some("无法解析当前配置根目录。"));
            return;
        };
        let requested = get_text(hwnd, DATA).trim().to_owned();
        match app::migrate_data_directory(&local_root, &requested) {
            Ok(receipt) => {
                app::runtime::broadcast_preferences_changed();
                let msg = if receipt.noop {
                    format!("数据目录未变更：{}", receipt.target.display())
                } else if receipt.source_cleanup_warnings.is_empty() {
                    format!(
                        "数据目录已原子迁移：{} 个文件（{} 字节）→ {}",
                        receipt.files_migrated,
                        receipt.bytes_migrated,
                        receipt.target.display()
                    )
                } else {
                    format!(
                        "数据目录已迁移（{} 文件 → {}），旧目录残留待清理：{}",
                        receipt.files_migrated,
                        receipt.target.display(),
                        receipt.source_cleanup_warnings.join("; ")
                    )
                };
                update_status(hwnd, Some(&msg));
            }
            Err(e) => {
                update_status(hwnd, Some(&format_migration_error(&e)));
            }
        }
        return;
    }
    if id == SAVE {
        let result = draft_from_controls(hwnd).and_then(|p| unsafe {
            state(hwnd).ok_or("window closed".to_owned()).and_then(|s| {
                s.session.edit(p)?;
                s.session.save_explicit().map(|_| ())
            })
        });
        if result.is_ok() {
            if let Err(e) = apply_saved(hwnd) {
                update_status(hwnd, Some(&e));
                return;
            }
            app::runtime::broadcast_preferences_changed();
        }
    } else if id == CANCEL {
        unsafe {
            if let Some(s) = state(hwnd) {
                s.session.cancel();
            }
        }
    } else if id == REFRESH {
        unsafe {
            if let Some(s) = state(hwnd) {
                s.session.refresh();
            }
        }
        let _ = apply_saved(hwnd);
    }
    render(hwnd);
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let c = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, c.lpCreateParams as isize);
            1
        }
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => 0,
            Err(e) => {
                if let Some(s) = state(hwnd) {
                    s.created = Some(e);
                }
                -1
            }
        },
        WM_COMMAND => {
            action(hwnd, (wp & 0xffff) as i32, (wp >> 16) as u16);
            0
        }
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_HSCROLL | WM_VSCROLL => {
            scroll(
                hwnd,
                if msg == WM_HSCROLL { 0 } else { 1 },
                (wp & 0xffff) as i32,
            );
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as u16) as i16;
            for _ in 0..(delta as i32).unsigned_abs().div_ceil(120) {
                scroll(hwnd, 1, if delta > 0 { SB_LINEUP } else { SB_LINEDOWN });
            }
            0
        }
        WM_DPICHANGED => {
            if lp != 0 {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                fit_work_area(hwnd);
            }
            layout(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            if let Some(s) = state(hwnd) {
                let next = Visual::new(s.visual.preferences.clone());
                if next.brush != 0 {
                    s.visual = next;
                }
            }
            apply_skin(hwnd);
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_ERASEBKGND => {
            if let Some(s) = state(hwnd) {
                let mut r = zeroed();
                GetClientRect(hwnd, &mut r);
                let w = (r.right - r.left).max(1);
                let h = (r.bottom - r.top).max(1);
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0
                    * s.visual.preferences.interface_scale as f32
                    / 100.0;
                let tokens = app::ui_kit::UiTokens::from_palette(s.visual.palette);
                let mut buf = app::ui_kit::PixelBuffer::new(w, h, tokens.canvas);
                let ox = s.scroll[0] as f32;
                let oy = s.scroll[1] as f32;
                let rad = 12.0 * scale;
                for (x, y, cw, ch) in [
                    (20, 56, 740, 74),
                    (20, 138, 740, 182),
                    (20, 328, 740, 250),
                ] {
                    buf.draw_card(
                        px(x, scale) as f32 - ox,
                        px(y, scale) as f32 - oy,
                        px(cw, scale) as f32,
                        px(ch, scale) as f32,
                        rad,
                        &tokens,
                    );
                }
                app::ui_kit::present_buffer(wp as HDC, 0, 0, &buf, |_| {});
                return 1;
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            if let Some(s) = state(hwnd) {
                let id = GetDlgCtrlID(lp);
                let on_card = [
                    LANG_LABEL,
                    THEME_LABEL,
                    ZOOM_LABEL,
                    GAMES_LABEL,
                    DATA_LABEL,
                    WALL_LABEL,
                    AUTOSTART,
                    BALANCED,
                    GAME,
                    AUTO_GAME,
                    UPDATES,
                ]
                .contains(&id);
                let is_input = [GAMES, DATA, WALLPAPER].contains(&id);
                let is_muted = [NOTE, STATUS, LANG_LABEL, THEME_LABEL, ZOOM_LABEL, GAMES_LABEL, DATA_LABEL, WALL_LABEL].contains(&id);
                let fg = if IsWindowEnabled(lp) == 0 {
                    s.visual.muted
                } else if is_muted && !is_input {
                    s.visual.muted
                } else {
                    s.visual.foreground
                };
                let (bg, br) = if is_input {
                    (s.visual.input, s.visual.input_brush)
                } else if on_card {
                    (s.visual.card, s.visual.card_brush)
                } else {
                    (s.visual.background, s.visual.brush)
                };
                SetTextColor(wp as HDC, fg);
                SetBkColor(wp as HDC, bg);
                br
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_CLOSE => {
            if let Some(s) = state(hwnd) {
                s.session.cancel();
            }
            DestroyWindow(hwnd);
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
fn create(owner: HWND, session: Session) -> Result<GeneralWindow, String> {
    let class = wide(CLASS);
    let module = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(procedure),
        hInstance: module,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        lpszClassName: class.as_ptr(),
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassExW(&wc) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(error("注册通用设置"));
    }
    let preferences = session.saved.clone().unwrap_or_default();
    let mut state = Box::new(UnsafeCell::new(GeneralState {
        session,
        visual: Visual::new(preferences),
        fonts: None,
        font_scale: 0.,
        syncing: true,
        scroll: [0, 0],
        created: None,
        applied: vec![],
    }));
    if unsafe { &*state.get() }.visual.brush == 0 {
        return Err(error("创建主题画刷"));
    }
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: px(WIDTH, scale),
        bottom: px(HEIGHT, scale),
    };
    let style = WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL;
    unsafe {
        AdjustWindowRectExForDpi(
            &mut r,
            style,
            0,
            WS_EX_CONTROLPARENT,
            GetDpiForSystem().max(96),
        );
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("HarborDesk").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            owner,
            0,
            module,
            state.get() as _,
        )
    };
    if hwnd == 0 {
        return Err(state
            .get_mut()
            .created
            .take()
            .unwrap_or_else(|| error("创建通用设置")));
    }
    let window = GeneralWindow { hwnd, state };
    render(hwnd);
    apply_skin(hwnd);
    Ok(window)
}
fn key(hwnd: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    if msg.wParam == VK_ESCAPE as usize {
        action(hwnd, EXIT, BN_CLICKED as u16);
        return true;
    }
    if msg.wParam == VK_RETURN as usize {
        let focus = unsafe { GetFocus() };
        let id = unsafe { GetDlgCtrlID(focus) };
        if ACTIONS.contains(&id) {
            action(hwnd, id, BN_CLICKED as u16);
            return true;
        }
    }
    false
}
pub(super) fn run(owner: HWND, root: &Path) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let window = create(
        owner,
        Session::open(root, &executable, Box::new(WindowsStartup::production()))?,
    )?;
    fit_work_area(window.hwnd);
    unsafe {
        EnableWindow(owner, 0);
        ShowWindow(window.hwnd, SW_SHOWNORMAL);
    }
    // The nested loop owns no WM_QUIT. A host quit is returned to the host.
    let result = (|| {
        while window.alive() {
            let mut msg: MSG = unsafe { zeroed() };
            let result = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
            if result == 0 {
                unsafe { PostQuitMessage(msg.wParam as i32) };
                break;
            }
            if result < 0 {
                return Err(error("通用设置消息循环"));
            }
            if key(window.hwnd, &msg) {
                continue;
            }
            if unsafe { IsDialogMessageW(window.hwnd, &msg) } == 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg)
                };
            }
        }
        Ok(())
    })();
    unsafe {
        EnableWindow(owner, 1);
    }
    result
}

mod verification;
pub(super) fn verify(root: &Path) -> Result<(), String> {
    verification::exercise(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn general_window_handles_null_dpichanged_and_syscolorchange() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harbor-general-ui-test-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let qa = TemporaryKey::new().unwrap();
        let exe = std::env::current_exe().unwrap();
        let window = create(0, Session::open(&root, &exe, Box::new(qa.backend())).unwrap())
            .unwrap();
        let hwnd = window.hwnd;
        let old_brush = window.state().visual.brush;
        assert_ne!(old_brush, 0);

        let dpi_wp = ((144usize) << 16) | 144usize;
        unsafe {
            SendMessageW(hwnd, WM_DPICHANGED, dpi_wp, 0);
        }
        assert!(window.alive());

        unsafe {
            SendMessageW(hwnd, WM_SYSCOLORCHANGE, 0, 0);
        }
        let new_brush = window.state().visual.brush;
        assert_ne!(new_brush, 0);
        assert_ne!(
            new_brush, old_brush,
            "WM_SYSCOLORCHANGE must rebuild the general settings theme brush"
        );

        drop(window);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn format_migration_error_translates_conflict_cases_to_clear_chinese() {
        let non_empty = format_migration_error(
            "data migration refused: target directory is not empty (existing.txt)",
        );
        assert!(non_empty.contains("目标目录不是空目录"));
        assert!(non_empty.contains("existing.txt"));

        let overlap = format_migration_error(
            "data migration refused: target and source directories overlap",
        );
        assert!(overlap.contains("包含关系"));

        let root_dir = format_migration_error(
            "data migration refused: target has no parent directory",
        );
        assert!(root_dir.contains("磁盘根目录"));

        let external = format_migration_error(
            "data root changed externally during migration; original preserved",
        );
        assert!(external.contains("其他进程"));
    }
}
